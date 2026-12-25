//! Offline, renderer-only home page. Model/session retain the inert about:blank
//! sentinel. No HTTP request, AI connection, account, file access or OS bridge
//! is needed for the page itself. All network links require a user action.
use super::BLANK_URL;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::sync::OnceLock;

const HTML: &str = include_str!("home.html");
static HOME_URL: OnceLock<String> = OnceLock::new();

fn local_page_url() -> &'static str {
    HOME_URL.get_or_init(|| {
        format!(
            "data:text/html;charset=utf-8,{}",
            utf8_percent_encode(HTML, NON_ALPHANUMERIC)
        )
    })
}

/// The exact native model blank sentinel gets a static renderer page. No
/// other user-entered address is altered.
pub(crate) fn engine_url(url: &str) -> &str {
    if url == BLANK_URL {
        local_page_url()
    } else {
        url
    }
}

/// When CEF back/forward returns to our exact generated data URL, expose the
/// blank model sentinel again. Arbitrary data pages remain unpersistable.
pub(crate) fn model_url(url: &str) -> &str {
    let same_page = url == local_page_url()
        || (url.len() <= local_page_url().len()
            && url
                .strip_prefix("data:text/html;charset=utf-8,")
                .is_some_and(|body| {
                    percent_encoding::percent_decode_str(body)
                        .decode_utf8()
                        .is_ok_and(|text| text == HTML)
                }));
    if same_page { BLANK_URL } else { url }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn home_is_static_and_round_trips_only_exact_local_page() {
        let page = engine_url(BLANK_URL);
        assert!(page.starts_with("data:text/html;charset=utf-8,"));
        let body = percent_encoding::percent_decode_str(page.split_once(',').unwrap().1)
            .decode_utf8()
            .unwrap();
        assert_eq!(body, HTML);
        assert_eq!(model_url(page), BLANK_URL);
        assert_eq!(
            model_url("data:text/html,unrelated"),
            "data:text/html,unrelated"
        );
        assert_eq!(engine_url("https://example.test/"), "https://example.test/");
        assert!(!HTML.contains("<script"));
        assert!(!HTML.contains("<iframe"));
        assert!(!HTML.contains("src=\"http"));
        assert!(HTML.contains("default-src 'none'"));
    }
}
