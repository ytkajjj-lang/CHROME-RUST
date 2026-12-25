use super::*;

fn nav(input: &str) -> String {
    match parse_input(input) {
        InputAction::Navigate(url) => url,
        other => panic!("ожидался Navigate для {input:?}, получено {other:?}"),
    }
}

fn search(input: &str) -> (String, String) {
    match parse_input(input) {
        InputAction::Search { query, url } => (query, url),
        other => panic!("ожидался Search для {input:?}, получено {other:?}"),
    }
}

#[test]
fn full_urls_are_normalized() {
    assert_eq!(
        nav("https://example.com/a?b=1"),
        "https://example.com/a?b=1"
    );
    assert_eq!(nav("HTTPS://Example.COM/Path"), "https://example.com/Path");
    assert_eq!(
        nav("http://example.com:8080/x"),
        "http://example.com:8080/x"
    );
}

#[test]
fn cyrillic_in_full_url_is_percent_encoded() {
    let url = nav("https://example.com/путь?q=привет");
    assert_eq!(
        url,
        "https://example.com/%D0%BF%D1%83%D1%82%D1%8C?q=%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82"
    );
    assert!(is_allowed_navigation_url(&url));
}

#[test]
fn cyrillic_domain_is_punycoded() {
    let url = nav("пример.рф");
    assert_eq!(url, "https://xn--e1afmkfd.xn--p1ai/");
    assert_eq!(
        nav("https://пример.рф/тест"),
        "https://xn--e1afmkfd.xn--p1ai/%D1%82%D0%B5%D1%81%D1%82"
    );
}

#[test]
fn host_without_scheme_defaults_to_https() {
    assert_eq!(nav("example.com"), "https://example.com/");
    assert_eq!(
        nav("youtube.com/watch?v=abc123"),
        "https://youtube.com/watch?v=abc123"
    );
    assert_eq!(nav("  example.com  "), "https://example.com/");
}

#[test]
fn localhost_and_ipv4_use_http() {
    assert_eq!(nav("localhost:8080/api"), "http://localhost:8080/api");
    assert_eq!(nav("localhost"), "http://localhost/");
    assert_eq!(nav("127.0.0.1:8000/test"), "http://127.0.0.1:8000/test");
    assert_eq!(nav("[::1]:8080/x"), "http://[::1]:8080/x");
}

#[test]
fn explicit_port_selects_http_except_443() {
    assert_eq!(nav("example.com:8080/x"), "http://example.com:8080/x");
    assert_eq!(nav("example.com:443/x"), "https://example.com/x");
}

#[test]
fn search_query_encodes_cyrillic_and_spaces() {
    let (query, url) = search("привет мир");
    assert_eq!(query, "привет мир");
    assert_eq!(
        url,
        "https://ya.ru/search/?text=%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82+%D0%BC%D0%B8%D1%80"
    );
    assert!(is_allowed_navigation_url(&url));
}

#[test]
fn search_query_escapes_reserved_characters() {
    let (_, url) = search("a&b=c+d #1");
    assert_eq!(url, "https://ya.ru/search/?text=a%26b%3Dc%2Bd+%231");
    assert_eq!(search_url(""), "https://ya.ru/search/?text=");
}

#[test]
fn words_and_non_hosts_become_search() {
    assert!(matches!(parse_input("rust"), InputAction::Search { .. }));
    assert!(matches!(
        parse_input("example.com текст"),
        InputAction::Search { .. }
    ));
    assert!(matches!(parse_input("2.5"), InputAction::Search { .. }));
    assert!(matches!(
        parse_input("999.1.1.1"),
        InputAction::Search { .. }
    ));
    assert!(matches!(
        parse_input("что. где"),
        InputAction::Search { .. }
    ));
    assert!(matches!(
        parse_input("youtube.com/watch?v=1 и еще"),
        InputAction::Reject { .. }
    ));
}

#[test]
fn empty_input_is_ignored() {
    assert_eq!(parse_input(""), InputAction::Ignore);
    assert_eq!(parse_input("   \t "), InputAction::Ignore);
}

#[test]
fn unknown_and_dangerous_schemes_are_rejected_not_searched_or_shelled() {
    for input in [
        "javascript:alert(1)",
        "JavaScript:alert(document.cookie)",
        "data:text/html,<h1>x</h1>",
        "vbscript:msgbox(1)",
        "mailto:user@example.com",
        "tel:+79990000000",
        "ms-settings:display",
        "ms-edge://settings",
        "ftp://example.com/file.txt",
        "steam://run/123",
        "chrome://settings",
        "edge://version",
        "blob:https://example.com/uuid",
    ] {
        match parse_input(input) {
            InputAction::Reject { .. } => {}
            other => panic!("схема в {input:?} должна отклоняться, получено {other:?}"),
        }
    }
}

