//! Navigation allowlist, origin/site keys and sanitized display.
use super::*;

/// Проверяет, можно ли восстанавливать/загружать URL в браузере.
/// Используется для валидации файла сессии.
pub fn is_allowed_navigation_url(raw: &str) -> bool {
    if raw.chars().any(char::is_control) || raw.contains('\\') {
        return false;
    }
    if raw == BLANK_URL {
        return true;
    }
    if explicit_scheme(raw)
        .is_some_and(|s| s.eq_ignore_ascii_case("https") || s.eq_ignore_ascii_case("http"))
    {
        return parse_http_url(raw).is_some();
    }
    false
}

const PDF_EXTENSION_ID: &str = "mhjfbmdgcfjbbpaeojofohoefgiehjai";

fn allowed_internal_authority(url: &Url, host: &str) -> bool {
    url.host_str() == Some(host)
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
}

// Internal URLs are validated only for engine callbacks; they are never inputs
// to the address bar, session restoration or OS shell.
fn allowed_blob_or_data(raw: &str) -> bool {
    let Some((scheme, rest)) = raw.split_once(':') else {
        return false;
    };
    if raw.chars().any(char::is_control) {
        return false;
    }
    if scheme.eq_ignore_ascii_case("data") {
        return rest.contains(',');
    }
    if !scheme.eq_ignore_ascii_case("blob") || rest.contains('\\') {
        return false;
    }
    // Chromium also creates blob URLs for opaque (sandboxed) documents.
    if let Some(id) = rest.strip_prefix("null/") {
        return !id.is_empty();
    }
    let Ok(origin_url) = Url::parse(rest) else {
        return false;
    };
    match origin_url.scheme() {
        "http" | "https" => is_allowed_navigation_url(rest) && origin_url.path().len() > 1,
        "chrome-extension" => allowed_internal_authority(&origin_url, PDF_EXTENSION_ID),
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EngineUse {
    Navigation,
    Resource,
    Download,
}

// Classify by exact scheme before parsing; ordinary HTTP(S) uses a single
// strict URL parse, unknown schemes require no URL parser allocation. CEF
// provides canonical URLs, but do not assume missing/malformed URLs are safe.
fn engine_url_allowed(raw: &str, usage: EngineUse) -> bool {
    let Some(scheme) = explicit_scheme(raw) else {
        return false;
    };
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        return is_allowed_navigation_url(raw);
    }
    if scheme.eq_ignore_ascii_case("blob") || scheme.eq_ignore_ascii_case("data") {
        return allowed_blob_or_data(raw);
    }
    if usage == EngineUse::Download || raw.chars().any(char::is_control) || raw.contains('\\') {
        return false;
    }
    if scheme.eq_ignore_ascii_case("about") {
        return Url::parse(raw)
            .is_ok_and(|url| matches!(url.path(), "blank" | "srcdoc") && url.host().is_none());
    }
    if scheme.eq_ignore_ascii_case("chrome-error") {
        return Url::parse(raw).is_ok_and(|url| allowed_internal_authority(&url, "chromewebdata"));
    }
    if scheme.eq_ignore_ascii_case("chrome-extension") {
        return Url::parse(raw).is_ok_and(|url| allowed_internal_authority(&url, PDF_EXTENSION_ID));
    }
    if usage == EngineUse::Resource {
        if scheme.eq_ignore_ascii_case("ws") || scheme.eq_ignore_ascii_case("wss") {
            return raw
                .split_once(':')
                .is_some_and(|(_, rest)| rest.starts_with("//"))
                && Url::parse(raw).is_ok_and(|url| url.host().is_some());
        }
        if scheme.eq_ignore_ascii_case("chrome") {
            return Url::parse(raw).is_ok_and(|url| allowed_internal_authority(&url, "resources"));
        }
    }
    false
}

/// Engine-generated frame navigation, not a user-entered address. No file or
/// unknown protocol, no generic chrome://, only the built-in PDF extension.
pub fn is_allowed_engine_navigation_url(raw: &str) -> bool {
    engine_url_allowed(raw, EngineUse::Navigation)
}

/// Non-navigation resource loads may use WebSockets or Chromium's own built-in
/// resource host. This does not grant any additional renderer permissions.
pub fn is_allowed_engine_resource_url(raw: &str) -> bool {
    engine_url_allowed(raw, EngineUse::Resource)
}

/// A save-to-disk request still has to be handled by the browser's download
/// manager. No file or unknown OS protocol is an allowed source.
pub fn is_allowed_download_url(raw: &str) -> bool {
    engine_url_allowed(raw, EngineUse::Download)
}

/// A stored exact host, not a URL/pattern. Reuse at persistence and live-filter boundaries.
pub(crate) fn exact_host(raw: &str) -> Option<String> {
    let raw = raw.trim_end_matches('.');
    if raw.is_empty()
        || raw.len() > 253
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || raw.contains(['@', '/', '\\', '?', '#', '%'])
    {
        return None;
    }
    let host = url::Host::parse(raw).ok()?.to_string().to_ascii_lowercase();
    (!host.is_empty() && host.len() <= 253).then_some(host)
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
    if !matches!(url.scheme(), "http" | "https") {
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
