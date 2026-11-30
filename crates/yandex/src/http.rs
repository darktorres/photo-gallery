//! The HTTP side every request shares: the agent (its TLS and its timeouts), a transfer's bounds, the
//! User-Agent, and a response read into a body or an error.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use ureq::config::Config;
use ureq::http::Uri;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

use crate::parse::is_captcha_page;
use crate::types::YandexError;

/// The same User-Agent as the crawlers monorepo's `yandex-reverse/search.py` (outside this repository), which Yandex
/// serves without a captcha.
pub(crate) const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/108.0.0.0 Safari/537.36";

/// The whole of a search request (the results page, a similar page): small answers, so one bound covers it all.
const TIMEOUT: Duration = Duration::from_secs(30);

/// An upload or a download moves a file of up to `MAX_DOWNLOAD_BYTES`, which a slow link takes minutes over, so its
/// bounds are per phase instead (`transfer_timeouts`): the name lookup and the connection, the wait for the answer's
/// headers, and each read or write, which bounds a stalled transfer...
const STEP_TIMEOUT: Duration = Duration::from_secs(30);
/// ...and the body as a whole, which bounds one that trickles: 100 MiB in 15 minutes is about 117 kB/s.
const BODY_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Redirects the search's agent follows (the search and the upload are Yandex's, which redirects little).
const SEARCH_MAX_REDIRECTS: u32 = 5;

/// The HTTP agent of the search: https only (Yandex's pages and endpoints are all https), at most
/// `SEARCH_MAX_REDIRECTS` redirects, and statuses handed back to the caller (a captcha page's body says what it is).
/// TLS is the system's: native-tls on the OS's roots (the platform verifier). The default roots (`WebPki`) are the
/// bundled Mozilla list with the system's store off, and a chain the system builds for a site (i.ytimg.com's) then
/// fails: "unable to find any user-specified roots in the final cert chain".
pub(crate) fn agent() -> ureq::Agent {
    ureq::Agent::new_with_config(agent_config().https_only(true).max_redirects(SEARCH_MAX_REDIRECTS).build())
}

/// The agent's configuration, before it is built: what [`agent`] builds, and the result files' fetcher adds its proxy,
/// its redirects, its resolver and its pool settings to (the pool's sizes are the agent's, not a request's).
pub(crate) fn agent_config() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).http_status_as_error(false).tls_config(
        TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build(),
    )
}

/// `req` with a transfer's bounds in place of the agent's whole-request one (`TIMEOUT`, which the search requests
/// keep): `STEP_TIMEOUT` for the name lookup, the connection, the request's headers, the wait for the answer's headers
/// and each read or write (a stalled transfer), and `BODY_TIMEOUT` for sending or receiving a body as a whole (one that
/// trickles). The agent's own configuration is not changed.
pub(crate) fn transfer_timeouts<B>(req: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
    req.config()
        .timeout_global(None)
        .timeout_per_call(None)
        .timeout_resolve(Some(STEP_TIMEOUT))
        .timeout_connect(Some(STEP_TIMEOUT))
        .timeout_send_request(Some(STEP_TIMEOUT))
        .timeout_recv_response(Some(STEP_TIMEOUT))
        .timeout_per_read(Some(STEP_TIMEOUT))
        .timeout_per_write(Some(STEP_TIMEOUT))
        .timeout_send_body(Some(BODY_TIMEOUT))
        .timeout_recv_body(Some(BODY_TIMEOUT))
        .build()
}

