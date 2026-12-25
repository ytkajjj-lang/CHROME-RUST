//! Browser model and per-profile persistence. Does not depend on Win32 or WebView2.
use crate::navigation::{BLANK_URL, NEW_TAB_TITLE, START_URL, is_allowed_navigation_url};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use url::Url;

pub const SESSION_FILE: &str = "session.json";
pub const BACKUP_FILE: &str = "session.json.bak";
const VERSION: u32 = 1;
const MAX_TABS: usize = 256;
const MAX_CLOSED: usize = 32;
const MAX_BOOKMARKS: usize = 4096;
const MAX_EXCEPTIONS: usize = 1024;
const MAX_URL_BYTES: usize = 16_384;
const MAX_TITLE_CHARS: usize = 512;
const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub id: u64,
    pub generation: u64,
    pub url: String,
    pub title: String,
    /// Whether a WebView controller exists (not whether its document finished loading).
    pub loaded: bool,
    /// Set from WebView history events. Reset on controller disposal.
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

impl Tab {
    fn new(id: u64, url: String, title: String) -> Self {
        Self {
            id,
            generation: 1,
            url,
            title,
            loaded: false,
            can_go_back: false,
            can_go_forward: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub ad_block_enabled: bool,
    pub ad_block_exceptions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedTab {
    url: String,
    #[serde(default)]
    title: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Session {
    version: u32,
    tabs: Vec<SavedTab>,
    active: usize,
    #[serde(default)]
    bookmarks: Vec<Bookmark>,
    #[serde(default)]
    prefs: Preferences,
}

#[derive(Debug, Clone)]
pub struct Model {
    pub tabs: Vec<Tab>,
    pub bookmarks: Vec<Bookmark>,
    pub prefs: Preferences,
    active: u64,
    next_id: u64,
    closed: VecDeque<(usize, SavedTab)>,
}

impl Default for Model {
    fn default() -> Self {
        let mut model = Self::empty();
        model.new_tab(START_URL);
        model
    }
}

impl Model {
    fn empty() -> Self {
        Self {
            tabs: Vec::new(),
            bookmarks: Vec::new(),
            prefs: Preferences::default(),
            active: 0,
            next_id: 1,
            closed: VecDeque::new(),
        }
    }

    /// Reads only the app's session files. A corrupt/missing primary may fall back
    /// to the last known-good backup. Loading never writes or repairs the profile.
    pub fn load(profile: &Path) -> Self {
        read_session(&profile.join(SESSION_FILE))
            .or_else(|| read_session(&profile.join(BACKUP_FILE)))
            .map(Self::from_session)
            .unwrap_or_default()
    }

    fn from_session(session: Session) -> Self {
        let mut model = Self::empty();
        model.prefs = sanitized_preferences(&session.prefs);
        let mut selected = None;
        for (index, saved) in session.tabs.into_iter().enumerate() {
            if model.tabs.len() >= MAX_TABS {
                break;
            }
            let Some(url) = safe_persist_url(&saved.url) else {
                continue;
            };
            let title = safe_title(&saved.title, &saved.url, &url);
            let id = model.allocate_id();
            model.tabs.push(Tab::new(id, url, title));
            if index == session.active {
                selected = Some(id);
            }
        }
        if model.tabs.is_empty() {
            model.new_tab(START_URL);
        } else {
            model.active = selected.unwrap_or_else(|| model.tabs[0].id);
        }
        model.bookmarks = sanitized_bookmarks(&session.bookmarks);
        model
    }

    /// Snapshot one file with order, selection, bookmarks and preferences.
    /// Existing valid bytes become the backup before the new primary is committed;
    /// a corrupt primary never replaces a good backup.
    pub fn save(&self, profile: &Path) -> io::Result<()> {
        let mut active = 0;
        let mut tabs = Vec::new();
        for tab in self.tabs.iter().take(MAX_TABS) {
            let Some(url) = safe_persist_url(&tab.url) else {
                continue;
            };
            if tab.id == self.active {
                active = tabs.len();
            }
            tabs.push(SavedTab {
                title: safe_title(&tab.title, &tab.url, &url),
                url,
            });
        }
        if tabs.is_empty() {
            tabs.push(SavedTab {
                url: BLANK_URL.to_string(),
                title: NEW_TAB_TITLE.to_string(),
            });
        }
        let snapshot = Session {
            version: VERSION,
            tabs,
            active,
            bookmarks: sanitized_bookmarks(&self.bookmarks),
            prefs: sanitized_preferences(&self.prefs),
        };
        let bytes = serde_json::to_vec_pretty(&snapshot).map_err(io::Error::other)?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Session is too large",
            ));
        }
        fs::create_dir_all(profile)?;
        let primary = profile.join(SESSION_FILE);
        if let Some(previous) = read_session(&primary) {
            // Sanitize old contents too rather than perpetuating accidental credentials.
            let previous = Self::from_session(previous).snapshot_bytes()?;
            atomic_write(profile, BACKUP_FILE, &previous)?;
        }
        atomic_write(profile, SESSION_FILE, &bytes)
    }

    fn snapshot_bytes(&self) -> io::Result<Vec<u8>> {
        let active = self
            .tabs
            .iter()
            .position(|tab| tab.id == self.active)
            .unwrap_or(0);
        serde_json::to_vec_pretty(&Session {
            version: VERSION,
            tabs: self
                .tabs
                .iter()
                .map(|tab| SavedTab {
                    url: tab.url.clone(),
                    title: tab.title.clone(),
                })
                .collect(),
            active,
            bookmarks: self.bookmarks.clone(),
            prefs: sanitized_preferences(&self.prefs),
        })
        .map_err(io::Error::other)
    }

    fn allocate_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.checked_add(1).expect("tab id space exhausted");
        id
    }

