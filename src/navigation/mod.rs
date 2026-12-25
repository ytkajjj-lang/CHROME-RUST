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

mod policy;
pub use policy::*;

#[cfg(test)]
mod tests;
