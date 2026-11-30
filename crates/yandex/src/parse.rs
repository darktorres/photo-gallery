//! The answers read: an upload's ids (JSON), the results page's other sizes (its HTML-escaped state), and the
//! similar pages (JSON). Pure functions of the bodies; no request is made here.

use serde_json::Value;

use crate::result_url::ResultUrl;
use crate::types::{OtherSize, Similar, SimilarItem, SimilarPage, Upload, YandexError};

/// The ids in an upload's answer (JSON), which the result requests need.
pub fn parse_upload(body: &str) -> Result<Upload, YandexError> {
    use pg_model::yandex::UnexpectedReason as Reason;
    let v: Value = serde_json::from_str(body).map_err(|_| YandexError::Unexpected(Reason::UploadNotJson))?;
    let cbir_id = v.get("cbir_id").and_then(Value::as_str).ok_or(YandexError::Unexpected(Reason::UploadNoCbirId))?;
    let orig_url = v
        .pointer("/sizes/orig/path")
        .and_then(Value::as_str)
        .ok_or(YandexError::Unexpected(pg_model::yandex::UnexpectedReason::UploadNoOriginal))?;
    Ok(Upload { cbir_id: cbir_id.to_string(), orig_url: orig_url.to_string() })
}

/// Whether a response body is Yandex's anti-robot page (a captcha), whatever its status.
pub fn is_captcha_page(body: &str) -> bool {
    body.contains("showcaptcha")
}

/// Reads the pages `fetch` gives, from page 0 up to `max_pages`, as [`Client::similar`](crate::Client::similar) does. A failure on page 0 is
/// the error; one on a later page stops the list with the items read so far.
pub fn read_similar_pages(
    max_pages: u32,
    mut fetch: impl FnMut(u32) -> Result<SimilarPage, YandexError>,
) -> Result<Similar, YandexError> {
    let mut items = Vec::new();
    for page in 0..max_pages {
        let parsed = match fetch(page) {
            Ok(p) => p,
            Err(e) if page > 0 => return Ok(Similar { items, stopped: Some(e) }),
            Err(e) => return Err(e),
        };
        if parsed.items.is_empty() {
            break;
        }
        items.extend(parsed.items);
        if !parsed.has_next {
            break;
        }
    }
    Ok(Similar { items, stopped: None })
}

/// The results page's `ImagesApp-*` element carries its state as an HTML-escaped `data-state` attribute.
fn extract_data_state(html: &str) -> Option<&str> {
    let marker = html.find("id=\"ImagesApp-")?;
    let tag_start = html.get(..marker)?.rfind("<div")?;
    let from_tag = html.get(tag_start..)?;
    let tag = from_tag.get(..from_tag.find('>')?)?;
    let attr = tag.find("data-state=\"")? + "data-state=\"".len();
    let end = tag.get(attr..)?.find('"')?;
    tag.get(attr..attr + end)
}

/// Decodes the HTML entities that appear in the state attribute. One pass, so `&amp;quot;` stays `&quot;`.
fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        // Every index here is a find result or one past an ASCII '&' or ';', so `split_at` and `get` are exact.
        let (head, tail) = rest.split_at(i);
        out.push_str(head);
        let decoded =
            tail.find(';').filter(|&end| end <= 10).and_then(|end| decode_entity(tail.get(1..end)?).map(|c| (c, end)));
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = tail.get(end + 1..).unwrap_or_default();
            }
            None => {
                out.push('&');
                rest = tail.get(1..).unwrap_or_default();
            }
        }
    }
    out.push_str(rest);
    out
}

fn decode_entity(name: &str) -> Option<char> {
    match name {
        "quot" => Some('"'),
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "apos" => Some('\''),
        _ => {
            let code = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                name.strip_prefix('#')?.parse().ok()?
            };
            char::from_u32(code)
        }
    }
}

/// Every group in `cbirOtherSizes`, in the order of their names (`large_dups`, `medium_dups`, `small_dups`), and each
/// group's items in the page's order. Items without a web address (a URL that [`ResultUrl`] does not take) are skipped,
/// as those without a URL are. Their sizes (`text`, `714×320`) are not read ([`OtherSize`] says why), so nothing is
/// sorted by them.
pub fn parse_other_sizes(html: &str) -> Result<Vec<OtherSize>, YandexError> {
    let raw = extract_data_state(html)
        .ok_or(YandexError::Unexpected(pg_model::yandex::UnexpectedReason::ResultsPageNoState))?;
    let state: Value = serde_json::from_str(&decode_entities(raw))
        .map_err(|_| YandexError::Unexpected(pg_model::yandex::UnexpectedReason::ResultsStateNotJson))?;
    let Some(groups) = state.pointer("/initialState/cbirOtherSizes/items").and_then(Value::as_object) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (group, list) in groups {
        for item in list.as_array().into_iter().flatten() {
            let Some(url) = item["url"].as_str().and_then(ResultUrl::parse) else {
                continue;
            };
            out.push(OtherSize { group: group.clone(), url });
        }
    }
    Ok(out)
}