    pub fn active_id(&self) -> u64 {
        self.active
    }
    pub fn active(&self) -> &Tab {
        self.tab(self.active).expect("active tab invariant")
    }
    pub fn active_mut(&mut self) -> &mut Tab {
        self.tab_mut(self.active).expect("active tab invariant")
    }
    pub fn tab(&self, id: u64) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }
    pub fn tab_mut(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    /// Add and activate a lazy tab. If at capacity, leave existing tabs intact.
    pub fn new_tab(&mut self, raw_url: impl AsRef<str>) -> u64 {
        if self.tabs.len() >= MAX_TABS {
            return self.active;
        }
        let raw_url = raw_url.as_ref();
        let url = if is_allowed_navigation_url(raw_url) {
            raw_url.to_string()
        } else {
            BLANK_URL.to_string()
        };
        let title = if url == BLANK_URL {
            NEW_TAB_TITLE.to_string()
        } else {
            String::new()
        };
        let id = self.allocate_id();
        self.tabs.push(Tab::new(id, url, title));
        self.active = id;
        id
    }

    pub fn select(&mut self, id: u64) -> bool {
        if self.tab(id).is_none() {
            return false;
        }
        self.active = id;
        true
    }

    /// Retire the stable ID. A reopened snapshot gets a fresh ID/controller.
    /// Closing last creates a blank fallback; the app may exit instead.
    pub fn close(&mut self, id: u64) -> bool {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        let tab = self.tabs.remove(index);
        if let Some(url) = safe_persist_url(&tab.url) {
            let title = safe_title(&tab.title, &tab.url, &url);
            self.closed.push_back((index, SavedTab { url, title }));
            if self.closed.len() > MAX_CLOSED {
                self.closed.pop_front();
            }
        }
        if self.tabs.is_empty() {
            self.new_tab(BLANK_URL);
        } else if self.active == id {
            self.active = self.tabs[index.min(self.tabs.len() - 1)].id;
        }
        true
    }

    pub fn reopen(&mut self) -> Option<u64> {
        if self.tabs.len() >= MAX_TABS {
            return None;
        }
        let (index, saved) = self.closed.pop_back()?;
        let id = self.allocate_id();
        self.tabs.insert(
            index.min(self.tabs.len()),
            Tab::new(id, saved.url, saved.title),
        );
        self.active = id;
        Some(id)
    }

    pub fn cycle(&mut self, forward: bool) -> Option<u64> {
        let count = self.tabs.len();
        let index = self.tabs.iter().position(|tab| tab.id == self.active)?;
        self.active = self.tabs[if forward {
            (index + 1) % count
        } else {
            (index + count - 1) % count
        }]
        .id;
        Some(self.active)
    }

    /// Change controller lifecycle; callbacks carrying an earlier generation must be discarded.
    pub fn set_loaded(&mut self, id: u64, loaded: bool) -> bool {
        let Some(tab) = self.tab_mut(id) else {
            return false;
        };
        if tab.loaded && !loaded {
            tab.generation = tab
                .generation
                .checked_add(1)
                .expect("tab generation exhausted");
            tab.can_go_back = false;
            tab.can_go_forward = false;
        }
        tab.loaded = loaded;
        true
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        safe_persist_url(url).is_some_and(|url| self.bookmarks.iter().any(|b| b.url == url))
    }

    /// Returns true when added; false when removed, invalid or at capacity.
    pub fn bookmark_toggle(&mut self, raw_url: &str, title: &str) -> bool {
        let Some(url) = safe_persist_url(raw_url) else {
            return false;
        };
        if url == BLANK_URL {
            return false;
        }
        if let Some(index) = self.bookmarks.iter().position(|b| b.url == url) {
            self.bookmarks.remove(index);
            return false;
        }
        if self.bookmarks.len() >= MAX_BOOKMARKS {
            return false;
        }
        self.bookmarks.push(Bookmark {
            title: safe_title(title, raw_url, &url),
            url,
        });
        true
    }
}

