//! The result files: fetched from the servers they are on, refused by their type before their body, and known by their
//! bytes. Each request is in flight under a slot of its server (`gate`), and a redirect is followed by hand, so every hop
//! takes the slot of the server it goes to.

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use pg_model::bytes::ByteUnits;
use pg_model::format::Format;
use ureq::unversioned::transport::DefaultConnector;

use crate::failures::Failures;
use crate::gate::{Cancelled, Gate, PER_SERVER, Permit};
use crate::http::{PublicOnly, RefusedAddress, USER_AGENT, agent_config, transfer_timeouts};
use crate::result_url::ResultUrl;
use crate::types::{Download, YandexError};

/// Largest result image `Fetcher::download` accepts.
pub const MAX_DOWNLOAD_BYTES: u64 = 100 * u64::MIB;

/// Redirects one download follows: the requests it makes are this many plus one. Past it, the download fails.
pub const MAX_REDIRECTS: u32 = 5;

/// The most of a redirect's body that is read, so the connection can go back to the pool. A longer one is dropped with
/// its connection.
const DRAIN_LIMIT: u64 = 16 * u64::KIB;

/// Idle connections kept for the result files: one per request a server may have in flight, and a total for several
/// servers at once.
const IDLE_TOTAL: usize = 4 * PER_SERVER;

/// Fetches result images from the servers they are on (Yandex's CDN, or the site that has the picture). Unlike the
/// search, nothing is paced, so it can be shared by threads that fetch at once. Its jar holds only what those servers
/// set: the search's cookies are for Yandex's origin, and no other server is sent them.
pub struct Fetcher {
    agent: ureq::Agent,
    gate: Arc<Gate>,
    failures: Failures,
}

