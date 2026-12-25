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

#[cfg(any(windows, test, feature = "linux-desktop"))]
mod navigation_commit {
    //! Conservative successful navigation proof. This is intentionally not an
    //! address-bar or title heuristic: failed, aborted, download-only and
    //! same-document events without a successful main-frame load are omitted.

    use std::time::{Duration, Instant};

    /// Observed browser load interval, not DNS, TLS handshake, RTT or throughput.
    /// A redirect can start a new main-frame observation; the interval begins
    /// at the last accepted main-frame browse callback.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct NavigationObservation {
        pub document_token: u64,
        pub elapsed: Duration,
    }

    #[derive(Default)]
    pub struct CommitProof {
        armed: bool,
        failed: bool,
        candidate: Option<String>,
        confirmed_page: Option<String>,
        serial: u64,
        started: Option<Instant>,
        observation: Option<NavigationObservation>,
        // Independent, conservative current-tab Media identity. This is not
        // transport proof: a same-document address event can establish it.
        media_revision: u64,
        media_address_seen: bool,
    }

    impl CommitProof {
        pub fn begin(&mut self, allowed: bool) {
            self.begin_at(allowed, Instant::now());
        }
        fn begin_at(&mut self, allowed: bool, now: Instant) {
            self.serial = self.serial.saturating_add(1);
            self.media_revision = self.media_revision.saturating_add(1);
            self.media_address_seen = false;
            self.started = allowed.then_some(now);
            self.armed = allowed;
            self.failed = !allowed;
            self.candidate = None;
            self.invalidate_page();
        }

        pub fn fail(&mut self) {
            self.media_revision = self.media_revision.saturating_add(1);
            self.media_address_seen = false;
            self.started = None;
            self.failed = true;
            self.candidate = None;
            self.invalidate_page();
        }

        /// An explicit host-initiated transition is pending even before its first
        /// CEF callback. Old in-flight completion cannot re-confirm the same URL.
        pub fn reset_for_transition(&mut self) {
            let serial = self.serial.saturating_add(1);
            let media_revision = self.media_revision.saturating_add(1);
            *self = Self {
                serial,
                media_revision,
                ..Self::default()
            };
        }

        fn invalidate_page(&mut self) {
            self.confirmed_page = None;
            self.observation = None;
        }

        /// The token changes on a same-URL reload as well as a different URL.
        /// Use only with independent confirmed main-frame/visible-entry proof.
        pub fn confirmed_observation(&self) -> Option<NavigationObservation> {
            self.observation
        }

        /// Separate Media identity for an observed main-frame address, usable
        /// after pushState/hash without a fresh HTTP load. The caller must also
        /// verify the exact active browser/frame/visible entry and no loading.
        /// An address notification (even a duplicate), new navigation or
        /// failure invalidates an in-flight request. Never use as TLS proof.
        pub fn media_token(&self) -> Option<u64> {
            self.media_address_seen.then_some(self.media_revision)
        }

        /// A changed address, including same-document transitions, must not inherit
        /// old transport information. Conservatively wait for proof of a new load.
        pub fn address_changed(&mut self, url: &str) {
            // Caller supplies the actual CEF main-frame address event, never
            // text currently typed in the editor. No additional URL is saved.
            self.media_revision = self.media_revision.saturating_add(1);
            self.media_address_seen = true;
            if self.confirmed_page.as_deref() != Some(url) {
                self.invalidate_page();
            }
        }

        /// Exact match with independent visible-entry and main-frame identities.
        /// The caller checks the live browser, HTTP(S), and current TLS status.
        pub fn matches_page(
            &self,
            expected: &str,
            frame_url: &str,
            visible_url: &str,
            loading: bool,
        ) -> bool {
            !loading
                && self.confirmed_page.as_deref() == Some(expected)
                && expected == frame_url
                && frame_url == visible_url
        }

        /// The caller checks HTTP(S), valid URL, no credentials, and exact
        /// main frame. Require a content response rather than an intermediate
        /// redirect, download-only, error, or no-content response.
        pub fn loaded(&mut self, url: Option<String>, status: i32) {
            self.candidate = if self.armed
                && !self.failed
                && (matches!(status, 200..=299) && !matches!(status, 204 | 205) || status == 304)
            {
                url
            } else {
                None
            };
        }

        /// OnLoadingStateChange(false) follows frame end/error callbacks. Check the
        /// actual current main-frame URL again and consume the evidence once.
        pub fn finish(&mut self, actual_url: Option<&str>, success: bool) -> Option<String> {
            self.finish_at(actual_url, success, Instant::now())
        }
        fn finish_at(
            &mut self,
            actual_url: Option<&str>,
            success: bool,
            now: Instant,
        ) -> Option<String> {
            let candidate = self.candidate.take();
            let started = self.started.take();
            let had_main_navigation = self.armed || self.failed;
            let proved = self.armed && !self.failed && success;
            self.armed = false;
            self.failed = false;
            let committed = candidate.filter(|url| proved && Some(url.as_str()) == actual_url);
            if had_main_navigation {
                // Full completion after probe start also invalidates it, even
                // if loading began and ended between ordinary pump checks.
                self.media_revision = self.media_revision.saturating_add(1);
                self.media_address_seen = proved
                    && actual_url.is_some()
                    && (committed.is_some() || self.media_address_seen);
                self.confirmed_page.clone_from(&committed);
                self.observation = if committed.is_some() {
                    started.map(|start| NavigationObservation {
                        document_token: self.serial,
                        elapsed: now.saturating_duration_since(start),
                    })
                } else {
                    None
                };
            } else {
                if !success || actual_url.is_none() {
                    self.media_revision = self.media_revision.saturating_add(1);
                    self.media_address_seen = false;
                }
                if !success || self.confirmed_page.as_deref() != actual_url {
                    // A subframe-only/duplicate completion cannot create new
                    // transport proof, nor erase an observed SPA Media token.
                    self.invalidate_page();
                }
            }
            committed
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        const URL: &str = "https://example.test/one";
        const OTHER: &str = "https://example.test/two";

        #[test]
        fn media_identity_accepts_observed_spa_but_never_supplies_transport_proof() {
            let mut proof = CommitProof::default();
            assert!(proof.media_token().is_none());
            proof.begin(true);
            assert!(proof.media_token().is_none());
            proof.loaded(Some(URL.into()), 200);
            proof.finish(Some(URL), true);
            let initial = proof.media_token().unwrap();
            assert!(proof.matches_page(URL, URL, URL, false));
            // pushState/hash updates CEF's actual address, not necessarily a
            // main-frame load/commit. Media can be requested for that active
            // tab; TLS still has no new successful navigation proof.
            proof.address_changed(OTHER);
            let spa = proof.media_token().unwrap();
            assert_ne!(initial, spa);
            assert!(!proof.matches_page(OTHER, OTHER, OTHER, false));
            assert!(proof.confirmed_observation().is_none());
            proof.finish(Some(OTHER), true); // duplicate/subframe-only finish
            assert_eq!(proof.media_token(), Some(spa));
            // Address change during a probe invalidates it, even before a
            // future main-frame completion.
            proof.address_changed(URL);
            assert_ne!(proof.media_token(), Some(spa));
            proof.reset_for_transition(); // host reload of exact same URL
            assert!(proof.media_token().is_none());
            proof.begin(true);
            assert!(proof.media_token().is_none());
            proof.address_changed(URL);
            let during = proof.media_token().unwrap(); // caller must reject IsLoading
            proof.loaded(Some(URL.into()), 200);
            proof.finish(Some(URL), true);
            assert_ne!(proof.media_token(), Some(during));
            proof.fail();
            assert!(proof.media_token().is_none());
            proof.finish(Some(URL), false);
            assert!(proof.media_token().is_none());
            // Same-document browse with an actual main-frame address event
            // but no new document response is sufficient only for Media.
            proof.begin(true);
            proof.address_changed(OTHER);
            assert!(proof.media_token().is_some());
            proof.finish(Some(OTHER), true);
            assert!(proof.media_token().is_some());
            assert!(!proof.matches_page(OTHER, OTHER, OTHER, false));
        }
        #[test]
        fn observed_interval_and_document_token_only_follow_matching_commits() {
            let now = Instant::now();
            let mut proof = CommitProof::default();
            proof.begin_at(true, now);
            assert!(proof.confirmed_observation().is_none());
            // A redirect/main-frame browse restarts the bounded observation.
            proof.begin_at(true, now + Duration::from_millis(100));
            proof.loaded(Some(URL.into()), 200);
            assert_eq!(
                proof.finish_at(Some(URL), true, now + Duration::from_millis(350)),
                Some(URL.into())
            );
            let first = proof.confirmed_observation().unwrap();
            assert_eq!(first.elapsed, Duration::from_millis(250));
            // Duplicate/subframe finish must not create new timing/token.
            proof.finish_at(Some(URL), true, now + Duration::from_millis(500));
            assert_eq!(proof.confirmed_observation(), Some(first));
            // Even the exact same URL reload invalidates the first snapshot.
            proof.reset_for_transition();
            assert!(proof.confirmed_observation().is_none());
            proof.begin_at(true, now + Duration::from_secs(1));
            proof.loaded(Some(URL.into()), 200);
            proof.finish_at(Some(URL), true, now + Duration::from_millis(1220));
            let second = proof.confirmed_observation().unwrap();
            assert_ne!(second.document_token, first.document_token);
            assert_eq!(second.elapsed, Duration::from_millis(220));
            proof.address_changed(OTHER);
            assert!(proof.confirmed_observation().is_none());
            // Failed or conflicting main-frame completion cannot confirm timing.
            proof.begin_at(true, now + Duration::from_secs(2));
            proof.loaded(Some(URL.into()), 200);
            proof.fail();
            assert!(
                proof
                    .finish_at(Some(URL), false, now + Duration::from_secs(3))
                    .is_none()
            );
            assert!(proof.confirmed_observation().is_none());
            proof.begin_at(true, now + Duration::from_secs(4));
            proof.loaded(Some(URL.into()), 200);
            assert!(
                proof
                    .finish_at(Some(OTHER), true, now + Duration::from_secs(5))
                    .is_none()
            );
            assert!(proof.confirmed_observation().is_none());
        }
        #[test]
        fn successful_final_load_consumed_only_once() {
            let mut proof = CommitProof::default();
            for status in [200, 201, 206, 304] {
                proof.begin(true);
                proof.loaded(Some(URL.to_owned()), status);
                assert_eq!(proof.finish(Some(URL), true).as_deref(), Some(URL));
                assert_eq!(proof.finish(Some(URL), true), None);
            }
        }

        #[test]
        fn rejects_error_no_content_download_redirect_and_stale_url() {
            for status in [-1, 0, 100, 204, 205, 301, 302, 307, 400, 404, 500] {
                let mut proof = CommitProof::default();
                proof.begin(true);
                proof.loaded(Some(URL.to_owned()), status);
                assert_eq!(proof.finish(Some(URL), true), None, "{status}");
            }
            for actual in [None, Some(OTHER)] {
                let mut proof = CommitProof::default();
                proof.begin(true);
                proof.loaded(Some(URL.to_owned()), 200);
                assert_eq!(proof.finish(actual, true), None);
            }
            let mut proof = CommitProof::default();
            proof.begin(true);
            proof.loaded(None, 200);
            assert!(proof.finish(Some(URL), true).is_none());
        }

        #[test]
        fn transport_requires_each_current_identity_and_no_pending_load() {
            let mut proof = CommitProof::default();
            assert!(!proof.matches_page(URL, URL, URL, false));
            proof.begin(true);
            proof.loaded(Some(URL.to_owned()), 200);
            assert!(!proof.matches_page(URL, URL, URL, false));
            assert_eq!(proof.finish(Some(URL), true).as_deref(), Some(URL));
            assert!(proof.matches_page(URL, URL, URL, false));
            assert!(!proof.matches_page(URL, URL, URL, true));
            assert!(!proof.matches_page(OTHER, URL, URL, false));
            assert!(!proof.matches_page(URL, OTHER, URL, false));
            assert!(!proof.matches_page(URL, URL, OTHER, false));
            // A later subframe-only completion cannot consume or create proof.
            assert_eq!(proof.finish(Some(URL), true), None);
            assert!(proof.matches_page(URL, URL, URL, false));
            proof.address_changed(OTHER);
            proof.address_changed(URL);
            assert!(!proof.matches_page(URL, URL, URL, false));
        }

        #[test]
        fn transport_resets_on_host_transition_redirect_error_and_is_not_shared() {
            let mut proof = CommitProof::default();
            proof.begin(true);
            proof.loaded(Some(URL.to_owned()), 200);
            proof.finish(Some(URL), true);
            assert!(proof.matches_page(URL, URL, URL, false));
            assert!(!CommitProof::default().matches_page(URL, URL, URL, false));
            proof.begin(true);
            proof.loaded(Some(URL.to_owned()), 200);
            proof.reset_for_transition();
            assert_eq!(proof.finish(Some(URL), true), None);
            assert!(!proof.matches_page(URL, URL, URL, false));
            proof.begin(true);
            proof.loaded(Some(URL.to_owned()), 200);
            proof.begin(true); // redirect/another load
            proof.loaded(Some(OTHER.to_owned()), 200);
            proof.finish(Some(OTHER), true);
            assert!(!proof.matches_page(URL, URL, URL, false));
            assert!(proof.matches_page(OTHER, OTHER, OTHER, false));
            proof.fail(); // aborted/failed renderer or blocked URL
            assert!(!proof.matches_page(OTHER, OTHER, OTHER, false));
        }

        #[test]
        fn fail_or_new_navigation_invalidates_old_proof() {
            let mut proof = CommitProof::default();
            proof.loaded(Some(URL.to_owned()), 200); // no main-frame begin
            assert!(proof.finish(Some(URL), true).is_none());

            proof.begin(true);
            proof.loaded(Some(URL.to_owned()), 200);
            proof.fail(); // cancellation/error after load end
            proof.loaded(Some(URL.to_owned()), 200); // no recovery without new begin
            assert!(proof.finish(Some(URL), true).is_none());

            proof.begin(true);
            proof.loaded(Some(URL.to_owned()), 200);
            assert!(proof.finish(Some(URL), false).is_none());

            proof.begin(true);
            proof.loaded(Some(URL.to_owned()), 200);
            proof.begin(true);
            assert!(proof.finish(Some(URL), true).is_none());

            proof.begin(false); // blocked navigation
            proof.loaded(Some(URL.to_owned()), 200);
            assert!(proof.finish(Some(URL), true).is_none());
        }
    }
}
#[cfg(any(windows, feature = "linux-desktop"))]
pub use navigation_commit::{CommitProof, NavigationObservation};