/// Canonical allowed URL, with username/password removed. Do not scrape passwords,
/// form values or other page state. Preserve ordinary query/fragment parameters,
/// but omit parameters explicitly named as passwords/authentication credentials.
fn safe_persist_url(raw: &str) -> Option<String> {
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

fn safe_title(title: &str, raw_url: &str, url: &str) -> String {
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

fn sanitized_bookmarks(bookmarks: &[Bookmark]) -> Vec<Bookmark> {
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

fn sanitized_preferences(prefs: &Preferences) -> Preferences {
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
        ad_block_exceptions,
    }
}

fn read_session(path: &Path) -> Option<Session> {
    let file = File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return None;
    }
    let session: Session = serde_json::from_slice(&bytes).ok()?;
    if session.version != VERSION
        || session.tabs.is_empty()
        || session.tabs.len() > MAX_TABS
        || session.active >= session.tabs.len()
        || session.bookmarks.len() > MAX_BOOKMARKS
    {
        return None;
    }
    if !session
        .tabs
        .iter()
        .any(|tab| safe_persist_url(&tab.url).is_some())
    {
        return None;
    }
    Some(session)
}

/// Temp file lives alongside destination to keep rename on the same filesystem.
/// If any step fails the old destination is not deliberately removed first.
fn atomic_write(profile: &Path, name: &str, contents: &[u8]) -> io::Result<()> {
    let mut opened = None;
    for _ in 0..128 {
        let serial = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temp = profile.join(format!(".{name}.{}.{}.tmp", std::process::id(), serial));
        match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => {
                opened = Some((temp, file));
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    let (temp, mut file) = opened.ok_or_else(|| {
        io::Error::new(io::ErrorKind::AlreadyExists, "No unique session temp file")
    })?;
    let result = (|| {
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, profile.join(name))?;
        #[cfg(unix)]
        File::open(profile)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct TempProfile(PathBuf);
    impl TempProfile {
        fn new() -> Self {
            loop {
                let serial = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir()
                    .join(format!("chrome-rust-model-{}-{serial}", std::process::id()));
                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => panic!("{e}"),
                }
            }
        }
    }
    impl Drop for TempProfile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn selection_and_closed_tab_order_and_unique_ids() {
        let mut model = Model::default();
        let first = model.active_id();
        let second = model.new_tab("https://example.com/");
        let third = model.new_tab("https://example.org/");
        assert_eq!(model.cycle(true), Some(first));
        assert_eq!(model.cycle(false), Some(third));
        assert!(model.select(second));
        assert!(!model.select(900));
        assert!(model.close(second));
        assert_eq!(model.active_id(), third);
        assert!(!model.close(second));
        let reopened = model.reopen().unwrap();
        assert_ne!(reopened, second);
        assert_eq!(
            model.tabs.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![first, reopened, third]
        );
        assert_eq!(model.active_id(), reopened);
        assert_eq!(model.reopen(), None);
    }

    #[test]
    fn generation_and_real_history_state() {
        let mut model = Model::default();
        let id = model.active_id();
        assert!(model.set_loaded(id, true));
        let generation = model.active().generation;
        model.active_mut().can_go_back = true;
        model.active_mut().can_go_forward = true;
        assert!(model.set_loaded(id, false));
        assert_eq!(model.active().generation, generation + 1);
        assert!(!model.active().can_go_back && !model.active().can_go_forward);
        assert!(model.set_loaded(id, false));
        assert_eq!(model.active().generation, generation + 1);
        assert!(model.set_loaded(id, true));
        assert_eq!(model.active().generation, generation + 1);
    }

    #[test]
    fn roundtrip_lazy_order_active_preferences_bookmarks_no_userinfo() {
        let profile = TempProfile::new();
        let mut model = Model::default();
        let first = model.active_id();
        let private = "https://username:secret@example.org/path?q=rust#section";
        let canonical = "https://example.org/path?q=rust#section";
        let second = model.new_tab(private);
        model.active_mut().title = private.to_string();
        model.active_mut().can_go_back = true;
        model.set_loaded(second, true);
        assert!(model.bookmark_toggle(private, private));
        assert!(model.is_bookmarked(canonical));
        model.prefs.ad_block_enabled = true;
        model.prefs.ad_block_exceptions = vec![
            "EXAMPLE.Org.".into(),
            "example.org".into(),
            "user:pass@example.com".into(),
            "пример.рф".into(),
        ];
        model.select(first);
        model.save(&profile.0).unwrap();
        let bytes = fs::read_to_string(profile.0.join(SESSION_FILE)).unwrap();
        for secret in ["username", "secret", "generation", "can_go_back", "loaded"] {
            assert!(!bytes.contains(secret));
        }
        let mut restored = Model::load(&profile.0);
        assert_eq!(restored.tabs.len(), 2);
        assert_eq!(restored.tabs[0].url, START_URL);
        assert_eq!(restored.tabs[1].url, canonical);
        assert_eq!(restored.tabs[1].title, canonical);
        assert_eq!(restored.active().url, START_URL);
        assert!(
            restored
                .tabs
                .iter()
                .all(|t| !t.loaded && !t.can_go_back && !t.can_go_forward)
        );
        assert!(restored.prefs.ad_block_enabled);
        assert_eq!(
            restored.prefs.ad_block_exceptions,
            ["example.org", "xn--e1afmkfd.xn--p1ai"]
        );
        assert!(!restored.bookmark_toggle(canonical, "Some title"));
        assert!(restored.bookmarks.is_empty());
    }

    #[test]
    fn strips_named_credentials_without_reencoding_normal_url_components() {
        let profile = TempProfile::new();
        let mut model = Model::default();
        let private = "https://person:pass@example.org/a?q=hello%20world&%61ccess_token=private&n=1#id_token=private&section=3";
        let public = "https://example.org/a?q=hello%20world&n=1#section=3";
        model.new_tab(private);
        model.active_mut().title = format!("Page: {private}");
        assert!(model.bookmark_toggle(private, private));
        model.save(&profile.0).unwrap();
        let restored = Model::load(&profile.0);
        assert_eq!(restored.active().url, public);
        assert_eq!(restored.active().title, format!("Page: {public}"));
        assert_eq!(restored.bookmarks[0].url, public);
        let bytes = fs::read_to_string(profile.0.join(SESSION_FILE)).unwrap();
        assert!(!bytes.contains("private"));
        assert!(!bytes.contains("person:pass"));
        assert!(!bytes.contains("access_token"));
    }

    #[test]
    fn valid_backup_survives_corrupt_primary_and_load_is_read_only() {
        let profile = TempProfile::new();
        let mut model = Model::default();
        model.new_tab("https://example.org/");
        model.save(&profile.0).unwrap();
        model.new_tab("https://example.com/");
        model.save(&profile.0).unwrap();
        let backup = fs::read(profile.0.join(BACKUP_FILE)).unwrap();
        fs::write(profile.0.join(SESSION_FILE), b"corrupt").unwrap();
        let restored = Model::load(&profile.0);
        assert_eq!(restored.tabs.len(), 2);
        assert_eq!(restored.active().url, "https://example.org/");
        assert_eq!(fs::read(profile.0.join(SESSION_FILE)).unwrap(), b"corrupt");
        restored.save(&profile.0).unwrap();
        assert_eq!(fs::read(profile.0.join(BACKUP_FILE)).unwrap(), backup);
        assert_eq!(Model::load(&profile.0).tabs.len(), 2);
    }

    #[test]
    fn corrupt_or_unknown_session_defaults_without_rewrite() {
        let profile = TempProfile::new();
        let raw = br#"{"version":99,"tabs":[{"url":"https://example.org/"}],"active":0}"#;
        fs::write(profile.0.join(SESSION_FILE), raw).unwrap();
        let model = Model::load(&profile.0);
        assert_eq!(model.active().url, START_URL);
        assert_eq!(fs::read(profile.0.join(SESSION_FILE)).unwrap(), raw);
    }

    #[test]
    fn rejects_invalid_urls_and_restricts_bounds() {
        let profile = TempProfile::new();
        let mut model = Model::default();
        assert!(!model.bookmark_toggle("javascript:alert(1)", "bad"));
        assert!(!model.bookmark_toggle(BLANK_URL, "blank"));
        for _ in 0..MAX_TABS + 10 {
            model.new_tab(BLANK_URL);
        }
        assert_eq!(model.tabs.len(), MAX_TABS);
        let id = model.active_id();
        for _ in 0..MAX_CLOSED + 2 {
            model.close(model.active_id());
        }
        assert!(model.tab(id).is_none());
        for _ in 0..MAX_CLOSED {
            assert!(model.reopen().is_some());
        }
        assert_eq!(model.reopen(), None);
        model.active_mut().url = "javascript:alert(1)".to_string();
        model.save(&profile.0).unwrap();
        assert!(
            Model::load(&profile.0)
                .tabs
                .iter()
                .all(|t| t.url != "javascript:alert(1)")
        );
    }

    #[test]
    fn preferences_are_bounded_and_invalid_schema_recovers() {
        let profile = TempProfile::new();
        let mut model = Model::default();
        model.prefs.ad_block_exceptions = (0..MAX_EXCEPTIONS + 50)
            .map(|i| format!("site{i}.example"))
            .collect();
        model.save(&profile.0).unwrap();
        assert_eq!(
            Model::load(&profile.0).prefs.ad_block_exceptions.len(),
            MAX_EXCEPTIONS
        );
        fs::write(profile.0.join(SESSION_FILE), br#"{"version":1,"tabs":[{"url":"https://example.org/"}],"active":0,"prefs":{"ad_block_exceptions":123}}"#).unwrap();
        let recovered = Model::load(&profile.0);
        assert_eq!(recovered.active().url, START_URL);
        assert_eq!(recovered.prefs, Preferences::default());
    }

    #[test]
    fn last_tab_keeps_invariant_and_next_id() {
        let mut model = Model::default();
        let previous = model.active_id();
        assert!(model.close(previous));
        assert_eq!(model.active().url, BLANK_URL);
        assert_ne!(model.active_id(), previous);
        assert_eq!(model.tabs.len(), 1);
    }
}
