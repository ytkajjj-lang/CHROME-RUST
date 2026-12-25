//! URL, page metadata, bookmark and preference sanitization at persistence boundaries.
use super::{Bookmark, MAX_BOOKMARKS, Preferences};
use crate::navigation::{BLANK_URL, is_allowed_navigation_url};
use std::collections::HashSet;
use url::Url;

pub(super) const MAX_EXCEPTIONS: usize = 1024;
const MAX_URL_BYTES: usize = 16_384;
const MAX_TITLE_CHARS: usize = 512;

/// Canonical allowed URL, with username/password removed. Do not scrape passwords,
/// form values or other page state. Preserve ordinary query/fragment parameters,
/// but omit parameters explicitly named as passwords/authentication credentials.
pub(super) fn safe_persist_url(raw: &str) -> Option<String> {
    if raw.len() > MAX_URL_BYTES || raw.chars().any(char::is_control) {
        return None;
    }
    if !is_allowed_navigation_url(raw) {
        return None;
    }
    let mut url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https" | "file" | "about") {
        return None;
    }
    if !url.username().is_empty() {
        url.set_username("").ok()?;
    }
    if url.password().is_some() {
        url.set_password(None).ok()?;
    }
    if let Some(cleaned) = url.query().and_then(strip_auth_parameters) {
        url.set_query((!cleaned.is_empty()).then_some(&cleaned));
    }
    if let Some(cleaned) = url.fragment().and_then(strip_auth_parameters) {
        url.set_fragment((!cleaned.is_empty()).then_some(&cleaned));
    }
    let result = url.to_string();
    (result.len() <= MAX_URL_BYTES).then_some(result)
}

/// Returns Some only when an explicitly credential-named key was removed. Split
/// raw pairs rather than re-encoding unrelated values or changing their order.
fn strip_auth_parameters(raw: &str) -> Option<String> {
    let mut changed = false;
    let retained: Vec<&str> = raw
        .split('&')
        .filter(|pair| {
            let Some((key, _)) = pair.split_once('=') else {
                return true;
            };
            let decoded_key = url::form_urlencoded::parse(key.as_bytes())
                .next()
                .map(|(key, _)| key.to_ascii_lowercase())
                .unwrap_or_default();
            let credential = matches!(
                decoded_key.as_str(),
                "password"
                    | "passwd"
                    | "access_token"
                    | "refresh_token"
                    | "id_token"
                    | "auth_token"
                    | "oauth_token"
                    | "authorization"
                    | "client_secret"
                    | "api_key"
                    | "apikey"
                    | "session_token"
            );
            changed |= credential;
            !credential
        })
        .collect();
    changed.then(|| retained.join("&"))
}

pub(super) fn safe_title(title: &str, raw_url: &str, url: &str) -> String {
    // WebView may use the URL itself as fallback document title. Avoid retaining
    // userinfo in that title or other URL-shaped titles.
    let cleaned = if !raw_url.is_empty() && title.contains(raw_url) {
        title.replace(raw_url, url)
    } else {
        safe_persist_url(title).unwrap_or_else(|| title.to_string())
    };
    cleaned
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE_CHARS)
        .collect()
}

pub(super) fn sanitized_bookmarks(bookmarks: &[Bookmark]) -> Vec<Bookmark> {
    let mut seen = HashSet::new();
    bookmarks
        .iter()
        .filter_map(|bookmark| {
            let url = safe_persist_url(&bookmark.url)?;
            if url == BLANK_URL || !seen.insert(url.clone()) {
                return None;
            }
            Some(Bookmark {
                title: safe_title(&bookmark.title, &bookmark.url, &url),
                url,
            })
        })
        .take(MAX_BOOKMARKS)
        .collect()
}

pub(super) fn sanitized_preferences(prefs: &Preferences) -> Preferences {
    let mut seen = HashSet::new();
    let ad_block_exceptions = prefs
        .ad_block_exceptions
        .iter()
        .filter_map(|raw| {
            let raw = raw.trim().trim_end_matches('.');
            if raw.is_empty()
                || raw.len() > 253
                || raw.chars().any(|c| c.is_control() || c.is_whitespace())
                || raw.contains(['@', '/', '\\', '?', '#', '%'])
            {
                return None;
            }
            let host = url::Host::parse(raw).ok()?.to_string().to_ascii_lowercase();
            if host.is_empty() || host.len() > 253 {
                return None;
            }
            seen.insert(host.clone()).then_some(host)
        })
        .take(MAX_EXCEPTIONS)
        .collect();
    Preferences {
        ad_block_enabled: prefs.ad_block_enabled,
        history_enabled: prefs.history_enabled,
        check_updates_on_start: prefs.check_updates_on_start,
        ad_block_exceptions,
    }
}
