//! Pure browser-process lifecycle tracker. CEF references/HWNDs remain in the
//! runtime, and user-facing tab metadata remains in Model. Every async event is
//! bound to both a stable tab generation and the CEF browser identifier.
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub tab_id: u64,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Tab,
    Unload,
    Shutdown,
    Stale,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// A CEF creation request is outstanding even after it has been canceled.
    Creating {
        close: Option<Reason>,
    },
    Live {
        browser_id: i32,
    },
    Closing {
        browser_id: i32,
        reason: Reason,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Created {
    /// The caller can attach and show this browser if its tab is active.
    Attach,
    /// Never show this browser; retain the CEF object until OnBeforeClose.
    Close,
    /// No new browser to attach or close (identifier was already registered).
    IgnoreDuplicate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// Creation has not completed; the future OnAfterCreated must close it.
    Pending,
    /// Request CEF close; do not remove refs until OnBeforeClose.
    Close(i32),
    AlreadyClosing,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closed {
    pub key: Key,
    pub browser_id: i32,
    pub reason: Reason,
    /// An unexpected/stale browser that never belonged to the current tab.
    pub orphan: bool,
}

#[derive(Debug, Default)]
pub struct Tracker {
    states: BTreeMap<Key, State>,
    /// CEF can report a late browser after a stale or unknown creation callback.
    /// Keep it separately so it cannot overwrite an existing live generation.
    orphans: BTreeMap<i32, Key>,
    shutdown: bool,
}

impl Tracker {
    /// Reserve before calling CefBrowserHost::CreateBrowser (async), so even a
    /// re-entrant or immediately scheduled OnAfterCreated is accounted for.
    pub fn begin_create(&mut self, key: Key) -> bool {
        if self.shutdown || self.states.contains_key(&key) {
            return false;
        }
        self.states.insert(key, State::Creating { close: None });
        true
    }

    /// Only call if CEF definitively did not accept the creation (e.g. returns
    /// false synchronously). Canceling a pending request is NOT failure.
    pub fn creation_failed(&mut self, key: Key) -> bool {
        if !matches!(self.state(key), Some(State::Creating { .. })) {
            return false;
        }
        self.states.remove(&key);
        true
    }

    pub fn state(&self, key: Key) -> Option<State> {
        self.states.get(&key).copied()
    }

    pub fn live_browser(&self, key: Key) -> Option<i32> {
        match self.state(key) {
            Some(State::Live { browser_id }) => Some(browser_id),
            _ => None,
        }
    }

    /// Apply this guard before using a browser for model/title/history updates.
    /// Pending creation and closing browsers may still emit callbacks; they are
    /// not accepted as live, and a mismatched identifier cannot mutate the tab.
    pub fn is_live(&self, key: Key, browser_id: i32) -> bool {
        self.live_browser(key) == Some(browser_id)
    }

    pub fn on_created(&mut self, key: Key, browser_id: i32, is_current: bool) -> Created {
        // Never close a known CEF object merely because a duplicate callback
        // carries an incorrect tab key. The identifier identifies the object.
        if self.orphans.contains_key(&browser_id)
            || self.states.values().any(|state| match state {
                State::Live { browser_id: id } | State::Closing { browser_id: id, .. } => {
                    *id == browser_id
                }
                State::Creating { .. } => false,
            })
        {
            return Created::IgnoreDuplicate;
        }

        let Some(State::Creating { close }) = self.state(key) else {
            self.orphans.insert(browser_id, key);
            return Created::Close;
        };
        let reason = if self.shutdown {
            Some(Reason::Shutdown)
        } else if close.is_some() {
            close
        } else if !is_current {
            Some(Reason::Stale)
        } else {
            None
        };
        if let Some(reason) = reason {
            self.states
                .insert(key, State::Closing { browser_id, reason });
            Created::Close
        } else {
            self.states.insert(key, State::Live { browser_id });
            Created::Attach
        }
    }

    pub fn request_close(&mut self, key: Key, reason: Reason) -> CloseAction {
        let Some(state) = self.states.get_mut(&key) else {
            return CloseAction::Missing;
        };
        match state {
            State::Creating { close } => {
                if close.is_none() || reason == Reason::Shutdown {
                    *close = Some(reason);
                }
                CloseAction::Pending
            }
            State::Live { browser_id } => {
                let browser_id = *browser_id;
                *state = State::Closing { browser_id, reason };
                CloseAction::Close(browser_id)
            }
            State::Closing { reason: old, .. } => {
                if reason == Reason::Shutdown {
                    *old = reason;
                }
                CloseAction::AlreadyClosing
            }
        }
    }

    /// Call only after a known beforeunload rejection/cancellation (not just
    /// TryCloseBrowser()==false, which can mean async close still pending).
    /// Shutdown and stale creation teardown are intentionally irrevocable here.
    pub fn cancel_close(&mut self, key: Key, browser_id: i32) -> bool {
        if self.shutdown {
            return false;
        }
        match self.state(key) {
            Some(State::Closing {
                browser_id: id,
                reason: Reason::Tab | Reason::Unload,
            }) if id == browser_id => {
                self.states.insert(key, State::Live { browser_id });
                true
            }
            _ => false,
        }
    }

    /// Only exact key and browser id can remove a registered state. The caller
    /// may release the CEF object after this event; model changes should also
    /// check the current tab generation and the returned reason.
    pub fn on_before_close(&mut self, key: Key, browser_id: i32) -> Option<Closed> {
        if self.orphans.get(&browser_id) == Some(&key) {
            self.orphans.remove(&browser_id);
            return Some(Closed {
                key,
                browser_id,
                reason: Reason::Stale,
                orphan: true,
            });
        }
        let reason = match self.state(key) {
            Some(State::Live { browser_id: id }) if id == browser_id => {
                if self.shutdown {
                    Reason::Shutdown
                } else {
                    Reason::External
                }
            }
            Some(State::Closing {
                browser_id: id,
                reason,
            }) if id == browser_id => reason,
            _ => return None,
        };
        self.states.remove(&key);
        Some(Closed {
            key,
            browser_id,
            reason,
            orphan: false,
        })
    }

    /// Begin browser process teardown after the user has committed to exit.
    /// Return all existing CEF objects, including earlier closing objects, so the
    /// runtime can complete close requests (force if the approved exit requires
    /// it). Pending creations stay registered and will close as soon as created.
    pub fn begin_shutdown(&mut self) -> Vec<(Key, i32)> {
        self.shutdown = true;
        let mut close = Vec::new();
        for (key, state) in &mut self.states {
            match state {
                State::Creating { close } => *close = Some(Reason::Shutdown),
                State::Live { browser_id } | State::Closing { browser_id, .. } => {
                    let browser_id = *browser_id;
                    *state = State::Closing {
                        browser_id,
                        reason: Reason::Shutdown,
                    };
                    close.push((*key, browser_id));
                }
            }
        }
        close.extend(self.orphans.iter().map(|(id, key)| (*key, *id)));
        close
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutdown
    }
    pub fn tracked_count(&self) -> usize {
        self.states.len() + self.orphans.len()
    }

    /// Do not exit the CEF message loop/execute CefShutdown earlier than this.
    /// Runtime references must additionally be released by the caller.
    pub fn ready_to_shutdown(&self) -> bool {
        self.shutdown && self.states.is_empty() && self.orphans.is_empty()
    }
}

#[cfg(test)]
mod tests;