impl Fetcher {
    /// A fetcher with an HTTP agent of its own, whose requests are counted by `gate`. The agent uses no proxy (one would
    /// resolve the target itself, past `PublicOnly`), and it resolves only public addresses: a host at any other is
    /// refused before it is connected to, so a file never comes from a local or private address.
    pub fn new(gate: Arc<Gate>) -> Self {
        let config = agent_config()
            .proxy(None)
            .max_redirects(MAX_REDIRECTS)
            .max_idle_connections_per_host(PER_SERVER)
            .max_idle_connections(IDLE_TOTAL)
            .build();
        let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), PublicOnly);
        Self { agent, gate, failures: Failures::default() }
    }

    /// The gate that counts this fetcher's requests.
    pub fn gate(&self) -> &Arc<Gate> {
        &self.gate
    }

    /// Fetches a result image. `first` is the slot of the file's own server, which the caller took (see [`Gate`]); a
    /// redirect to another server takes that server's slot before its request. A response whose type says it is not an
    /// image (an error page, a video) is an error before its body is read ([`plausibly_image`]); the bytes of one that may
    /// be decide what it is (`Format::sniff`). The slot of the server that sent the file is handed back with it, for the
    /// caller to release once it has counted the body (a decode should not hold it); a download that fails releases it.
    /// `cancel` is checked before each request and each read, so a download is cut short once it is set (the app sets it
    /// at close); a request already waiting for a server's slot ends with it too.
    pub fn download(
        &self,
        url: &ResultUrl,
        first: Permit,
        cancel: &AtomicBool,
    ) -> Result<(Download, Permit), YandexError> {
        let result = self.fetch(url, first, cancel);
        // A download the close cut short is the app's own doing, not a failure to count.
        if cancel.load(Ordering::Relaxed) {
            return result;
        }
        self.failures.note("download", result)
    }

    /// [`Fetcher::download`]'s work, without the count of its failure.
    fn fetch(&self, url: &ResultUrl, first: Permit, cancel: &AtomicBool) -> Result<(Download, Permit), YandexError> {
        if !Arc::ptr_eq(first.gate(), &self.gate) || first.server() != url.server() {
            return Err(YandexError::Transport("the slot is not of this file's server".to_string()));
        }
        let mut permit = first;
        let mut current = url.clone();
        let mut redirects = 0;
        let resp = loop {
            let resp = self.request(&current, cancel)?;
            if !is_redirect(resp.status().as_u16()) {
                break resp;
            }
            let status = resp.status().as_u16();
            let Some(location) = last_location(&resp) else {
                return Err(YandexError::FileStatus(status));
            };
            if redirects == MAX_REDIRECTS {
                return Err(YandexError::Transport("too many redirects".to_string()));
            }
            redirects += 1;
            let next = current
                .join(&location)
                .ok_or(YandexError::Unexpected(pg_model::yandex::UnexpectedReason::NotWebAddress))?;
            // The redirect's response is read on and dropped first: its connection is still open until then.
            drain_small(resp, cancel)?;
            tracing::trace!(hop = redirects, status, "result file redirected");
            if next.server() != current.server() {
                drop(permit);
                permit = self.gate.acquire(next.server(), cancel).map_err(cut_short)?;
            }
            current = next;
        };
        if !resp.status().is_success() {
            return Err(YandexError::FileStatus(resp.status().as_u16()));
        }
        let content_type = match resp.headers().get("content-type").map(|v| v.to_str()) {
            Some(Ok(text)) => text,
            Some(Err(_)) => {
                tracing::trace!("result file's content type is not text: read as no type");
                ""
            }
            None => "",
        };
        if !plausibly_image(content_type) {
            tracing::trace!(content_type, "result file refused by its type");
            return Err(YandexError::Unexpected(pg_model::yandex::UnexpectedReason::NotAnImage));
        }
        let mut body = resp.into_body().into_reader().take(MAX_DOWNLOAD_BYTES + 1);
        let mut bytes = Vec::new();
        let mut chunk = vec![0u8; 64 * usize::KIB];
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(cut_short(Cancelled));
            }
            let n = body.read(&mut chunk).map_err(|e| YandexError::Transport(e.to_string()))?;
            if n == 0 {
                break;
            }
            let read =
                chunk.get(..n).ok_or_else(|| YandexError::Transport("a read longer than its buffer".to_string()))?;
            bytes.extend_from_slice(read);
        }
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_DOWNLOAD_BYTES {
            return Err(YandexError::Unexpected(pg_model::yandex::UnexpectedReason::TooLarge));
        }
        let format = Format::sniff(&bytes);
        tracing::trace!(bytes = bytes.len(), format = ?format, "result file fetched");
        Ok((Download { bytes, format }, permit))
    }

    /// One request to `url`, answered with the response as it is (a redirect is not followed by the agent): the
    /// transfer's bounds apply to it.
    fn request(&self, url: &ResultUrl, cancel: &AtomicBool) -> Result<ureq::http::Response<ureq::Body>, YandexError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(cut_short(Cancelled));
        }
        transfer_timeouts(self.agent.get(url.as_str()).header("User-Agent", USER_AGENT))
            .config()
            .max_redirects(0)
            .build()
            .call()
            .map_err(request_error)
    }
}

/// A request's failure. The address refusal of [`PublicOnly`] is its own reason; any other failure is a transport one.
fn request_error(e: ureq::Error) -> YandexError {
    match e {
        ureq::Error::Other(inner) if inner.is::<RefusedAddress>() => {
            YandexError::Unexpected(pg_model::yandex::UnexpectedReason::AddressRefused)
        }
        e => YandexError::Transport(e.to_string()),
    }
}

/// A download the close cut short: the same error a body read gives.
fn cut_short(_: Cancelled) -> YandexError {
    YandexError::Transport("the download was cut short at close".to_string())
}

/// Whether a response with this status is a redirect this download follows: any 3xx but 304 (not modified), which is the
/// rule ureq itself applies.
fn is_redirect(status: u16) -> bool {
    (300..400).contains(&status) && status != 304
}

/// The target of a redirect: its last `Location` header, which is the one ureq follows.
fn last_location(resp: &ureq::http::Response<ureq::Body>) -> Option<String> {
    resp.headers().get_all("location").iter().next_back().and_then(|value| value.to_str().ok()).map(str::to_string)
}

