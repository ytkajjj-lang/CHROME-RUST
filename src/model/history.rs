//! Opt-in local history. This is intentionally separate from session/backup data:
//! clearing history cannot leave older URL entries in session.json.bak.
use super::Model;
use super::sanitize::safe_title;
use super::storage::atomic_write;
use crate::navigation::is_allowed_navigation_url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

pub const HISTORY_FILE: &str = "history.json";
pub(super) const MAX_HISTORY: usize = 500;
const MAX_HISTORY_URL_BYTES: usize = 16_384;
const MAX_HISTORY_FILE_BYTES: u64 = 16 * 1024 * 1024;
const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    /// Seconds since the Unix epoch, local profile only; newest item first.
    pub visited_unix: u64,
}

#[derive(Debug, Serialize)]
struct HistoryFile<'a> {
    version: u32,
    enabled: bool,
    entries: &'a [HistoryEntry],
}

impl Model {
    /// Newest distinct canonical address first. Never includes query/fragment.
    pub fn history(&self) -> &[HistoryEntry] {
        if self.prefs.history_enabled {
            self.history.as_slice()
        } else {
            &[]
        }
    }

    /// Explicit local opt-in. Disabling also clears stored entries at next successful
    /// save. The host must persist privacy actions in order before announcing success.
    pub fn set_history_enabled(&mut self, enabled: bool) -> bool {
        let changed = self.prefs.history_enabled != enabled;
        if changed || !enabled {
            self.history = Arc::new(Vec::new());
        }
        self.prefs.history_enabled = enabled;
        changed
    }

    /// Clear entries without altering opt-in. Does not clear browser cache, open tabs,
    /// bookmarks, or downloads. Caller must save, even if this returns false, to
    /// remove any prior on-disk history after a failed earlier save.
    pub fn clear_history(&mut self) -> bool {
        let changed = !self.history.is_empty();
        if changed {
            self.history = Arc::new(Vec::new());
        }
        changed
    }

    /// Host must invoke **only** for successful committed top-level HTTP(S)
    /// navigation. Never call for address edits, subframes, failed navigation,
    /// downloads, or uncommitted URLs. No query or fragment is kept.
    pub fn record_history(&mut self, raw_url: &str, title: &str) -> bool {
        let visited_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or_default();
        self.record_history_at(raw_url, title, visited_unix)
    }

    pub(super) fn record_history_at(
        &mut self,
        raw_url: &str,
        title: &str,
        visited_unix: u64,
    ) -> bool {
        if !self.prefs.history_enabled {
            return false;
        }
        let Some(entry) = history_entry(raw_url, title, visited_unix) else {
            return false;
        };
        if self.history.first() == Some(&entry) {
            return false;
        }
        // Cheap cloned snapshots share immutable history until a real mutation.
        // A pending writer keeps its original snapshot, in FIFO order.
        let history = Arc::make_mut(&mut self.history);
        history.retain(|old| old.url != entry.url);
        history.insert(0, entry);
        history.truncate(MAX_HISTORY);
        true
    }

    /// Update a title after the successful navigation is already recorded; never
    /// creates a history row or changes visit order/time. Host must validate the
    /// title belongs to a successfully committed, still-current main document.
    pub fn update_history_title(&mut self, raw_url: &str, title: &str) -> bool {
        if !self.prefs.history_enabled {
            return false;
        }
        let Some(entry) = history_entry(raw_url, title, 0) else {
            return false;
        };
        let Some(index) = self.history.iter().position(|row| row.url == entry.url) else {
            return false;
        };
        if self.history[index].title == entry.title {
            return false;
        }
        Arc::make_mut(&mut self.history)[index].title = entry.title;
        true
    }
}

