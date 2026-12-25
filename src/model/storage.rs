//! Versioned profile snapshots, record-level recovery and atomic file replacement.
use super::history::{load_history, save_history};
use super::sanitize::{safe_persist_url, safe_title, sanitized_bookmarks, sanitized_preferences};
use super::{Bookmark, MAX_BOOKMARKS, MAX_TABS, Model, Preferences, SavedTab, Tab};
use crate::navigation::{BLANK_URL, NEW_TAB_TITLE, START_URL};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

pub const SESSION_FILE: &str = "session.json";
pub const BACKUP_FILE: &str = "session.json.bak";
const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;
pub(super) static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Serialize, Deserialize)]
struct Session {
    version: u32,
    #[serde(deserialize_with = "decode_tabs")]
    tabs: Vec<SavedTab>,
    #[serde(default, deserialize_with = "decode_active")]
    active: usize,
    #[serde(default, deserialize_with = "decode_bookmarks")]
    bookmarks: Vec<Bookmark>,
    #[serde(default, deserialize_with = "decode_preferences")]
    prefs: Preferences,
}

// Optional records may be independently damaged. Preserve valid open tabs and
// their original indices while sanitizing each record, rather than losing all
// tabs because one preference/bookmark/title is malformed. Unknown versions,
// arrays over the tab cap and a session with no valid URL still fail recovery.
fn string_field(record: &Value, key: &str) -> String {
    record
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn decode_tabs<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<SavedTab>, D::Error> {
    let rows = Vec::<Value>::deserialize(d)?;
    if rows.len() > MAX_TABS {
        return Err(serde::de::Error::custom("too many session tabs"));
    }
    Ok(rows
        .iter()
        .map(|row| SavedTab {
            url: string_field(row, "url"),
            title: string_field(row, "title"),
        })
        .collect())
}

fn decode_active<'de, D: Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    let value = Value::deserialize(d)?;
    Ok(value
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or_default())
}

fn decode_bookmarks<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Bookmark>, D::Error> {
    let value = Value::deserialize(d)?;
    let rows = value.as_array().map(Vec::as_slice).unwrap_or_default();
    // Sanitize and bound as we decode; no one bad row invalidates the tabs.
    let mut seen = HashSet::new();
    Ok(rows
        .iter()
        .filter_map(|row| {
            let raw = string_field(row, "url");
            let url = safe_persist_url(&raw)?;
            if url == BLANK_URL || !seen.insert(url.clone()) {
                return None;
            }
            let title = safe_title(&string_field(row, "title"), &raw, &url);
            Some(Bookmark { url, title })
        })
        .take(MAX_BOOKMARKS)
        .collect())
}

fn decode_preferences<'de, D: Deserializer<'de>>(d: D) -> Result<Preferences, D::Error> {
    let value = Value::deserialize(d)?;
    let rows = value
        .get("ad_block_exceptions")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let raw = Preferences {
        check_updates_on_start: value
            .get("check_updates_on_start")
            .and_then(Value::as_bool)
            .unwrap_or_default(),
        history_enabled: value
            .get("history_enabled")
            .and_then(Value::as_bool)
            .unwrap_or_default(),
        ad_block_enabled: value
            .get("ad_block_enabled")
            .and_then(Value::as_bool)
            .unwrap_or_default(),
        search_provider: value
            .get("search_provider")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default(),
        theme: value
            .get("theme")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default(),
        ad_block_exceptions: rows
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
    };
    Ok(sanitized_preferences(&raw))
}

