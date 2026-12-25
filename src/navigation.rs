//! Разбор пользовательского ввода адресной строки: URL, поисковый запрос,
//! локальный файл или запрещённая схема.
//!
//! Правила намеренно не передают неизвестные схемы в системную оболочку:
//! `mailto:`, `ms-settings:`, `javascript:` и подобные возвращают ошибку,
//! которая показывается пользователю в браузере.

use std::net::Ipv4Addr;
use std::path::Path;

use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use url::Url;

/// Поисковик по умолчанию. Запрос кодируется в UTF-8 (кириллица сохраняется).
pub const SEARCH_BASE: &str = "https://ya.ru/search/?";
/// Стартовая страница первого запуска (приоритет ТЗ — YouTube).
pub const START_URL: &str = "https://www.youtube.com/";
/// Внутренняя пустая страница новой вкладки.
pub const BLANK_URL: &str = "about:blank";
/// Заголовок новой вкладки.
pub const NEW_TAB_TITLE: &str = "Новая вкладка";

/// Символы, которые не нужно percent-кодировать в пути файлового URL.
const FILE_PATH_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'<')
    .add(b'>')
    .add(b'`')
    .add(b'#')
    .add(b'?')
    .add(b'%')
    .add(b'{')
    .add(b'}');

/// Результат разбора строки адресной строки.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputAction {
    /// Перейти по нормализованному URL.
    Navigate(String),
    /// Выполнить поиск; значение — уже готовый URL поисковой выдачи.
    Search { query: String, url: String },
    /// Показать пользователю понятную ошибку, никуда не переходя.
    Reject { message: String },
    /// Пустой ввод — ничего не делать.
    Ignore,
}

/// Разбирает текст из адресной строки.
///
/// Поддерживаются:
/// * полные `http://`, `https://`, `file://` и `about:blank`;
/// * адреса без схемы (`example.com`, `youtube.com/watch?v=...`, `localhost:8080`);
/// * IPv4-адреса и `[::1]`;
/// * абсолютные пути Windows (`C:\dir\file.html`, `\\server\share\file`);
/// * всё остальное с пробелами или без похожего на хост вида — поисковый запрос.
///
/// Неизвестные схемы отклоняются и никогда не отправляются в ShellExecute.
pub fn parse_input(input: &str) -> InputAction {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return InputAction::Ignore;
    }

    // Внутренние управляющие символы не должны попадать в URL.
    if trimmed.chars().any(|c| c.is_control()) {
        return InputAction::Reject {
            message: "Адрес содержит управляющие символы и не может быть открыт.".to_string(),
        };
    }

    // about:blank — единственная разрешённая внутренняя страница about:.
    if trimmed.eq_ignore_ascii_case(BLANK_URL) {
        return InputAction::Navigate(BLANK_URL.to_string());
    }

    // Абсолютный путь Windows (C:\..., C:/...).
    if is_windows_drive_path(trimmed) {
        return match windows_path_to_url(trimmed) {
            Some(url) => InputAction::Navigate(url),
            None => InputAction::Reject {
                message: format!("Не удалось преобразовать путь в адрес файла: {trimmed}"),
            },
        };
    }

    // UNC-путь (\\server\share\file).
    if trimmed.starts_with("\\\\") {
        return match unc_path_to_url(trimmed) {
            Some(url) => InputAction::Navigate(url),
            None => InputAction::Reject {
                message: format!("Некорректный сетевой путь: {trimmed}"),
            },
        };
    }

    // Явная схема: "scheme:...".
    if let Some(scheme) = explicit_scheme(trimmed) {
        let lower = scheme.to_ascii_lowercase();

        if (lower == "localhost" || is_ascii_dns_host(scheme))
            && looks_like_host_port(trimmed, scheme.len() + 1)
        {
            return parse_host_without_scheme(trimmed);
        }

        return match lower.as_str() {
            "http" | "https" => match parse_http_url(trimmed) {
                Some(url) => InputAction::Navigate(url.to_string()),
                None => InputAction::Reject {
                    message: format!("Некорректный адрес: {trimmed}. Проверьте имя сайта и порт."),
                },
            },
            "file" => match Url::parse(trimmed) {
                Ok(url) if url.scheme() == "file" => InputAction::Navigate(url.to_string()),
                _ => InputAction::Reject {
                    message: format!("Некорректный путь к файлу: {trimmed}"),
                },
            },
            "about" => InputAction::Reject {
                message: format!(
                    "Внутренняя страница «{trimmed}» не поддерживается. Доступна только about:blank."
                ),
            },
            _ => InputAction::Reject {
                message: format!(
                    "Схема «{}» не поддерживается Chrome-Rust. Адрес не передан в системную оболочку.",
                    scheme
                ),
            },
        };
    }

    // Похоже ли на адрес без схемы?
    if looks_like_host_without_scheme(trimmed) {
        return parse_host_without_scheme(trimmed);
    }

    search_action(trimmed)
}