/// One page of the similar endpoint. Errors with `Unexpected` when the JSON has no result list.
pub fn parse_similar_page(body: &str) -> Result<SimilarPage, YandexError> {
    let v: Value = serde_json::from_str(body)
        .map_err(|_| YandexError::Unexpected(pg_model::yandex::UnexpectedReason::SimilarNotJson))?;
    let serp = v
        .pointer("/blocks/1/params/adapterData/serpList")
        .ok_or(YandexError::Unexpected(pg_model::yandex::UnexpectedReason::SimilarNoResults))?;
    let mut items: Vec<SimilarItem> = serp
        .pointer("/items/entities")
        .and_then(Value::as_object)
        .map(|entities| entities.values().filter_map(similar_item).collect())
        .unwrap_or_default();
    items.sort_by_key(|i| i.pos);
    let has_next = serp.pointer("/navi/next").is_some_and(|n| n.is_string());
    Ok(SimilarPage { items, has_next })
}

/// One similar item, or `None` when it has no position or no web address for its image (a dropped item is a failure).
fn similar_item(entity: &Value) -> Option<SimilarItem> {
    let item = similar_item_fields(entity);
    if item.is_none() {
        pg_platform::diag::failure("similar_item_dropped", "an item without a position or a usable image address");
    }
    item
}

fn similar_item_fields(entity: &Value) -> Option<SimilarItem> {
    let pos = u32::try_from(entity["pos"].as_u64()?).ok()?;
    let image_url = ResultUrl::parse(&query_param(entity["url"].as_str()?, "img_url")?)?;
    Some(SimilarItem { pos, image_url })
}