/// Reads a response body. A captcha page is reported as `Captcha` whatever its status. A body that can't be read is
/// an error only when the status is a success; for an error status the status is what gets reported.
pub(crate) fn read_response(
    result: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<String, YandexError> {
    let mut resp = result.map_err(|e| YandexError::Transport(e.to_string()))?;
    let status = resp.status();
    let body = match resp.body_mut().read_to_string() {
        Ok(body) => body,
        Err(e) if status.is_success() => return Err(YandexError::Transport(e.to_string())),
        Err(e) => {
            tracing::trace!(error = %e, "error body not read: the status is reported");
            String::new()
        }
    };
    if is_captcha_page(&body) {
        return Err(YandexError::Captcha);
    }
    if !status.is_success() {
        return Err(YandexError::Status(status.as_u16()));
    }
    Ok(body)
}

/// Whether `ip` is a public address, which the result files may be fetched from. The table (SECURITY_HARDENING_FIXES.md
/// §3) lists what is refused and why; `IpAddr::is_global` is unstable, so it is written out here.
pub(crate) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0                                 // 0/8: this network
        || a == 10                           // 10/8: private
        || (a == 100 && (64..128).contains(&b)) // 100.64/10: shared (carrier-grade NAT)
        || a == 127                          // 127/8: loopback
        || (a == 169 && b == 254)            // 169.254/16: link-local
        || (a == 172 && (16..32).contains(&b)) // 172.16/12: private
        || (a == 192 && b == 0 && c == 0)    // 192.0.0/24: IETF protocol assignments
        || (a == 192 && b == 0 && c == 2)    // 192.0.2/24: documentation
        || (a == 192 && b == 88 && c == 99)  // 192.88.99/24: 6to4 relay anycast
        || (a == 192 && b == 168)            // 192.168/16: private
        || (a == 198 && (18..20).contains(&b)) // 198.18/15: benchmarking
        || (a == 198 && b == 51 && c == 100) // 198.51.100/24: documentation
        || (a == 203 && b == 0 && c == 113)  // 203.0.113/24: documentation
        || a >= 224) // 224/4: multicast; 240/4: reserved, the broadcast address among them
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    // ::ffff:0:0/96, the IPv4-mapped addresses: the address they map is checked.
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    let s = ip.segments();
    // ::/96: the unspecified address, the loopback one and the IPv4-compatible ones, all refused whole.
    if s[..6] == [0, 0, 0, 0, 0, 0] {
        return false;
    }
    // 64:ff9b::/96 (NAT64): the IPv4 address is the last 32 bits.
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        let [a, b] = s[6].to_be_bytes();
        let [c, d] = s[7].to_be_bytes();
        return is_public_v4(Ipv4Addr::new(a, b, c, d));
    }
    // 64:ff9b:1::/48 (local-use NAT64): the IPv4 address is in bits 48-55, 56-63, 72-79 and 80-87 (RFC 6052).
    if s[..3] == [0x64, 0xff9b, 0x1] {
        // Bits 48-55 and 56-63 are s[3]'s bytes, 72-79 is s[4]'s low byte, and 80-87 is s[5]'s high byte.
        let [a, b] = s[3].to_be_bytes();
        let [_, c] = s[4].to_be_bytes();
        let [d, _] = s[5].to_be_bytes();
        return is_public_v4(Ipv4Addr::new(a, b, c, d));
    }
    // 2002::/16 (6to4): the IPv4 address is in bits 16-47.
    if s[0] == 0x2002 {
        let [a, b] = s[1].to_be_bytes();
        let [c, d] = s[2].to_be_bytes();
        return is_public_v4(Ipv4Addr::new(a, b, c, d));
    }
    !(s[..4] == [0x100, 0, 0, 0]               // 100::/64: discard-only
        || (s[0] == 0x2001 && s[1] == 0)       // 2001::/32: Teredo, refused whole
        || (s[0] == 0x2001 && s[1] == 0x0db8)  // 2001:db8::/32: documentation
        || (s[0] & 0xfe00) == 0xfc00           // fc00::/7: unique local
        || (s[0] & 0xffc0) == 0xfe80           // fe80::/10: link-local
        || (s[0] & 0xffc0) == 0xfec0           // fec0::/10: site-local (deprecated)
        || (s[0] >> 8) == 0xff) // ff00::/8: multicast
}

/// The resolver of the result files' agent: the system's ([`DefaultResolver`]), which refuses a host when any address it
/// resolves to is not public ([`is_public`]). The refusal is a [`RefusedAddress`], which `fetch` reports as its own
/// reason. Every connection resolves its host here, so every redirect hop does too; the connector dials the addresses it
/// is given, so a second lookup cannot give another address (DNS rebinding). An IP literal is checked the same way.
#[derive(Debug)]
pub(crate) struct PublicOnly;

impl Resolver for PublicOnly {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let addrs = DefaultResolver::default().resolve(uri, config, timeout)?;
        let refused = addrs.iter().map(|addr| addr.ip()).find(|&ip| !is_public(ip));
        match refused {
            Some(ip) => Err(ureq::Error::Other(Box::new(RefusedAddress(ip)))),
            None => Ok(addrs),
        }
    }
}

/// The error of an address [`PublicOnly`] refuses. It travels as `ureq::Error::Other`, found by its type.
#[derive(Debug)]
pub(crate) struct RefusedAddress(IpAddr);

