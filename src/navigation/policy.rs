//! Navigation allowlist, origin/site keys and sanitized display.
use super::*;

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