/// The decoded value of `key` in a URL's query string.
fn query_param(url: &str, key: &str) -> Option<String> {
    let (_, query) = url.split_once('?')?;
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let mut rest = s.as_bytes();
    let mut out = Vec::with_capacity(rest.len());
    while let [b, tail @ ..] = rest {
        if *b == b'%'
            && let [hi, lo, after @ ..] = tail
            && let Some(v) = std::str::from_utf8(&[*hi, *lo]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            rest = after;
            continue;
        }
        out.push(*b);
        rest = tail;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A results page with the state attribute as Yandex writes it: JSON, HTML-escaped inside the attribute. `groups`
    /// is the inside of `cbirOtherSizes.items`.
    fn results_html(groups: &str) -> String {
        let state = format!(r#"{{"initialState":{{"cbirOtherSizes":{{"items":{{{groups}}}}}}}}}"#);
        let escaped = state.replace('&', "&amp;").replace('"', "&quot;");
        format!(r#"<html><body><div class="Root" id="ImagesApp-Q1" data-state="{escaped}"></div></body></html>"#)
    }

    // The items come in the groups' name order and each group's own order, whatever sizes Yandex states: those are not
    // read, so a listed size that is no size, or a huge one, changes nothing. An item without a URL is skipped.
    #[test]
    fn other_sizes_are_read_in_the_pages_order_and_entities_decoded() {
        let html = results_html(
            r#""small_dups":[{"text":"714×320","url":"https://i.example/a.jpg?w=714&h=320"},{"text":"bad","url":"https://i.example/c.jpg"}],
               "large_dups":[{"text":"4860×6480","url":"https://i.example/b.webp"},{"text":"2560×1150"}]"#,
        );
        let sizes = parse_other_sizes(&html).unwrap();
        let read: Vec<(&str, &str)> = sizes.iter().map(|s| (s.group.as_str(), s.url.original())).collect();
        assert_eq!(
            read,
            [
                ("large_dups", "https://i.example/b.webp"),
                ("small_dups", "https://i.example/a.jpg?w=714&h=320"),
                ("small_dups", "https://i.example/c.jpg"),
            ]
        );
    }

    #[test]
    fn a_page_without_other_sizes_gives_an_empty_list() {
        let html = r#"<div id="ImagesApp-X" data-state="{&quot;initialState&quot;:{}}"></div>"#;
        assert!(parse_other_sizes(html).unwrap().is_empty());
    }

    #[test]
    fn a_page_without_state_is_an_error() {
        assert!(matches!(parse_other_sizes("<html></html>"), Err(YandexError::Unexpected(_))));
    }

    #[test]
    fn similar_page_items_come_from_the_img_url_parameter() {
        let body = r#"{"blocks":[{},{"params":{"adapterData":{"serpList":{
            "items":{"entities":{
                "a":{"pos":1,"image":"//thumbs.example/one.jpg","url":"/images/search?cbir_id=x&img_url=https%3A%2F%2Fa.example%2Fone.jpg&pos=1","origWidth":640,"origHeight":480},
                "b":{"pos":0,"url":"/images/search?img_url=https%3A%2F%2Fb.example%2Ftwo.png%3Fq%3D1","width":300,"height":200}
            }},
            "navi":{"next":"/images/search?p=1"}}}}}]}"#;
        let page = parse_similar_page(body).unwrap();
        assert!(page.has_next);
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[0].pos, 0, "sorted by position");
        assert_eq!(page.items[0].image_url.original(), "https://b.example/two.png?q=1");
        assert_eq!(page.items[1].image_url.original(), "https://a.example/one.jpg");
    }

    /// The number of other sizes kept for one item whose URL is `url`.
    fn kept_other_sizes(url: &str) -> usize {
        let html = results_html(&format!(r#""small_dups":[{{"url":"{url}"}}]"#));
        parse_other_sizes(&html).unwrap().len()
    }

    #[test]
    fn an_other_size_with_another_scheme_is_left_out() {
        assert_eq!(kept_other_sizes("ftp://i.example/a.jpg"), 0);
        assert_eq!(kept_other_sizes("file:///etc/passwd"), 0);
        assert_eq!(kept_other_sizes("https://i.example/a.jpg"), 1);
    }

    #[test]
    fn an_other_size_with_a_user_name_is_left_out() {
        assert_eq!(kept_other_sizes("https://user@i.example/a.jpg"), 0);
        assert_eq!(kept_other_sizes("https://user:pw@i.example/a.jpg"), 0);
    }

    #[test]
    fn an_other_size_without_a_host_is_left_out() {
        assert_eq!(kept_other_sizes("http://"), 0);
        assert_eq!(kept_other_sizes("https://:443/a.jpg"), 0);
    }

    #[test]
    fn a_similar_item_without_a_web_address_is_left_out() {
        let body = r#"{"blocks":[{},{"params":{"adapterData":{"serpList":{
            "items":{"entities":{
                "a":{"pos":0,"url":"/images/search?img_url=ftp%3A%2F%2Fa.example%2Fone.jpg"},
                "b":{"pos":1,"url":"/images/search?img_url=https%3A%2F%2Fu%3Ap%40b.example%2Ftwo.jpg"},
                "c":{"pos":2,"url":"/images/search?img_url=https%3A%2F%2Fc.example%2Fthree.jpg"}
            }},
            "navi":{}}}}}]}"#;
        let page = parse_similar_page(body).unwrap();
        let urls: Vec<&str> = page.items.iter().map(|i| i.image_url.original()).collect();
        assert_eq!(urls, ["https://c.example/three.jpg"]);
    }

    #[test]
    fn similar_page_without_next_link_is_the_last_one() {
        let body = r#"{"blocks":[{},{"params":{"adapterData":{"serpList":{"items":{"entities":{}},"navi":{}}}}}]}"#;
        let page = parse_similar_page(body).unwrap();
        assert!(!page.has_next);
        assert!(page.items.is_empty());
    }

    #[test]
    fn similar_page_without_result_list_is_unexpected() {
        assert!(matches!(parse_similar_page(r#"{"error":"x"}"#), Err(YandexError::Unexpected(_))));
    }

    #[test]
    fn entity_decoding_keeps_double_escapes_intact() {
        assert_eq!(decode_entities("&amp;quot;"), "&quot;");
        assert_eq!(decode_entities("a &b c &#x27;d&#39;"), "a &b c 'd'");
        assert_eq!(decode_entities("&unknown; ok"), "&unknown; ok");
    }

    #[test]
    fn data_state_is_found_on_the_element_that_carries_it() {
        let html = r#"<div class="x"></div><div id="ImagesApp-A" data-state="one"></div><div data-state="two"></div>"#;
        assert_eq!(extract_data_state(html), Some("one"));
    }

    #[test]
    fn a_later_page_that_fails_stops_the_list_with_its_reason() {
        let item = |pos: u32| SimilarItem {
            pos,
            image_url: ResultUrl::parse(&format!("https://u{pos}.example/x.jpg")).unwrap(),
        };
        let page = |n: u32, has_next: bool| -> Result<SimilarPage, YandexError> {
            Ok(SimilarPage { items: vec![item(n)], has_next })
        };
        // Pages 0 and 1 are read; page 2 is a captcha: the list keeps what it has, and says why it stopped.
        let got = read_similar_pages(5, |p| match p {
            0 | 1 => page(p, true),
            _ => Err(YandexError::Captcha),
        })
        .unwrap();
        assert_eq!(got.items.iter().map(|i| i.pos).collect::<Vec<_>>(), [0, 1]);
        assert!(matches!(got.stopped, Some(YandexError::Captcha)));
        // A failure on the first page is the error itself.
        assert!(matches!(read_similar_pages(5, |_| Err(YandexError::Captcha)), Err(YandexError::Captcha)));
        // A list that ends by itself (no next page) has no reason.
        let got = read_similar_pages(5, |p| page(p, p < 1)).unwrap();
        assert_eq!(got.items.len(), 2);
        assert!(got.stopped.is_none());
    }

    #[test]
    fn percent_decoding_handles_truncated_escapes() {
        assert_eq!(percent_decode("a%2Fb%3"), "a/b%3");
        assert_eq!(percent_decode("%E2%9C%93"), "✓");
    }
}