impl fmt::Display for RefusedAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the host resolves to {}, which is not a public address", self.0)
    }
}

impl std::error::Error for RefusedAddress {}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the table refuses `ip`.
    fn refused(ip: impl Into<IpAddr>) -> bool {
        !is_public(ip.into())
    }

    #[test]
    fn a_public_address_is_admitted() {
        assert!(!refused(Ipv4Addr::new(8, 8, 8, 8)));
        assert!(!refused(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111)));
    }

    #[test]
    fn ipv4_this_network_0_8_is_refused() {
        assert!(refused(Ipv4Addr::new(0, 1, 2, 3)));
        assert!(!refused(Ipv4Addr::new(1, 0, 0, 0)));
    }

    #[test]
    fn ipv4_private_10_8_is_refused() {
        assert!(refused(Ipv4Addr::new(10, 0, 0, 1)));
        assert!(refused(Ipv4Addr::new(10, 255, 255, 255)));
        assert!(!refused(Ipv4Addr::new(11, 0, 0, 0)));
    }

    #[test]
    fn ipv4_shared_100_64_10_is_refused() {
        assert!(refused(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(refused(Ipv4Addr::new(100, 127, 255, 255)));
        assert!(!refused(Ipv4Addr::new(100, 63, 255, 255)));
        assert!(!refused(Ipv4Addr::new(100, 128, 0, 0)));
    }

    #[test]
    fn ipv4_loopback_127_8_is_refused() {
        assert!(refused(Ipv4Addr::new(127, 0, 0, 1)));
        assert!(refused(Ipv4Addr::new(127, 255, 255, 255)));
        assert!(!refused(Ipv4Addr::new(128, 0, 0, 0)));
    }

    #[test]
    fn ipv4_link_local_169_254_16_is_refused() {
        assert!(refused(Ipv4Addr::new(169, 254, 1, 1)));
        assert!(!refused(Ipv4Addr::new(169, 253, 255, 255)));
        assert!(!refused(Ipv4Addr::new(169, 255, 0, 0)));
    }

    #[test]
    fn ipv4_private_172_16_12_is_refused() {
        assert!(refused(Ipv4Addr::new(172, 16, 0, 1)));
        assert!(refused(Ipv4Addr::new(172, 31, 255, 255)));
        assert!(!refused(Ipv4Addr::new(172, 15, 255, 255)));
        assert!(!refused(Ipv4Addr::new(172, 32, 0, 0)));
    }

    #[test]
    fn ipv4_protocol_assignments_192_0_0_24_is_refused() {
        assert!(refused(Ipv4Addr::new(192, 0, 0, 1)));
        assert!(!refused(Ipv4Addr::new(192, 0, 1, 0)));
    }

    #[test]
    fn ipv4_documentation_192_0_2_24_is_refused() {
        assert!(refused(Ipv4Addr::new(192, 0, 2, 1)));
        assert!(!refused(Ipv4Addr::new(192, 0, 3, 1)));
    }

    #[test]
    fn ipv4_6to4_relay_192_88_99_24_is_refused() {
        assert!(refused(Ipv4Addr::new(192, 88, 99, 1)));
        assert!(!refused(Ipv4Addr::new(192, 88, 100, 1)));
    }

    #[test]
    fn ipv4_private_192_168_16_is_refused() {
        assert!(refused(Ipv4Addr::new(192, 168, 1, 1)));
        assert!(!refused(Ipv4Addr::new(192, 169, 0, 1)));
    }

    #[test]
    fn ipv4_benchmarking_198_18_15_is_refused() {
        assert!(refused(Ipv4Addr::new(198, 18, 0, 1)));
        assert!(refused(Ipv4Addr::new(198, 19, 255, 255)));
        assert!(!refused(Ipv4Addr::new(198, 17, 255, 255)));
        assert!(!refused(Ipv4Addr::new(198, 20, 0, 0)));
    }

    #[test]
    fn ipv4_documentation_198_51_100_24_is_refused() {
        assert!(refused(Ipv4Addr::new(198, 51, 100, 7)));
        assert!(!refused(Ipv4Addr::new(198, 51, 101, 7)));
    }

    #[test]
    fn ipv4_documentation_203_0_113_24_is_refused() {
        assert!(refused(Ipv4Addr::new(203, 0, 113, 7)));
        assert!(!refused(Ipv4Addr::new(203, 0, 114, 7)));
    }

    #[test]
    fn ipv4_multicast_224_4_is_refused() {
        assert!(refused(Ipv4Addr::new(224, 0, 0, 1)));
        assert!(refused(Ipv4Addr::new(239, 255, 255, 255)));
        assert!(!refused(Ipv4Addr::new(223, 255, 255, 255)));
    }

    #[test]
    fn ipv4_reserved_240_4_is_refused() {
        assert!(refused(Ipv4Addr::new(240, 0, 0, 1)));
        assert!(refused(Ipv4Addr::new(255, 255, 255, 255)));
    }

    #[test]
    fn ipv6_unspecified_128_is_refused() {
        assert!(refused(Ipv6Addr::UNSPECIFIED));
    }

    #[test]
    fn ipv6_loopback_1_128_is_refused() {
        assert!(refused(Ipv6Addr::LOCALHOST));
    }

    #[test]
    fn ipv6_ipv4_compatible_96_is_refused() {
        assert!(refused(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0x0808, 0x0808)));
    }

    #[test]
    fn ipv6_ipv4_mapped_96_checks_the_address_it_maps() {
        assert!(refused(Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0x0a00, 0x0001)));
        assert!(refused(Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0x7f00, 0x0001)));
        assert!(!refused(Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0x0808, 0x0808)));
    }

    #[test]
    fn ipv6_nat64_96_checks_the_embedded_address() {
        assert!(refused(Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, 0x0a00, 0x0001)));
        assert!(!refused(Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, 0x0808, 0x0808)));
    }

    #[test]
    fn ipv6_local_nat64_48_checks_the_embedded_address() {
        // 10.0.0.1 in RFC 6052's /48 layout: bits 48-55 and 56-63, then 72-79 and 80-87 (bits 64-71 are zero).
        assert!(refused(Ipv6Addr::new(0x64, 0xff9b, 1, 0x0a00, 0x0000, 0x0100, 0, 0)));
        // 8.8.8.8 in the same layout.
        assert!(!refused(Ipv6Addr::new(0x64, 0xff9b, 1, 0x0808, 0x0008, 0x0800, 0, 0)));
    }

    #[test]
    fn ipv6_discard_100_64_is_refused() {
        assert!(refused(Ipv6Addr::new(0x100, 0, 0, 0, 0, 0, 0, 1)));
        assert!(!refused(Ipv6Addr::new(0x100, 0, 0, 1, 0, 0, 0, 0)));
    }

    #[test]
    fn ipv6_teredo_2001_32_is_refused() {
        assert!(refused(Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 1)));
        assert!(!refused(Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888)));
    }

    #[test]
    fn ipv6_documentation_2001_db8_32_is_refused() {
        assert!(refused(Ipv6Addr::new(0x2001, 0x0db8, 0, 0, 0, 0, 0, 1)));
        assert!(!refused(Ipv6Addr::new(0x2001, 0x0db9, 0, 0, 0, 0, 0, 1)));
    }

    #[test]
    fn ipv6_6to4_2002_16_checks_the_embedded_address() {
        assert!(refused(Ipv6Addr::new(0x2002, 0x0a00, 0x0001, 0, 0, 0, 0, 0)));
        assert!(!refused(Ipv6Addr::new(0x2002, 0x0808, 0x0808, 0, 0, 0, 0, 0)));
    }

    #[test]
    fn ipv6_unique_local_fc00_7_is_refused() {
        assert!(refused(Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 1)));
        assert!(refused(Ipv6Addr::new(0xfdff, 0, 0, 0, 0, 0, 0, 1)));
        assert!(!refused(Ipv6Addr::new(0xfe00, 0, 0, 0, 0, 0, 0, 1)));
    }

    #[test]
    fn ipv6_link_local_fe80_10_is_refused() {
        assert!(refused(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1)));
        assert!(refused(Ipv6Addr::new(0xfebf, 0, 0, 0, 0, 0, 0, 1)));
        assert!(!refused(Ipv6Addr::new(0xfe7f, 0, 0, 0, 0, 0, 0, 1)));
    }

    #[test]
    fn ipv6_site_local_fec0_10_is_refused() {
        assert!(refused(Ipv6Addr::new(0xfec0, 0, 0, 0, 0, 0, 0, 1)));
        assert!(refused(Ipv6Addr::new(0xfeff, 0, 0, 0, 0, 0, 0, 1)));
    }

    #[test]
    fn ipv6_multicast_ff00_8_is_refused() {
        assert!(refused(Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 1)));
        assert!(!refused(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111)));
    }
}