/// Reads a redirect's body to its end, up to [`DRAIN_LIMIT`], so its connection can be reused, and drops the response.
/// A body longer than that, a read that fails, or a close is not waited for: the connection is simply not reused.
fn drain_small(mut resp: ureq::http::Response<ureq::Body>, cancel: &AtomicBool) -> Result<(), YandexError> {
    let mut reader = resp.body_mut().as_reader();
    let mut buf = [0u8; 4096];
    let mut total: u64 = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(cut_short(Cancelled));
        }
        match reader.read(&mut buf) {
            Ok(0) => return Ok(()),
            Err(e) => {
                tracing::trace!(error = %e, "redirect body not drained: its connection is not reused");
                return Ok(());
            }
            Ok(n) => {
                total = total.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
                if total > DRAIN_LIMIT {
                    return Ok(());
                }
            }
        }
    }
}

/// Whether a response's Content-Type lets its body be read as one of the images: any `image/*` type (the names real
/// servers send, `image/jpg`, `image/pjpeg` and `image/x-png` among them, and types the app may not decode, such as
/// `image/tiff` or `image/avif`), except SVG, which is markup that can run scripts; or no type that says anything
/// (none, `application/octet-stream`, `binary/octet-stream`). Anything else (a page, a video, a PDF, an SVG) is refused
/// before the body is read. The type only rules out: the bytes decide what the file is (`Format::sniff`), whatever the type
/// or the URL say.
pub fn plausibly_image(content_type: &str) -> bool {
    let essence = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match essence.as_str() {
        "" | "application/octet-stream" | "binary/octet-stream" => true,
        _ => essence.strip_prefix("image/").is_some_and(|kind| !kind.starts_with("svg")),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    use super::*;

    /// Serves, on a port of its own, whatever `answer` makes of each request's path, one connection after another. The
    /// answer is the whole response, status line and headers included.
    fn serve(answer: impl Fn(&str, u16) -> String + Send + 'static) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let text = String::from_utf8_lossy(&request).to_string();
                let path = text.split_whitespace().nth(1).unwrap_or("/").to_string();
                stream
                    .write_all(answer(&path, port).as_bytes())
                    .unwrap_or_else(|e| eprintln!("the test server's answer was not sent: {e}"));
            }
        });
        // The server answers until the test ends, and nothing joins it: dropping its handle detaches it.
        drop(server);
        port
    }

    fn image(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    /// A fetcher whose agent has no proxy and no public-address check, so loopback is reached directly. The fetcher
    /// `Fetcher::new` builds refuses loopback: the test `a_host_at_a_private_address_is_refused_before_connecting` checks it.
    fn fetcher(gate: Arc<Gate>) -> Fetcher {
        let config = agent_config().proxy(None).max_idle_connections_per_host(PER_SERVER).build();
        Fetcher { agent: ureq::Agent::new_with_config(config), gate, failures: Failures::default() }
    }

    /// A slot for `url`, as a caller takes it before a download.
    fn slot(gate: &Arc<Gate>, url: &ResultUrl) -> Permit {
        gate.try_acquire(url.server()).unwrap()
    }

    #[test]
    fn a_redirect_to_another_server_is_followed_and_the_slots_are_given_back() {
        let far = serve(|_, _| image("the picture"));
        let near = serve(move |_, _| {
            format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{far}/moved.jpg\r\nContent-Length: 0\r\n\r\n")
        });
        let gate = Gate::new(PER_SERVER);
        let url = ResultUrl::parse(&format!("http://127.0.0.1:{near}/a.jpg")).unwrap();
        let (download, held) =
            fetcher(gate.clone()).download(&url, slot(&gate, &url), &AtomicBool::new(false)).unwrap();
        assert_eq!(download.bytes, b"the picture");
        assert_eq!(gate.in_flight(url.server()), 0, "the first server's slot is given back");
        let far_url = ResultUrl::parse(&format!("http://127.0.0.1:{far}/x")).unwrap();
        assert_eq!(gate.in_flight(far_url.server()), 1, "the last server's slot comes back with the file");
        drop(held);
        assert_eq!(gate.in_flight(far_url.server()), 0);
    }

    #[test]
    fn a_redirect_chain_longer_than_the_limit_fails() {
        let port = serve(|_, port| {
            format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/again\r\nContent-Length: 0\r\n\r\n")
        });
        let gate = Gate::new(PER_SERVER);
        let url = ResultUrl::parse(&format!("http://127.0.0.1:{port}/start")).unwrap();
        let result = fetcher(gate.clone()).download(&url, slot(&gate, &url), &AtomicBool::new(false));
        assert!(matches!(result, Err(YandexError::Transport(ref e)) if e == "too many redirects"), "{result:?}");
        assert_eq!(gate.in_flight(url.server()), 0, "the slot is given back on failure");
    }

    /// A server whose `/hop/k` redirects to `/hop/k+1` while `k` is below `redirects`, and answers the picture after.
    fn hops(redirects: u32) -> u16 {
        serve(move |path, port| {
            let hop: u32 = path.rsplit('/').next().and_then(|n| n.parse().ok()).unwrap_or(0);
            if hop < redirects {
                format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/hop/{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    hop + 1
                )
            } else {
                image("the picture")
            }
        })
    }

    /// Exactly `MAX_REDIRECTS` redirects are followed to the picture; one more fails.
    #[test]
    fn exactly_the_limit_of_redirects_is_followed_and_one_more_is_not() {
        let gate = Gate::new(PER_SERVER);
        let within = ResultUrl::parse(&format!("http://127.0.0.1:{}/hop/0", hops(MAX_REDIRECTS))).unwrap();
        let download = fetcher(gate.clone()).download(&within, slot(&gate, &within), &AtomicBool::new(false));
        assert_eq!(download.unwrap().0.bytes, b"the picture");
        let beyond = ResultUrl::parse(&format!("http://127.0.0.1:{}/hop/0", hops(MAX_REDIRECTS + 1))).unwrap();
        let result = fetcher(gate.clone()).download(&beyond, slot(&gate, &beyond), &AtomicBool::new(false));
        assert!(matches!(result, Err(YandexError::Transport(ref e)) if e == "too many redirects"), "{result:?}");
    }

    /// A download that is cut short before its first request makes none, and fails as cut short.
    #[test]
    fn a_download_cut_short_before_its_request_fails_as_cut_short() {
        let gate = Gate::new(PER_SERVER);
        let url = ResultUrl::parse(&format!("http://127.0.0.1:{}/x", hops(0))).unwrap();
        let result = fetcher(gate.clone()).download(&url, slot(&gate, &url), &AtomicBool::new(true));
        assert!(matches!(result, Err(YandexError::Transport(ref e)) if e.contains("cut short")), "{result:?}");
        assert_eq!(gate.in_flight(url.server()), 0, "the slot is given back");
    }

    /// What a test server saw: the slots the gate counted for its server as each request arrived (one a request, so its
    /// length is how many requests it served).
    #[derive(Default)]
    struct Seen {
        in_flight: Mutex<Vec<usize>>,
    }

    /// A server whose `/hop/k` redirects to `/hop/k+1` while `k` is below `redirects` (with a five-byte body, which the
    /// redirect's body is read through), and answers the picture after. It records what it saw in `seen`, and sets `cancel`
    /// when the hop `cancel_at` is asked for.
    fn redirecting(redirects: u32, gate: Arc<Gate>, seen: Arc<Seen>, cancel_at: Option<(u32, Arc<AtomicBool>)>) -> u16 {
        serve(move |path, port| {
            let hop: u32 = path.rsplit('/').next().and_then(|n| n.parse().ok()).unwrap_or(0);
            let server = ResultUrl::parse(&format!("http://127.0.0.1:{port}/")).unwrap().server().clone();
            seen.in_flight.lock().unwrap_or_else(|e| e.into_inner()).push(gate.in_flight(&server));
            if let Some((at, flag)) = &cancel_at
                && hop == *at
            {
                flag.store(true, Ordering::SeqCst);
            }
            if hop < redirects {
                format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/hop/{}\r\nContent-Length: 5\r\nConnection: close\r\n\r\nxxxxx",
                    hop + 1
                )
            } else {
                image("the picture")
            }
        })
    }

    /// Every hop of a same-server chain is made under the slot the download already has: the gate counts one slot throughout,
    /// and the redirects' bodies are read on the way.
    #[test]
    fn a_same_server_redirect_keeps_the_slot_it_already_has() {
        let gate = Gate::new(PER_SERVER);
        let seen = Arc::new(Seen::default());
        let port = redirecting(3, gate.clone(), seen.clone(), None);
        let url = ResultUrl::parse(&format!("http://127.0.0.1:{port}/hop/0")).unwrap();
        let (download, held) =
            fetcher(gate.clone()).download(&url, slot(&gate, &url), &AtomicBool::new(false)).unwrap();
        assert_eq!(download.bytes, b"the picture");
        assert_eq!(*seen.in_flight.lock().unwrap_or_else(|e| e.into_inner()), vec![1, 1, 1, 1]);
        assert_eq!(gate.in_flight(url.server()), 1, "the slot comes back with the file");
        drop(held);
        assert_eq!(gate.in_flight(url.server()), 0);
    }

    /// A close that arrives during a redirect chain stops it at the next hop: no request is made after the close.
    #[test]
    fn a_close_during_a_redirect_chain_stops_it_before_the_next_hop() {
        let gate = Gate::new(PER_SERVER);
        let seen = Arc::new(Seen::default());
        let cancel = Arc::new(AtomicBool::new(false));
        let port = redirecting(9, gate.clone(), seen.clone(), Some((1, cancel.clone())));
        let url = ResultUrl::parse(&format!("http://127.0.0.1:{port}/hop/0")).unwrap();
        let result = fetcher(gate.clone()).download(&url, slot(&gate, &url), &cancel);
        assert!(matches!(result, Err(YandexError::Transport(ref e)) if e.contains("cut short")), "{result:?}");
        let served = seen.in_flight.lock().unwrap_or_else(|e| e.into_inner()).len();
        assert_eq!(served, 2, "the chain stops at the hop the close was seen on");
        assert_eq!(gate.in_flight(url.server()), 0);
    }

    /// A redirect whose address has no host is an error, not a request.
    #[test]
    fn a_location_with_no_host_is_not_a_web_address() {
        let port = serve(|_, _| "HTTP/1.1 302 Found\r\nLocation: http://\r\nContent-Length: 0\r\n\r\n".to_string());
        let gate = Gate::new(PER_SERVER);
        let url = ResultUrl::parse(&format!("http://127.0.0.1:{port}/x")).unwrap();
        let result = fetcher(gate.clone()).download(&url, slot(&gate, &url), &AtomicBool::new(false));
        assert!(
            matches!(result, Err(YandexError::Unexpected(pg_model::yandex::UnexpectedReason::NotWebAddress))),
            "{result:?}"
        );
        assert_eq!(gate.in_flight(url.server()), 0);
    }

    /// An error status gives the slot back too.
    #[test]
    fn an_error_status_gives_its_slot_back() {
        let port = serve(|_, _| "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_string());
        let gate = Gate::new(PER_SERVER);
        let url = ResultUrl::parse(&format!("http://127.0.0.1:{port}/x")).unwrap();
        let result = fetcher(gate.clone()).download(&url, slot(&gate, &url), &AtomicBool::new(false));
        assert!(matches!(result, Err(YandexError::FileStatus(404))), "{result:?}");
        assert_eq!(gate.in_flight(url.server()), 0);
    }

    #[test]
    fn a_not_modified_is_not_followed_and_a_redirect_without_a_location_is_a_status() {
        let port = serve(|path, _| match path {
            "/304" => {
                "HTTP/1.1 304 Not Modified\r\nLocation: http://127.0.0.1:1/x\r\nContent-Length: 0\r\n\r\n".to_string()
            }
            _ => "HTTP/1.1 302 Found\r\nContent-Length: 0\r\n\r\n".to_string(),
        });
        let gate = Gate::new(PER_SERVER);
        let not_modified = ResultUrl::parse(&format!("http://127.0.0.1:{port}/304")).unwrap();
        let result = fetcher(gate.clone()).download(&not_modified, slot(&gate, &not_modified), &AtomicBool::new(false));
        assert!(matches!(result, Err(YandexError::FileStatus(304))), "{result:?}");
        let no_location = ResultUrl::parse(&format!("http://127.0.0.1:{port}/302")).unwrap();
        let result = fetcher(gate.clone()).download(&no_location, slot(&gate, &no_location), &AtomicBool::new(false));
        assert!(matches!(result, Err(YandexError::FileStatus(302))), "{result:?}");
    }

    /// A host at a private address is refused by the fetcher's resolver, before any connection: nothing listens on port 9
    /// of loopback, and the failure is the address's, not a refused connection's.
    #[test]
    fn a_host_at_a_private_address_is_refused_before_connecting() {
        let gate = Gate::new(PER_SERVER);
        let url = ResultUrl::parse("http://127.0.0.1:9/x.jpg").unwrap();
        let result = Fetcher::new(gate.clone()).download(&url, slot(&gate, &url), &AtomicBool::new(false));
        assert!(
            matches!(result, Err(YandexError::Unexpected(pg_model::yandex::UnexpectedReason::AddressRefused))),
            "{result:?}"
        );
        assert_eq!(gate.in_flight(url.server()), 0, "the slot is given back on failure");
    }

    /// A redirect to an address that is not a web one (here an ftp one) is refused as not a web address.
    #[test]
    fn a_redirect_to_a_non_web_address_is_refused() {
        let port = serve(|_, _| {
            "HTTP/1.1 302 Found\r\nLocation: ftp://127.0.0.1/x.jpg\r\nContent-Length: 0\r\n\r\n".to_string()
        });
        let gate = Gate::new(PER_SERVER);
        let url = ResultUrl::parse(&format!("http://127.0.0.1:{port}/start")).unwrap();
        let result = fetcher(gate.clone()).download(&url, slot(&gate, &url), &AtomicBool::new(false));
        assert!(
            matches!(result, Err(YandexError::Unexpected(pg_model::yandex::UnexpectedReason::NotWebAddress))),
            "{result:?}"
        );
        assert_eq!(gate.in_flight(url.server()), 0, "the slot is given back on failure");
    }

    #[test]
    fn a_slot_of_another_server_is_refused() {
        let gate = Gate::new(PER_SERVER);
        let url = ResultUrl::parse("http://127.0.0.1:9/x.jpg").unwrap();
        let other = ResultUrl::parse("http://127.0.0.1:10/x.jpg").unwrap();
        let result = fetcher(gate.clone()).download(&url, slot(&gate, &other), &AtomicBool::new(false));
        assert!(matches!(result, Err(YandexError::Transport(_))), "{result:?}");
        let elsewhere = Gate::new(PER_SERVER);
        let result =
            fetcher(gate).download(&url, elsewhere.try_acquire(url.server()).unwrap(), &AtomicBool::new(false));
        assert!(matches!(result, Err(YandexError::Transport(_))), "a slot of another gate: {result:?}");
    }

    #[test]
    fn a_type_that_is_not_an_image_is_refused_before_the_body() {
        // An error page or an API answer must not be saved as a picture, whatever its URL ends in.
        for content_type in ["text/html; charset=utf-8", "application/json", "text/plain"] {
            assert!(!plausibly_image(content_type), "{content_type}");
        }
        // Nor downloaded up to the cap only to be refused by its bytes. SVG is markup, so it is refused as an image too.
        for content_type in ["video/mp4", "application/pdf", "image/svg+xml", "IMAGE/SVG+XML; charset=utf-8"] {
            assert!(!plausibly_image(content_type), "{content_type}");
        }
    }

    #[test]
    fn the_image_types_are_read_whatever_their_name() {
        for content_type in ["image/jpeg; charset=x", "image/webp", "IMAGE/PNG", "image/gif", "image/bmp"] {
            assert!(plausibly_image(content_type), "{content_type}");
        }
        // The names real servers send for real images, which were refused before their bytes were looked at.
        for content_type in ["image/jpg", "image/pjpeg", "image/x-png", "binary/octet-stream"] {
            assert!(plausibly_image(content_type), "{content_type}");
        }
        // Image types the app may not decode are still read: the bytes decide, not the type.
        for content_type in ["image/avif", "image/tiff", "image/heic"] {
            assert!(plausibly_image(content_type), "{content_type}");
        }
        // No type that says anything: the bytes decide.
        assert!(plausibly_image(""));
        assert!(plausibly_image("application/octet-stream"));
    }
}
