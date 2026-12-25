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
