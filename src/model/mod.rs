//! Portable browser state. Disk I/O and sanitization are separate modules.
use crate::navigation::{BLANK_URL, NEW_TAB_TITLE, START_URL, is_allowed_navigation_url};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;

mod history;
mod sanitize;
mod storage;
#[cfg(test)]
mod tests;

pub use history::{HISTORY_FILE, HistoryEntry};
use sanitize::{safe_persist_url, safe_title};
pub use storage::{BACKUP_FILE, SESSION_FILE};

const MAX_TABS: usize = 256;
const MAX_CLOSED: usize = 32;
const MAX_BOOKMARKS: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub id: u64,
    pub generation: u64,
    pub url: String,
    pub title: String,
    /// Whether an engine browser exists or creation is reserved (not document load).
    pub loaded: bool,
    /// Set from engine history events. Reset on browser disposal.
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
    pub history_enabled: bool,
    pub check_updates_on_start: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedTab {
    url: String,
    #[serde(default)]
    title: String,
}

#[derive(Debug, Clone)]
pub struct Model {
    pub tabs: Vec<Tab>,
    pub bookmarks: Vec<Bookmark>,
    pub prefs: Preferences,
    active: u64,
    next_id: u64,
    closed: VecDeque<(usize, SavedTab)>,
    history: Arc<Vec<HistoryEntry>>,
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
            history: Arc::new(Vec::new()),
        }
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
