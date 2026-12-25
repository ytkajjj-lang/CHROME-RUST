//! Разбор пользовательского ввода адресной строки: сетевой URL, поисковый
//! запрос или запрещённая схема/файловый путь.
//!
//! Правила намеренно не передают неизвестные схемы в системную оболочку:
//! `mailto:`, `ms-settings:`, `javascript:` и подобные возвращают ошибку,
//! которая показывается пользователю в браузере.

use std::net::Ipv4Addr;
use url::Url;

pub mod home;
mod search;
pub use search::{
    MAX_SEARCH_QUERY_UNITS, MAX_SEARCH_TEMPLATE_BYTES, SearchError, SearchField, SearchForm,
    SearchProvider, SearchTemplate,
};

/// Поисковик по умолчанию. Запрос кодируется в UTF-8 (кириллица сохраняется).
pub const SEARCH_BASE: &str = "https://ya.ru/search/?";
/// Local offline new tab on first launch; no external site needed to show it.
pub const START_URL: &str = BLANK_URL;
/// Внутренняя пустая страница новой вкладки.
pub const BLANK_URL: &str = "about:blank";
/// Заголовок новой вкладки.
pub const NEW_TAB_TITLE: &str = "Новая вкладка";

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
/// * полные `http://`, `https://` и `about:blank`;
/// * адреса без схемы (`example.com`, `youtube.com/watch?v=...`, `localhost:8080`);
/// * IPv4-адреса и `[::1]`;
/// * остальные обычные слова и фразы — поисковый запрос.
/// * пути к локальным файлам/сетевым папкам отклоняются без поиска.
///
/// Неизвестные схемы отклоняются и никогда не отправляются в ShellExecute.
pub fn parse_input(input: &str) -> InputAction {
    parse_input_with_provider(input, &SearchProvider::default())
}

pub fn parse_input_with_provider(input: &str, provider: &SearchProvider) -> InputAction {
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

    // Never turn a local/network file path into a URL or search query. This
    // includes UNC/protocol-relative forms and Windows drive-relative notation.
    if looks_like_file_path(trimmed) {
        return rejected_file_path();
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
            "file" => rejected_file_path(),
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

    // A slash-separated string without a recognized host is ambiguous with a
    // local/share path; fail closed rather than send its components to search.
    if trimmed.contains('/') {
        return rejected_file_path();
    }

    search_action(trimmed, provider)
}

/// Строит поисковый URL с корректным UTF-8 percent-кодированием.
pub fn search_url(query: &str) -> String {
    // Keep the original convenience API; the provider now owns the only URL
    // builder. Invalid file/scheme/control input returns no navigable URL.
    SearchProvider::default()
        .search_url(query)
        .unwrap_or_default()
}

fn search_action(query: &str, provider: &SearchProvider) -> InputAction {
    match provider.search_url(query) {
        Ok(url) => InputAction::Search {
            query: query.to_string(),
            url,
        },
        Err(error) => InputAction::Reject {
            message: error.to_string(),
        },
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

fn looks_like_file_path(s: &str) -> bool {
    let bytes = s.as_bytes();
    s.contains('\\')
        || s.starts_with('/')
        || s.starts_with("./")
        || s.starts_with("../")
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && matches!(bytes[1], b':' | b'|'))
}

fn rejected_file_path() -> InputAction {
    InputAction::Reject {
        message: "Локальные и сетевые файловые пути заблокированы.".to_owned(),
    }
}

fn parse_http_url(raw: &str) -> Option<Url> {
    if raw.chars().any(char::is_control) || raw.contains('\\') {
        return None;
    }
    let (_, after_scheme) = raw.split_once(':')?;
    let authority = after_scheme
        .strip_prefix("//")?
        .split(['/', '?', '#'])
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

mod policy;
pub(crate) use policy::exact_host;
pub use policy::*;

#[cfg(test)]
mod tests;