/// Строит поисковый URL с корректным UTF-8 percent-кодированием.
pub fn search_url(query: &str) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    serializer.append_pair("text", query);
    let encoded = serializer.finish();
    format!("{SEARCH_BASE}{encoded}")
}

fn search_action(query: &str) -> InputAction {
    InputAction::Search {
        query: query.to_string(),
        url: search_url(query),
    }
}

/// Возвращает схему, если строка начинается с `scheme:` по RFC 3986.
fn explicit_scheme(s: &str) -> Option<&str> {
    let mut chars = s.char_indices();
    let (_, first) = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    for (idx, c) in chars {
        if c == ':' {
            return Some(&s[..idx]);
        }
        if !(c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.') {
            return None;
        }
    }
    None
}

fn is_windows_drive_path(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn windows_path_to_url(path: &str) -> Option<String> {
    // Url::from_file_path сам корректно кодирует пробелы и кириллицу.
    if let Ok(url) = Url::from_file_path(Path::new(path)) {
        return Some(url.to_string());
    }
    // Запасной вариант, если путь относительный с точки зрения std или содержит
    // нестандартные разделители: собираем file:/// вручную.
    let normalized = path.replace('\\', "/");
    let encoded = utf8_percent_encode(&normalized, FILE_PATH_SET).to_string();
    if encoded.starts_with('/') {
        Some(format!("file://{encoded}"))
    } else {
        Some(format!("file:///{encoded}"))
    }
}

fn unc_path_to_url(path: &str) -> Option<String> {
    // \\server\share\file -> file://server/share/file
    let rest = path.trim_start_matches('\\');
    let mut parts = rest.splitn(2, '\\');
    let server = parts.next()?.trim();
    if server.is_empty() {
        return None;
    }
    let tail = parts.next().unwrap_or("").replace('\\', "/");
    let tail_encoded = utf8_percent_encode(&tail, FILE_PATH_SET).to_string();
    Some(format!("file://{server}/{tail_encoded}"))
}

fn parse_http_url(raw: &str) -> Option<Url> {
    let (_, after_scheme) = raw.split_once(':')?;
    let authority = after_scheme
        .strip_prefix("//")?
        .split(['/', '\\', '?', '#'])
        .next()?;
    if authority.is_empty() {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host().is_some()).then_some(url)
}

fn is_ascii_dns_host(host: &str) -> bool {
    let Some((_, tld)) = host.rsplit_once('.') else {
        return false;
    };
    tld.len() >= 2
        && tld.bytes().all(|b| b.is_ascii_alphabetic())
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn looks_like_host_port(s: &str, offset: usize) -> bool {
    let rest = &s[offset..];
    let port = rest.split(['/', '?', '#']).next().unwrap_or("");
    !port.is_empty() && port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit())
}

fn looks_like_host_without_scheme(s: &str) -> bool {
    if s.chars().any(char::is_whitespace) {
        return false;
    }
    let authority = s.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return false;
    }

    // localhost[:port]
    let host = strip_port(authority);
    let lower = host.to_ascii_lowercase();

    if lower == "localhost" {
        return true;
    }

    // [::1] или другой IPv6 в скобках.
    if authority.starts_with('[') {
        return authority.contains(']');
    }

    // IPv4.
    if host.parse::<Ipv4Addr>().is_ok() {
        return true;
    }
    // Похоже на IPv4 с числами, но невалидное (999.1.1.1) — это поиск.
    if host.split('.').count() == 4
        && host
            .split('.')
            .all(|p| p.chars().all(|c| c.is_ascii_digit()))
    {
        return false;
    }

    // Доменное имя: должна быть точка и осмысленный суффикс из букв (включая IDN).
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    if labels.iter().any(|l| l.is_empty()) {
        return false;
    }
    let tld = labels[labels.len() - 1];
    tld.chars().count() >= 2 && tld.chars().all(|c| c.is_alphabetic())
}

fn strip_port(authority: &str) -> &str {
    if authority.starts_with('[') {
        return authority.split(']').next().map_or(authority, |h| &h[1..]);
    }
    match authority.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => authority,
    }
}

fn parse_host_without_scheme(s: &str) -> InputAction {
    let authority = s.split(['/', '?', '#']).next().unwrap_or("");
    let host = strip_port(authority).to_ascii_lowercase();

    // Локальные адреса и явные нестандартные порты обычно работают по HTTP.
    let scheme = if host == "localhost" || host.parse::<Ipv4Addr>().is_ok() || host.contains(':') {
        "http"
    } else if let Some((_, port)) = authority.rsplit_once(':') {
        if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && port != "443" {
            "http"
        } else {
            "https"
        }
    } else {
        "https"
    };

    let candidate = format!("{scheme}://{s}");
    match Url::parse(&candidate) {
        Ok(url) if url.host_str().is_some_and(|h| !h.is_empty()) => {
            InputAction::Navigate(url.to_string())
        }
        _ => InputAction::Reject {
            message: format!("Некорректный адрес: {s}"),
        },
    }
}

