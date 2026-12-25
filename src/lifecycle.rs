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
mod tests {
    use super::*;

    fn key(tab_id: u64, generation: u64) -> Key {
        Key { tab_id, generation }
    }

    #[test]
    fn creates_once_and_only_exact_live_identifier_can_update() {
        let mut t = Tracker::default();
        let a = key(1, 1);
        assert!(t.begin_create(a));
        assert!(!t.begin_create(a));
        assert!(!t.is_live(a, 100));
        assert_eq!(t.on_created(a, 100, true), Created::Attach);
        assert!(t.is_live(a, 100));
        assert!(!t.is_live(a, 101));
        assert!(!t.is_live(key(1, 2), 100));
        assert_eq!(t.on_created(a, 100, true), Created::IgnoreDuplicate);
        assert_eq!(t.on_created(key(2, 1), 100, true), Created::IgnoreDuplicate);
        assert_eq!(t.tracked_count(), 1);
    }

    #[test]
    fn canceled_creation_remains_tracked_until_created_and_closed() {
        let mut t = Tracker::default();
        let a = key(1, 1);
        assert!(t.begin_create(a));
        assert_eq!(t.request_close(a, Reason::Tab), CloseAction::Pending);
        assert_eq!(t.tracked_count(), 1);
        assert_eq!(t.on_before_close(a, 100), None);
        assert_eq!(t.on_created(a, 100, false), Created::Close);
        assert_eq!(
            t.state(a),
            Some(State::Closing {
                browser_id: 100,
                reason: Reason::Tab
            })
        );
        assert_eq!(t.on_before_close(a, 101), None);
        assert_eq!(
            t.on_before_close(a, 100),
            Some(Closed {
                key: a,
                browser_id: 100,
                reason: Reason::Tab,
                orphan: false
            })
        );
        assert_eq!(t.tracked_count(), 0);
    }

    #[test]
    fn late_previous_generation_does_not_remove_current_generation() {
        let mut t = Tracker::default();
        let old = key(1, 1);
        let current = key(1, 2);
        assert!(t.begin_create(old));
        assert_eq!(t.on_created(old, 100, true), Created::Attach);
        assert_eq!(
            t.request_close(old, Reason::Unload),
            CloseAction::Close(100)
        );
        assert!(t.begin_create(current));
        assert_eq!(t.on_created(current, 200, true), Created::Attach);
        assert_eq!(t.on_before_close(current, 100), None);
        assert_eq!(t.on_before_close(old, 100).unwrap().reason, Reason::Unload);
        assert!(t.is_live(current, 200));
        assert_eq!(t.on_before_close(old, 100), None);
    }

    #[test]
    fn unknown_and_duplicate_stale_creations_are_tracked_independently() {
        let mut t = Tracker::default();
        let a = key(1, 1);
        let unknown = key(2, 3);
        assert!(t.begin_create(a));
        assert_eq!(t.on_created(a, 100, true), Created::Attach);
        assert_eq!(t.on_created(a, 200, false), Created::Close);
        assert_eq!(t.on_created(unknown, 300, false), Created::Close);
        assert_eq!(t.on_created(unknown, 300, false), Created::IgnoreDuplicate);
        assert_eq!(t.tracked_count(), 3);
        assert_eq!(t.on_before_close(unknown, 200), None);
        assert!(t.on_before_close(a, 200).unwrap().orphan);
        assert!(t.is_live(a, 100));
        assert!(t.on_before_close(unknown, 300).unwrap().orphan);
        assert_eq!(t.tracked_count(), 1);
    }

    #[test]
    fn close_cancellation_restores_live_only_for_matching_user_request() {
        let mut t = Tracker::default();
        let a = key(1, 1);
        t.begin_create(a);
        t.on_created(a, 100, true);
        assert_eq!(t.request_close(a, Reason::Tab), CloseAction::Close(100));
        assert_eq!(t.request_close(a, Reason::Tab), CloseAction::AlreadyClosing);
        assert!(!t.cancel_close(a, 101));
        assert!(t.cancel_close(a, 100));
        assert!(t.is_live(a, 100));
        assert_eq!(t.on_before_close(a, 100).unwrap().reason, Reason::External);
    }

    #[test]
    fn shutdown_waits_for_pending_creation_live_closing_and_orphans() {
        let mut t = Tracker::default();
        let pending = key(1, 1);
        let live = key(2, 1);
        let closing = key(3, 1);
        let orphan = key(4, 1);
        for k in [pending, live, closing] {
            assert!(t.begin_create(k));
        }
        t.on_created(live, 200, true);
        t.on_created(closing, 300, true);
        t.request_close(closing, Reason::Tab);
        t.on_created(orphan, 400, false);
        assert!(!t.ready_to_shutdown());
        assert_eq!(
            t.begin_shutdown(),
            vec![(live, 200), (closing, 300), (orphan, 400)]
        );
        assert!(!t.begin_create(key(5, 1)));
        assert!(!t.cancel_close(closing, 300));
        for (key, id) in [(live, 200), (closing, 300), (orphan, 400)] {
            assert!(t.on_before_close(key, id).is_some());
        }
        assert!(!t.ready_to_shutdown());
        assert_eq!(t.on_created(pending, 100, true), Created::Close);
        assert_eq!(
            t.on_before_close(pending, 100).unwrap().reason,
            Reason::Shutdown
        );
        assert!(t.ready_to_shutdown());
    }

    #[test]
    fn definitive_create_failure_releases_reservation_during_shutdown() {
        let mut t = Tracker::default();
        let a = key(1, 1);
        assert!(t.begin_create(a));
        assert!(t.begin_shutdown().is_empty());
        assert!(!t.ready_to_shutdown());
        assert!(t.creation_failed(a));
        assert!(!t.creation_failed(a));
        assert!(t.ready_to_shutdown());
    }

    #[test]
    fn stale_pending_callback_after_reselection_is_closed() {
        let mut t = Tracker::default();
        let a = key(1, 1);
        assert!(t.begin_create(a));
        assert_eq!(t.on_created(a, 1, false), Created::Close);
        assert!(!t.cancel_close(a, 1));
        assert_eq!(t.on_before_close(a, 1).unwrap().reason, Reason::Stale);
        assert_eq!(t.tracked_count(), 0);
    }
}