fn history_entry(raw: &str, title: &str, visited_unix: u64) -> Option<HistoryEntry> {
    if raw.len() > MAX_HISTORY_URL_BYTES
        || raw.chars().any(char::is_control)
        || !is_allowed_navigation_url(raw)
    {
        return None;
    }
    let mut url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let omit_title = url.query().is_some() || url.fragment().is_some();
    url.set_query(None);
    url.set_fragment(None);
    let url = url.to_string();
    if url.len() > MAX_HISTORY_URL_BYTES {
        return None;
    }
    // Search result titles often echo the query. If the original address had
    // any parameter/fragment, avoid persisting that potentially sensitive title.
    let title = if omit_title {
        String::new()
    } else {
        safe_title(title, raw, &url)
    };
    Some(HistoryEntry {
        url,
        title,
        visited_unix,
    })
}

fn sanitize_entries(entries: impl IntoIterator<Item = HistoryEntry>) -> Vec<HistoryEntry> {
    let mut seen = HashSet::new();
    entries
        .into_iter()
        .filter_map(|row| {
            let row = history_entry(&row.url, &row.title, row.visited_unix)?;
            seen.insert(row.url.clone()).then_some(row)
        })
        .take(MAX_HISTORY)
        .collect()
}

fn read_bytes(path: &Path, max: u64) -> Option<Vec<u8>> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() || metadata.file_type().is_symlink() || metadata.len() > max
    {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

/// Valid enabled file is the second half of persisted opt-in. A session backup,
/// corrupt/missing file, or durable disabled tombstone cannot reactivate it.
pub(super) fn load_history(profile: &Path) -> Option<Vec<HistoryEntry>> {
    let bytes = read_bytes(&profile.join(HISTORY_FILE), MAX_HISTORY_FILE_BYTES)?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    if value.get("version")?.as_u64() != Some(u64::from(VERSION))
        || value.get("enabled")?.as_bool() != Some(true)
    {
        return None;
    }
    let rows = value.get("entries")?.as_array()?;
    let entries = rows.iter().filter_map(|row| {
        Some(HistoryEntry {
            url: row.get("url")?.as_str()?.to_owned(),
            title: row
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            visited_unix: row.get("visited_unix")?.as_u64()?,
        })
    });
    Some(sanitize_entries(entries))
}

/// Persist history before session. Disabled clean profiles create no history file.
/// Disabling an existing profile writes an empty tombstone; a crash before session
/// checkbox commit therefore still prevents the previous opt-in from reappearing.
pub(super) fn save_history(
    profile: &Path,
    enabled: bool,
    entries: &[HistoryEntry],
) -> io::Result<()> {
    let path = profile.join(HISTORY_FILE);
    let entries = if enabled {
        sanitize_entries(entries.iter().cloned())
    } else {
        Vec::new()
    };
    let exists = match fs::symlink_metadata(&path) {
        Ok(meta) => {
            if !meta.file_type().is_file() || meta.file_type().is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "History path is not a regular file",
                ));
            }
            true
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    if enabled || exists {
        let bytes = serde_json::to_vec_pretty(&HistoryFile {
            version: VERSION,
            enabled,
            entries: &entries,
        })
        .map_err(io::Error::other)?;
        if bytes.len() as u64 > MAX_HISTORY_FILE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "History exceeds file bound",
            ));
        }
        if read_bytes(&path, bytes.len() as u64).as_deref() != Some(bytes.as_slice()) {
            atomic_write(profile, HISTORY_FILE, &bytes)?;
        }
    }
    if entries.is_empty() {
        // Remove only exact persistent writer temp names (regular files), e.g.
        // from a crash during an earlier write. No browser cache or other files.
        clear_stale_history_temps(profile)?;
    }
    Ok(())
}

fn clear_stale_history_temps(profile: &Path) -> io::Result<()> {
    for entry in fs::read_dir(profile)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(number) = name
            .strip_prefix(".history.json.")
            .and_then(|tail| tail.strip_suffix(".tmp"))
        else {
            continue;
        };
        let Some((pid, serial)) = number.split_once('.') else {
            continue;
        };
        if pid.is_empty()
            || serial.is_empty()
            || !pid.bytes().all(|b| b.is_ascii_digit())
            || !serial.bytes().all(|b| b.is_ascii_digit())
        {
            continue;
        }
        if entry.file_type()?.is_file() {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}