impl Model {
    /// Reads the app's session files and, only with confirmed opt-in, history.
    /// A corrupt/missing primary may recover tabs/preferences from backup, but
    /// cannot revive a previous history opt-in. Loading never writes the profile.
    pub fn load(profile: &Path) -> Self {
        if let Some(session) = read_session(&profile.join(SESSION_FILE)) {
            let mut model = Self::from_session(session);
            if model.prefs.history_enabled {
                // The separate history file confirms current consent. This also
                // prevents crashes mid-disable from reviving an old setting.
                if let Some(entries) = load_history(profile) {
                    model.history = entries.into();
                } else {
                    model.prefs.history_enabled = false;
                }
            }
            model
        } else {
            let mut model = read_session(&profile.join(BACKUP_FILE))
                .map(Self::from_session)
                .unwrap_or_default();
            model.prefs.history_enabled = false;
            // Never reactivate an old network opt-in recovered from backup.
            model.prefs.check_updates_on_start = false;
            model
        }
    }

    fn from_session(session: Session) -> Self {
        let mut model = Self::empty();
        model.prefs = sanitized_preferences(&session.prefs);
        let wanted = session.active.min(session.tabs.len().saturating_sub(1));
        let mut selected: Option<(usize, u64)> = None;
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
            let distance = index.abs_diff(wanted);
            if selected.is_none_or(|(best, _)| distance < best) {
                selected = Some((distance, id));
            }
        }
        if model.tabs.is_empty() {
            model.new_tab(START_URL);
        } else {
            model.active = selected
                .map(|(_, id)| id)
                .unwrap_or_else(|| model.tabs[0].id);
        }
        model.bookmarks = sanitized_bookmarks(&session.bookmarks);
        model
    }

    /// Snapshot one file with order, selection, bookmarks and preferences.
    /// Existing valid bytes become the backup before the new primary is committed;
    /// a corrupt primary never replaces a good backup.
    pub fn save(&self, profile: &Path) -> io::Result<()> {
        let wanted = self
            .tabs
            .iter()
            .position(|tab| tab.id == self.active)
            .unwrap_or(0);
        let mut selected: Option<(usize, usize)> = None;
        let mut tabs = Vec::new();
        for (index, tab) in self.tabs.iter().take(MAX_TABS).enumerate() {
            let Some(url) = safe_persist_url(&tab.url) else {
                continue;
            };
            let distance = index.abs_diff(wanted);
            if selected.is_none_or(|(best, _)| distance < best) {
                selected = Some((distance, tabs.len()));
            }
            tabs.push(SavedTab {
                title: tab.persistent_title(&url),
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
            active: selected.map(|(_, index)| index).unwrap_or_default(),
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
        // Clear/disable must reach disk before the session checkbox is written.
        // A failure is propagated; the UI cannot claim that privacy action saved.
        save_history(profile, self.prefs.history_enabled, &self.history)?;
        let primary = profile.join(SESSION_FILE);
        if let Some((previous, raw)) = read_session_with_bytes(&primary) {
            // Sanitize old contents too rather than perpetuating accidental credentials.
            let previous = Self::from_session(previous).snapshot_bytes()?;
            // Consecutive autosave/normal-exit saves often have identical content.
            // Keep the previous *distinct* valid checkpoint rather than overwriting
            // it with a duplicate; create redundancy if no good backup exists yet.
            if previous != bytes || read_session(&profile.join(BACKUP_FILE)).is_none() {
                atomic_write(profile, BACKUP_FILE, &previous)?;
            }
            // Only skip when raw bytes already match. Semantically equal but
            // malformed/credential-bearing old content still gets rewritten cleanly.
            if raw == bytes {
                return Ok(());
            }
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
}

fn read_session(path: &Path) -> Option<Session> {
    read_session_with_bytes(path).map(|(session, _)| session)
}

fn read_session_with_bytes(path: &Path) -> Option<(Session, Vec<u8>)> {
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
    if session.version != VERSION || session.tabs.is_empty() || session.tabs.len() > MAX_TABS {
        return None;
    }
    if !session
        .tabs
        .iter()
        .any(|tab| safe_persist_url(&tab.url).is_some())
    {
        return None;
    }
    Some((session, bytes))
}

/// Temp file lives alongside destination to keep rename on the same filesystem.
/// If any step fails the old destination is not deliberately removed first.
pub(super) fn atomic_write(profile: &Path, name: &str, contents: &[u8]) -> io::Result<()> {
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