#[test]
fn rejected_message_names_the_scheme() {
    match parse_input("mailto:user@example.com") {
        InputAction::Reject { message } => {
            assert!(message.contains("mailto"));
            assert!(message.contains("не поддерживается"));
        }
        other => panic!("неожиданный результат: {other:?}"),
    }
}

#[test]
fn about_blank_is_allowed_but_other_about_pages_are_not() {
    assert_eq!(nav("about:blank"), "about:blank");
    assert_eq!(nav("ABOUT:BLANK"), "about:blank");
    assert!(matches!(
        parse_input("about:version"),
        InputAction::Reject { .. }
    ));
}

#[test]
fn malformed_http_urls_are_rejected() {
    assert!(matches!(parse_input("http://"), InputAction::Reject { .. }));
    assert!(matches!(
        parse_input("https:///path"),
        InputAction::Reject { .. }
    ));
    assert!(matches!(
        parse_input("https://exa mple.com"),
        InputAction::Reject { .. } | InputAction::Search { .. }
    ));
}

#[test]
fn local_and_share_paths_rejected_without_search_or_navigation() {
    for input in [
        "file:///C:/chromerust-fixture/marker.txt",
        "FILE://fixture.invalid/share/marker.txt",
        r"C:\chromerust-fixture\marker.txt",
        "C:/chromerust-fixture/marker.txt",
        "C:marker.txt",
        r"\\fixture.invalid\share\marker.txt",
        "//fixture.invalid/share/marker.txt",
        r"fixture.invalid\share\marker.txt",
        "fixture/share/marker.txt",
        "fixture/share/my marker.txt",
        "./marker.txt",
        "../marker.txt",
        "/marker.txt",
        "chromerust-marker:ignored",
    ] {
        assert!(
            matches!(parse_input(input), InputAction::Reject { .. }),
            "{input:?}"
        );
        assert!(!is_allowed_navigation_url(input), "{input:?}");
    }
}

#[test]
fn engine_policy_keeps_browser_media_separate_from_address_and_downloads() {
    // All values are inert strings, never dispatched to an OS handler.
    let cases = [
        ("https://example.invalid/fixture", true, true, true, true),
        ("http://127.0.0.1:8000/one", true, true, true, true),
        ("about:blank", true, true, true, false),
        ("about:srcdoc", false, true, true, false),
        ("data:text/plain,fixture", false, true, true, true),
        (
            "blob:https://example.invalid/marker",
            false,
            true,
            true,
            true,
        ),
        ("blob:null/marker", false, true, true, true),
        ("wss://example.invalid/socket", false, false, true, false),
        ("ws://127.0.0.1:8000/socket", false, false, true, false),
        (
            "chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehjai/index.html",
            false,
            true,
            true,
            false,
        ),
        ("chrome://resources/fixture.js", false, false, true, false),
        ("chrome-error://chromewebdata/", false, true, true, false),
        (
            "chrome-extension://fixture.invalid/marker",
            false,
            false,
            false,
            false,
        ),
        ("chrome://fixture.invalid/", false, false, false, false),
        (
            "file:///C:/chromerust-fixture/marker.txt",
            false,
            false,
            false,
            false,
        ),
        (
            "file://fixture.invalid/share/marker.txt",
            false,
            false,
            false,
            false,
        ),
        (
            "blob:file:///C:/chromerust-fixture/marker.txt",
            false,
            false,
            false,
            false,
        ),
        ("blob:chromerust-marker:ignored", false, false, false, false),
        ("chromerust-marker:ignored", false, false, false, false),
        ("CHROMERUST-MARKER:ignored", false, false, false, false),
        ("https:///marker", false, false, false, false),
        ("", false, false, false, false),
    ];
    for (url, address, navigation, resource, download) in cases {
        assert_eq!(is_allowed_navigation_url(url), address, "address {url}");
        assert_eq!(
            is_allowed_engine_navigation_url(url),
            navigation,
            "navigation {url}"
        );
        assert_eq!(
            is_allowed_engine_resource_url(url),
            resource,
            "resource {url}"
        );
        assert_eq!(is_allowed_download_url(url), download, "download {url}");
    }
}

#[test]
fn control_characters_are_rejected() {
    assert!(matches!(
        parse_input("example.com/\u{0007}"),
        InputAction::Reject { .. }
    ));
    assert!(matches!(
        parse_input("https://example.com/\nfoo"),
        InputAction::Reject { .. }
    ));
}

