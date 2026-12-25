//! Offline, renderer-only home page. Model/session retain the inert about:blank
//! sentinel. No HTTP request, AI connection, account, file access or OS bridge
//! is needed for the page itself. All network links require a user action.
use super::{BLANK_URL, MAX_SEARCH_QUERY_UNITS, SearchField};
use crate::model::Preferences;
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

const TEMPLATE: &str = include_str!("home.html");
const BRAND: &str = include_str!("../window/brand.svg");
const PREFIX: &str = "data:text/html;charset=utf-8,";
// The v-mode HTML pattern is matched against the entire field. Keep the
// existing address bar's conservative refusal to send ambiguous file paths
// (slash separated relative paths included) and explicit schemes to search.
// This is ordinary browser form constraint validation, not a JS/OS bridge.
const QUERY_PATTERN: &str =
    r"(?!\s*[A-Za-z][A-Za-z0-9+.\-]*:)(?!\s*[A-Za-z]\|)(?=.*\S)[^\/\\\p{Cc}]+";
const MAX_RECENT_PAGES: usize = 64;
/// A live renderer's own generated pages do not depend on other tabs' activity.
/// The stricter of the entry and payload budgets wins; old evicted data remains
/// non-restorable rather than gaining any broader trust.
const MAX_VIEW_HOME_ENTRIES: usize = 96;
const MAX_VIEW_HOME_BYTES: usize = 512 * 1024;
const MAX_HOME_URL_BYTES: usize = 64 * 1024;
static DEFAULT_HOME: OnceLock<HomePage> = OnceLock::new();
static RECENT: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomePage {
    html: String,
    uri: String,
}
impl HomePage {
    pub fn new(prefs: &Preferences) -> Self {
        let form = prefs.search_provider.form();
        let mut fields = String::new();
        for field in &form.fields {
            match field {
                SearchField::Query { name } => fields.push_str(&format!(
                    "<input aria-label=\"Поиск в интернете\" aria-describedby=\"search-provider\" name=\"{}\" type=\"search\" placeholder=\"Поиск в интернете…\" required autocomplete=\"off\" maxlength=\"{MAX_SEARCH_QUERY_UNITS}\" pattern=\"{}\" title=\"Текст без файловых путей или схем адресов\">", escape(name), escape(QUERY_PATTERN))),
                SearchField::Fixed { name, value } => fields.push_str(&format!(
                    "<input type=\"hidden\" name=\"{}\" value=\"{}\">", escape(name), escape(value))),
            }
        }
        let theme = prefs.theme;
        let brand = BRAND.replacen("<svg ", "<svg role=\"img\" aria-label=\"Chrome-Rust\" ", 1);
        // Expand only tokens found in the constant template, once. Never
        // interpret tokens that happen to be present in escaped user values.
        let mut html = String::with_capacity(TEMPLATE.len() + fields.len());
        let mut rest = TEMPLATE;
        while let Some((before, after)) = rest.split_once("{{") {
            html.push_str(before);
            let (token, tail) = after.split_once("}}").expect("closed template token");
            let value = match token {
                "ORIGIN" => escape(&form.origin),
                "ACTION" => escape(&form.action),
                "HOST" => escape(&form.host),
                "FIELDS" => fields.clone(),
                "BRAND" => brand.clone(),
                "SCHEME" => if theme.is_dark() { "dark" } else { "light" }.into(),
                "BACKGROUND" => theme.background().hex(),
                "TEXT" => theme.text().hex(),
                "SECONDARY" => theme.secondary().hex(),
                "TOOLBAR" => theme.toolbar().hex(),
                "CONTROL" => theme.control().hex(),
                "HOVER" => theme.hover().hex(),
                "ACCENT" => theme.accent().hex(),
                "DIVIDER" => theme.divider().hex(),
                _ => panic!("unknown template token"),
            };
            html.push_str(&value);
            rest = tail;
        }
        html.push_str(rest);
        let uri = format!("{PREFIX}{}", utf8_percent_encode(&html, NON_ALPHANUMERIC));
        debug_assert!(uri.len() <= MAX_HOME_URL_BYTES);
        Self { html, uri }
    }
    pub fn html(&self) -> &str {
        &self.html
    }
    pub fn engine_url<'a>(&'a self, url: &'a str) -> &'a str {
        if url == BLANK_URL {
            remember(&self.html);
            &self.uri
        } else {
            url
        }
    }
    pub fn matches(&self, url: &str) -> bool {
        url == self.uri || decode_home(url).is_some_and(|body| body == self.html)
    }
    /// Per-view snapshot: even if other generated pages have aged out of the
    /// bounded shared cache, this view's exact current home remains recognized.
    pub fn model_url<'a>(&self, url: &'a str) -> &'a str {
        if self.matches(url) {
            BLANK_URL
        } else {
            model_url(url)
        }
    }
}
/// Per-renderer history of actual generated home documents. Native UI owners
/// retain this alongside the corresponding view (including back/forward). No
/// renderer-provided bytes can be inserted: only `about:blank` generation adds
/// an identity. Boxed strings bound retained payload without keeping spare
/// String capacity or a second copy of the encoded URI.
#[derive(Default)]
pub struct HomeHistory {
    pages: VecDeque<Box<str>>,
    bytes: usize,
}
impl HomeHistory {
    pub fn engine_url_with(&mut self, url: &str, prefs: &Preferences) -> String {
        if url != BLANK_URL {
            return url.to_owned();
        }
        let HomePage { html, uri } = HomePage::new(prefs);
        remember(&html); // legacy/global compatibility cache is still bounded
        self.remember(html.into_boxed_str());
        uri
    }
    fn remember(&mut self, html: Box<str>) {
        if let Some(i) = self.pages.iter().position(|v| v.as_ref() == html.as_ref()) {
            // Revisit a known home without accumulating duplicate identity bytes.
            let existing = self.pages.remove(i).expect("located home identity");
            self.pages.push_front(existing);
            return;
        }
        let size = html.len();
        if size > MAX_VIEW_HOME_BYTES {
            return;
        }
        while self.pages.len() >= MAX_VIEW_HOME_ENTRIES || self.bytes + size > MAX_VIEW_HOME_BYTES {
            let Some(old) = self.pages.pop_back() else {
                break;
            };
            self.bytes -= old.len();
        }
        self.bytes += size;
        self.pages.push_front(html);
    }
    /// Decode at most once. Exact retained bytes (or the bounded compatible
    /// fallback) map to blank; lookalike or arbitrary data URLs stay data.
    pub fn model_url<'a>(&self, url: &'a str) -> &'a str {
        let Some(body) = decode_home(url) else {
            return url;
        };
        if self.pages.iter().any(|html| html.as_ref() == body.as_ref())
            || known_global_body(body.as_ref())
        {
            BLANK_URL
        } else {
            url
        }
    }
}
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}
fn remember(html: &str) {
    if let Ok(mut recent) = RECENT.lock() {
        if let Some(i) = recent.iter().position(|v| v == html) {
            recent.remove(i);
        }
        recent.push_front(html.to_owned());
        recent.truncate(MAX_RECENT_PAGES);
    }
}
fn default_home() -> &'static HomePage {
    DEFAULT_HOME.get_or_init(|| HomePage::new(&Preferences::default()))
}
fn decode_home(url: &str) -> Option<std::borrow::Cow<'_, str>> {
    if url.len() > MAX_HOME_URL_BYTES {
        return None;
    }
    percent_decode_str(url.strip_prefix(PREFIX)?)
        .decode_utf8()
        .ok()
}
/// Legacy default entry point (does not change user-provided addresses).
pub fn engine_url(url: &str) -> &str {
    default_home().engine_url(url)
}
/// Compatibility entry point for code without a live view identity. Native
/// views should use `HomeHistory::engine_url_with` so unrelated tabs cannot
/// evict the identity of their still-live home from the fallback cache.
pub fn engine_url_with_preferences(url: &str, prefs: &Preferences) -> String {
    if url == BLANK_URL {
        HomePage::new(prefs).engine_url(url).to_owned()
    } else {
        url.to_owned()
    }
}
/// Back/forward can return to a generated page with earlier preferences. Only
/// exact generated bytes (including equivalent percent encoding) map to blank.
/// Evicted or arbitrary data pages stay data and cannot enter session/history.
pub fn model_url(url: &str) -> &str {
    let Some(body) = decode_home(url) else {
        return url;
    };
    if known_global_body(body.as_ref()) {
        BLANK_URL
    } else {
        url
    }
}
fn known_global_body(body: &str) -> bool {
    body == default_home().html
        || RECENT
            .lock()
            .is_ok_and(|recent| recent.iter().any(|html| html == body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{SearchProvider, ThemePalette};
    // These tests intentionally evict the compatibility cache. Serialize them
    // with the other home-cache tests rather than introducing order flakiness.
    static HOME_TEST_LOCK: Mutex<()> = Mutex::new(());
    fn varied_prefs(index: usize, large: bool) -> Preferences {
        // Syntactically valid, inert example provider. No HTTP is performed.
        let fixed = if large {
            "%26".repeat(500)
        } else {
            String::new()
        };
        Preferences {
            search_provider: SearchProvider::custom(&format!(
                "https://search.example.org/find?q={{query}}&variant={index}&format={fixed}"
            ))
            .unwrap(),
            ..Preferences::default()
        }
    }
    #[test]
    fn home_is_static_and_round_trips_only_exact_local_page() {
        let _guard = HOME_TEST_LOCK.lock().unwrap();
        let page = engine_url(BLANK_URL);
        assert!(page.starts_with(PREFIX));
        let html = decode_home(page).unwrap();
        assert_eq!(html, default_home().html());
        assert_eq!(model_url(page), BLANK_URL);
        assert_eq!(
            model_url("data:text/html,unrelated"),
            "data:text/html,unrelated"
        );
        assert_eq!(engine_url("https://example.test/"), "https://example.test/");
        assert!(!html.contains("<script"));
        assert!(!html.contains("<iframe"));
        assert!(!html.contains("src=\"http"));
        assert!(html.contains("default-src 'none'"));
        assert!(html.contains("form-action https://ya.ru;"));
    }
    #[test]
    fn dynamic_exact_snapshots_and_strict_form_escaping() {
        let _guard = HOME_TEST_LOCK.lock().unwrap();
        let prefs=Preferences{search_provider:SearchProvider::custom("https://search.example.org/find?lang=%22%3E%3Cscript%3E&q={query}&format=a%26b%3Dc&tokenized=%7B%7BHOST%7D%7D").unwrap(),theme:ThemePalette::light(),..Preferences::default()};
        let page = HomePage::new(&prefs);
        let html = page.html();
        assert!(html.contains("form-action https://search.example.org;"));
        assert!(html.contains("action=\"https://search.example.org/find\""));
        assert!(html.contains("Запрос отправится на search.example.org"));
        assert!(html.contains("name=\"lang\" value=\"&quot;&gt;&lt;script&gt;\""));
        assert!(html.contains("name=\"format\" value=\"a&amp;b=c\""));
        assert!(html.contains("name=\"tokenized\" value=\"{{HOST}}\""));
        assert!(!html.contains("<script>"));
        assert!(html.contains("color-scheme: light"));
        let uri = page.engine_url(BLANK_URL);
        assert_eq!(page.model_url(uri), BLANK_URL);
        assert_eq!(model_url(uri), BLANK_URL);
        let old = uri.to_owned();
        let next = engine_url_with_preferences(
            BLANK_URL,
            &Preferences {
                search_provider: SearchProvider::DuckDuckGo,
                ..Preferences::default()
            },
        );
        assert_ne!(old, next);
        assert_eq!(model_url(&old), BLANK_URL);
        assert_eq!(model_url(&next), BLANK_URL);
        let fake = format!(
            "{PREFIX}{}",
            utf8_percent_encode(&format!("{} ", html), NON_ALPHANUMERIC)
        );
        assert_eq!(model_url(&fake), fake);
        assert_eq!(page.model_url(&fake), fake);
    }
    #[test]
    fn no_external_fetch_is_needed_to_render_home() {
        let _guard = HOME_TEST_LOCK.lock().unwrap();
        let page = HomePage::new(&Preferences::default());
        for marker in [
            "script-src 'none'",
            "connect-src 'none'",
            "content=\"no-referrer\"",
            "pattern=\"",
            "method=\"get\"",
        ] {
            assert!(page.html().contains(marker));
        }
        assert_eq!(page.html().matches("type=\"search\"").count(), 1);
        assert!(!page.html().contains("http-equiv=\"refresh\""));
        for p in [
            SearchProvider::Yandex,
            SearchProvider::Google,
            SearchProvider::DuckDuckGo,
        ] {
            let p = Preferences {
                search_provider: p,
                ..Preferences::default()
            };
            assert!(HomePage::new(&p).html().contains(p.search_provider.host()));
        }
    }
    #[test]
    fn live_view_identity_survives_unrelated_global_eviction() {
        let _guard = HOME_TEST_LOCK.lock().unwrap();
        let mut live = HomeHistory::default();
        let old = live.engine_url_with(BLANK_URL, &varied_prefs(10_000, false));
        assert_eq!(live.model_url(&old), BLANK_URL);
        for i in 0..MAX_RECENT_PAGES + 2 {
            let other = engine_url_with_preferences(BLANK_URL, &varied_prefs(i, false));
            assert_ne!(other, old);
        }
        assert_eq!(
            model_url(&old),
            old,
            "fallback cache should actually evict old identity"
        );
        assert_eq!(
            live.model_url(&old),
            BLANK_URL,
            "other views cannot evict this live view's identity"
        );
        let fake = format!(
            "{PREFIX}{}",
            utf8_percent_encode(
                &format!("{} ", decode_home(&old).unwrap()),
                NON_ALPHANUMERIC
            )
        );
        assert_eq!(live.model_url(&fake), fake);
        // Navigations to arbitrary data do not register them as local homes.
        assert_eq!(
            live.engine_url_with(&fake, &varied_prefs(10_000, false)),
            fake
        );
        assert_eq!(live.model_url(&fake), fake);
        assert_eq!(live.pages.len(), 1);
        let reencoded = format!(
            "{PREFIX}{}",
            old.strip_prefix(PREFIX).unwrap().replace("%3C", "%3c")
        );
        assert_eq!(live.model_url(&reencoded), BLANK_URL);
    }
    #[test]
    fn per_view_history_is_bounded_by_count_and_payload_and_deduplicates() {
        let _guard = HOME_TEST_LOCK.lock().unwrap();
        for large in [false, true] {
            let mut view = HomeHistory::default();
            let start = if large { 90_000 } else { 80_000 };
            let first = view.engine_url_with(BLANK_URL, &varied_prefs(start, large));
            for i in start + 1..start + MAX_VIEW_HOME_ENTRIES * 2 {
                let prefs = varied_prefs(i, large);
                let uri = view.engine_url_with(BLANK_URL, &prefs);
                assert_eq!(view.model_url(&uri), BLANK_URL);
                assert!(view.pages.len() <= MAX_VIEW_HOME_ENTRIES);
                assert!(view.bytes <= MAX_VIEW_HOME_BYTES);
                assert_eq!(
                    view.bytes,
                    view.pages.iter().map(|p| p.len()).sum::<usize>()
                );
                let before = (view.pages.len(), view.bytes);
                assert_eq!(view.engine_url_with(BLANK_URL, &prefs), uri);
                assert_eq!((view.pages.len(), view.bytes), before);
            }
            assert_eq!(
                view.model_url(&first),
                first,
                "evicted byte identity remains neutral data"
            );
            if large {
                assert!(
                    view.pages.len() < MAX_VIEW_HOME_ENTRIES,
                    "large documents exercise payload cap"
                );
            } else {
                assert_eq!(
                    view.pages.len(),
                    MAX_VIEW_HOME_ENTRIES,
                    "small documents exercise entry cap"
                );
            }
        }
    }
}