// Auxiliary Chrome-style DevTools browsers never participate in the ordinary
// tab tracker or its model/native-container slots. Retain every exact inspector
// until its own CEF OnBeforeClose, and defer accepted opener teardown until the
// last associated inspector closes. No wall-clock guess or HWND ownership hack.
#[cfg(any(windows, test))]
mod inspector_lifetime {
    use std::collections::{BTreeMap, BTreeSet};

    pub(crate) struct OwnedInspectors<T, K> {
        entries: BTreeMap<i32, (i32, T, bool)>, // inspector id -> opener id, ref, close requested
        deferred_openers: BTreeMap<i32, K>,
        destroyed_openers: BTreeSet<i32>,
        shutdown: bool,
    }
    impl<T, K> Default for OwnedInspectors<T, K> {
        fn default() -> Self {
            Self {
                entries: BTreeMap::new(),
                deferred_openers: BTreeMap::new(),
                destroyed_openers: BTreeSet::new(),
                shutdown: false,
            }
        }
    }
    impl<T: Clone, K> OwnedInspectors<T, K> {
        pub(crate) fn register(&mut self, opener: i32, id: i32, browser: T) -> bool {
            if opener == id || self.entries.contains_key(&id) {
                return false;
            }
            self.entries.insert(id, (opener, browser, false));
            true
        }
        pub(crate) fn has_live_for(&self, opener: i32) -> bool {
            self.entries
                .values()
                .any(|(owner, _, closing)| *owner == opener && !closing)
        }
        fn has_for(&self, opener: i32) -> bool {
            self.entries.values().any(|(owner, _, _)| *owner == opener)
        }
        /// True means retain the opener's own native container until inspectors drain.
        pub(crate) fn defer_owner(&mut self, opener: i32, key: K) -> bool {
            if !self.has_for(opener) {
                return false;
            }
            self.deferred_openers.entry(opener).or_insert(key);
            true
        }
        pub(crate) fn owner_closed(&mut self, opener: i32) {
            self.deferred_openers.remove(&opener);
            if self.has_for(opener) {
                self.destroyed_openers.insert(opener);
            }
        }
        fn close_authorized(&self, opener: i32) -> bool {
            self.shutdown
                || self.deferred_openers.contains_key(&opener)
                || self.destroyed_openers.contains(&opener)
        }
        /// Snapshot candidates after returning to the UI pump; CEF can call
        /// OnAfterCreated before attaching the new Chrome window. Selection
        /// does NOT consume the request: the host may not be ready yet.
        pub(crate) fn pending_closes(&self) -> Vec<(i32, i32, T)> {
            self.entries
                .iter()
                .filter_map(|(&id, (opener, browser, closing))| {
                    if !*closing && self.close_authorized(*opener) {
                        Some((*opener, id, browser.clone()))
                    } else {
                        None
                    }
                })
                .collect()
        }
        /// Commit only when the caller has the exact live CEF host and is about
        /// to request mandatory auxiliary close. Recheck the opener/id after
        /// taking the snapshot: an earlier callback may have removed it.
        pub(crate) fn mark_close_requested(&mut self, opener: i32, id: i32) -> bool {
            if !self.close_authorized(opener) {
                return false;
            }
            let Some((owner, _, closing)) = self.entries.get_mut(&id) else {
                return false;
            };
            if *owner != opener || *closing {
                return false;
            }
            *closing = true;
            true
        }
        pub(crate) fn begin_shutdown(&mut self) {
            self.shutdown = true;
        }
        /// Ignore stale/mismatched notifications; release the exact ref only
        /// from its own OnBeforeClose. Return an accepted opener close once.
        pub(crate) fn before_close(&mut self, opener: i32, id: i32) -> Option<K> {
            if self
                .entries
                .get(&id)
                .is_none_or(|(owner, _, _)| *owner != opener)
            {
                return None;
            }
            self.entries.remove(&id);
            if self.has_for(opener) {
                None
            } else {
                self.destroyed_openers.remove(&opener);
                self.deferred_openers.remove(&opener)
            }
        }
        pub(crate) fn drained(&self) -> bool {
            self.entries.is_empty()
                && self.deferred_openers.is_empty()
                && self.destroyed_openers.is_empty()
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn accepted_opener_close_waits_for_exact_inspectors_and_does_not_close_other_tabs() {
            let mut owned = OwnedInspectors::default();
            assert!(owned.register(7, 10, "a"));
            assert!(owned.register(7, 11, "b"));
            assert!(owned.register(8, 12, "other"));
            assert!(!owned.register(7, 7, "opener"));
            assert!(!owned.register(8, 10, "duplicate"));
            assert!(owned.has_live_for(7));
            assert!(owned.defer_owner(7, "tab-generation-a"));
            assert_eq!(owned.pending_closes(), vec![(7, 10, "a"), (7, 11, "b")]);
            // A snapshot isn't a close request; an unavailable host retries.
            assert_eq!(owned.pending_closes(), vec![(7, 10, "a"), (7, 11, "b")]);
            assert!(owned.has_live_for(7));
            assert!(!owned.mark_close_requested(8, 10)); // wrong opener
            assert!(!owned.mark_close_requested(8, 12)); // owner not closing
            assert!(owned.mark_close_requested(7, 10));
            assert!(!owned.mark_close_requested(7, 10)); // not dispatched twice
            assert_eq!(owned.pending_closes(), vec![(7, 11, "b")]);
            assert!(owned.mark_close_requested(7, 11));
            assert!(!owned.has_live_for(7));
            assert!(owned.pending_closes().is_empty());
            assert_eq!(owned.before_close(8, 10), None); // wrong opener
            assert_eq!(owned.before_close(7, 10), None); // one inspector remains
            assert_eq!(owned.before_close(7, 11), Some("tab-generation-a"));
            assert_eq!(owned.before_close(7, 11), None); // no duplicate teardown
            assert!(owned.has_live_for(8));
            assert!(!owned.drained());
            owned.owner_closed(8);
            assert_eq!(owned.pending_closes(), vec![(8, 12, "other")]);
            assert!(owned.mark_close_requested(8, 12));
            owned.before_close(8, 12);
            assert!(owned.drained());
        }
        #[test]
        fn snapshot_race_keeps_unready_inspector_pending_and_never_commits_a_stale_close() {
            let mut owned = OwnedInspectors::default();
            assert!(owned.register(7, 10, "about to close itself"));
            assert!(owned.register(7, 11, "host not ready"));
            assert!(owned.register(8, 12, "unrelated"));
            assert!(owned.defer_owner(7, "deferred owner"));
            let candidates = owned.pending_closes();
            assert_eq!(candidates.len(), 2);
            // OnBeforeClose can arrive for a browser between candidate
            // selection and host validation. It cannot consume another ref.
            assert_eq!(owned.before_close(7, 10), None);
            assert!(!owned.mark_close_requested(candidates[0].0, candidates[0].1));
            // Null/not-yet-valid host means do not mark the other candidate.
            assert_eq!(owned.pending_closes(), vec![(7, 11, "host not ready")]);
            assert!(!owned.drained());
            assert!(owned.mark_close_requested(7, 11));
            assert!(owned.pending_closes().is_empty());
            // Mandatory auxiliary close is dispatched exactly once, but it
            // does not complete the owner close until CEF's final callback.
            assert!(!owned.drained());
            assert_eq!(owned.before_close(7, 11), Some("deferred owner"));
            assert!(owned.has_live_for(8));
            assert!(!owned.mark_close_requested(8, 12));
            owned.begin_shutdown();
            assert_eq!(owned.pending_closes(), vec![(8, 12, "unrelated")]);
            assert!(owned.mark_close_requested(8, 12));
            assert_eq!(owned.before_close(8, 12), None);
            assert!(owned.drained());
        }
        #[test]
        fn shutdown_drains_auxiliary_refs_and_late_creations_without_stale_teardown() {
            let mut owned = OwnedInspectors::default();
            assert!(owned.register(3, 5, 5));
            assert!(owned.defer_owner(3, 99));
            owned.begin_shutdown();
            assert_eq!(owned.pending_closes(), vec![(3, 5, 5)]);
            assert!(owned.mark_close_requested(3, 5));
            assert!(!owned.drained());
            owned.owner_closed(3); // owner already destroyed externally
            assert!(owned.register(4, 6, 6)); // a late inspector must be closed too
            assert_eq!(owned.pending_closes(), vec![(4, 6, 6)]);
            assert!(owned.mark_close_requested(4, 6));
            assert_eq!(owned.before_close(3, 5), None);
            assert!(!owned.drained());
            assert_eq!(owned.before_close(4, 6), None);
            assert!(owned.drained());
        }
    }
}
#[cfg(windows)]
pub(crate) use inspector_lifetime::OwnedInspectors;