#[test]
fn allowed_navigation_url_validation() {
    assert!(is_allowed_navigation_url("about:blank"));
    assert!(is_allowed_navigation_url("https://example.com/"));
    assert!(is_allowed_navigation_url("http://localhost:8080/"));
    assert!(!is_allowed_navigation_url("file:///C:/test.html"));
    assert!(!is_allowed_navigation_url("javascript:alert(1)"));
    assert!(!is_allowed_navigation_url("data:text/html,hi"));
    assert!(!is_allowed_navigation_url("about:version"));
    assert!(!is_allowed_navigation_url(""));
    assert!(!is_allowed_navigation_url("not a url"));
}

#[test]
fn host_and_site_key_extraction() {
    assert_eq!(
        host_of("https://WWW.Example.com:8443/x"),
        Some("www.example.com".into())
    );
    assert_eq!(site_key_from_host("www.example.com"), "example.com");
    assert_eq!(site_key_from_host("a.b.example.com"), "example.com");
    assert_eq!(site_key_from_host("www.bbc.co.uk"), "bbc.co.uk");
    assert_eq!(site_key_from_host("news.shop.co.uk"), "shop.co.uk");
    assert_eq!(site_key_from_host("sub.example.co.uk"), "example.co.uk");
    assert_eq!(site_key_from_host("localhost"), "localhost");
    assert_eq!(site_key_from_host("127.0.0.1"), "127.0.0.1");
    assert_eq!(site_key_from_host("example.com."), "example.com");
    assert_eq!(
        site_key_of_url("https://www.youtube.com/watch?v=1"),
        Some("youtube.com".into())
    );
    assert_eq!(site_key_of_url("about:blank"), None);
}

#[test]
fn display_url_hides_blank() {
    assert_eq!(display_url("about:blank"), "");
    assert_eq!(display_url(""), "");
    assert_eq!(display_url("https://example.com/"), "https://example.com/");
}

#[test]
fn sanitize_for_log_drops_query_and_fragment() {
    assert_eq!(
        sanitize_url_for_log("https://example.com/path?token=secret#frag"),
        "https://example.com/path"
    );
    assert_eq!(
        sanitize_url_for_log("https://example.com/"),
        "https://example.com/"
    );
}
#[test]
fn ambiguous_idn_uses_syntax_not_an_online_tld_lookup() {
    assert_eq!(nav("что.где"), nav("https://что.где"));
}

#[test]
fn search_encodes_one_query_pair() {
    for query in ["rust", "привет мир", "a&b=c+d #1", ""] {
        let url = Url::parse(&search_url(query)).unwrap();
        let pairs: Vec<_> = url.query_pairs().collect();
        assert_eq!(pairs.len(), 1);
        assert_eq!(&*pairs[0].0, "text");
        assert_eq!(&*pairs[0].1, query);
    }
}

#[test]
fn host_port_does_not_admit_malformed_ports_or_external_schemes() {
    assert_eq!(
        nav("test-box.example.com:81/?a=b#c"),
        "http://test-box.example.com:81/?a=b#c"
    );
    for bad in [
        "example.com:65536",
        "example.com:",
        "example.com:foo",
        "example.com:8080@other.example",
        "foo+bar.com:8080",
        "example..com:8080",
        "javascript:123",
        "data:123",
        "mailto:123",
        "ms-settings:123",
        "about:123",
    ] {
        assert!(
            matches!(parse_input(bad), InputAction::Reject { .. }),
            "{bad:?}"
        );
    }
}

#[test]
fn explicit_http_needs_an_authority_for_input_and_sessions() {
    for bad in [
        "https:///path",
        "http://",
        "https://?q=x",
        "https://#x",
        "https:/example.com",
    ] {
        assert!(
            matches!(parse_input(bad), InputAction::Reject { .. }),
            "{bad:?}"
        );
        assert!(!is_allowed_navigation_url(bad));
    }
    assert!(is_allowed_navigation_url("https://[::1]:443/a"));
}

#[test]
fn log_sanitizer_removes_userinfo_and_avoids_raw_input() {
    for input in [
        "https://demo:placeholder@example.invalid/p?q=1#frag",
        "https://demo@example.invalid/p",
    ] {
        assert_eq!(sanitize_url_for_log(input), "https://example.invalid/p");
    }
    assert_eq!(
        sanitize_url_for_log(&format!("{}é", "x".repeat(79))),
        "[invalid URL]"
    );
    assert_eq!(
        sanitize_url_for_log("data:text/plain,example"),
        "[redacted URL]"
    );
    assert_eq!(sanitize_url_for_log("about:blank"), "about:blank");
}