/// Проверяет, можно ли восстанавливать/загружать URL в браузере.
/// Используется для валидации файла сессии.
pub fn is_allowed_navigation_url(raw: &str) -> bool {
    if raw == BLANK_URL {
        return true;
    }
    if explicit_scheme(raw)
        .is_some_and(|s| s.eq_ignore_ascii_case("https") || s.eq_ignore_ascii_case("http"))
    {
        return parse_http_url(raw).is_some();
    }
    match Url::parse(raw) {
        Ok(url) => match url.scheme() {
            "file" => url.path().len() > 1,
            _ => false,
        },
        Err(_) => false,
    }
}

/// Хост URL в нижнем регистре без завершающей точки.
pub fn host_of(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() { None } else { Some(host) }
}

/// Ключ сайта для исключений блокировки: `www.` отбрасывается,
/// для распространённых двухуровневых зон берутся три метки, иначе две.
pub fn site_key_from_host(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    if host.parse::<Ipv4Addr>().is_ok() || host.contains(':') || !host.contains('.') {
        return host;
    }
    const TWO_LEVEL: &[&str] = &[
        "co.uk", "org.uk", "ac.uk", "gov.uk", "com.ru", "net.ru", "org.ru", "msk.ru", "spb.ru",
        "com.ua", "org.ua", "net.ua", "com.by", "com.kz", "com.tr", "com.au", "co.jp", "co.kr",
        "co.in", "co.nz", "co.za", "com.br", "com.cn", "com.mx", "com.ar", "com.pl", "com.es",
        "co.il", "com.sg", "com.hk", "com.tw",
    ];
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() >= 3 {
        let last_two = format!("{}.{}", labels[labels.len() - 2], labels[labels.len() - 1]);
        if TWO_LEVEL.contains(&last_two.as_str()) {
            return format!(
                "{}.{}.{}",
                labels[labels.len() - 3],
                labels[labels.len() - 2],
                labels[labels.len() - 1]
            );
        }
    }
    if labels.len() >= 2 {
        format!("{}.{}", labels[labels.len() - 2], labels[labels.len() - 1])
    } else {
        host
    }
}

/// Ключ сайта для URL (для исключений блокировки рекламы).
pub fn site_key_of_url(raw: &str) -> Option<String> {
    host_of(raw).map(|h| site_key_from_host(&h))
}

/// Отображаемый в адресной строке URL: пустая строка для about:blank.
pub fn display_url(raw: &str) -> String {
    if raw.is_empty() || raw == BLANK_URL {
        String::new()
    } else {
        raw.to_string()
    }
}

/// Безопасное для логов представление URL: только схема, хост и путь, без query/fragment.
pub fn sanitize_url_for_log(raw: &str) -> String {
    if raw == BLANK_URL {
        return BLANK_URL.to_owned();
    }
    let Ok(mut url) = Url::parse(raw) else {
        return "[invalid URL]".to_owned();
    };
    if !matches!(url.scheme(), "http" | "https" | "file") {
        return "[redacted URL]".to_owned();
    }
    if (!url.username().is_empty() || url.password().is_some())
        && (url.set_password(None).is_err() || url.set_username("").is_err())
    {
        return "[redacted URL]".to_owned();
    }
    url.set_query(None);
    url.set_fragment(None);
    let mut s = url.to_string();
    if s.len() > 200 {
        let mut end = 200;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
        s.push('…');
    }
    s
}

#[cfg(test)]
mod tests {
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
            InputAction::Search { .. }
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
    fn windows_file_paths_become_file_urls() {
        let url = nav(r"C:\Temp\index.html");
        assert_eq!(url, "file:///C:/Temp/index.html");
        let url = nav(r"C:\Мои документы\тест 1.html");
        assert!(url.starts_with("file:///C:/"));
        assert!(url.contains(
            "%D0%9C%D0%BE%D0%B8%20%D0%B4%D0%BE%D0%BA%D1%83%D0%BC%D0%B5%D0%BD%D1%82%D1%8B"
        ));
        assert!(url.ends_with("/%D1%82%D0%B5%D1%81%D1%82%201.html"));
    }

    #[test]
    fn unc_paths_become_file_urls() {
        let url = nav(r"\\server\share\folder\file.txt");
        assert_eq!(url, "file://server/share/folder/file.txt");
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
        assert!(is_allowed_navigation_url("file:///C:/test.html"));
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
}
