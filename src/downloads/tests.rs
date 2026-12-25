//! Portable regression tests; not a substitute for native CEF smoke.
use super::{model::*, paths::*, registry::*};
use std::{
    ffi::OsStr,
    path::PathBuf,
    time::{Duration, Instant},
};
#[test]
fn speed_resets_on_pause_and_regressing_counter() {
    let start = Instant::now();
    let mut speed = Speed::default();
    speed.sample(start, 0, true);
    speed.sample(start + Duration::from_secs(2), 4096, true);
    assert!(speed.bytes_per_second > 1000.0 && speed.bytes_per_second < 2048.0);
    assert!(speed.eta(4096, Some(8192)).is_some());
    speed.sample(start + Duration::from_secs(3), 4096, false);
    assert_eq!(speed.eta(4096, Some(8192)), None);
    speed.sample(start + Duration::from_secs(30), 4096, true);
    assert_eq!(speed.bytes_per_second, 0.0);
    speed.sample(start + Duration::from_secs(31), 10, true);
    assert_eq!(speed.bytes_per_second, 0.0);
}
#[test]
fn lifecycle_marks_only_running_and_paused_active() {
    for state in [State::Running, State::Paused] {
        assert!(state.active());
    }
    for state in [
        State::Complete,
        State::Cancelled,
        State::Failed,
        State::Interrupted,
    ] {
        assert!(!state.active());
    }
}
#[test]
fn rejects_windows_reserved_and_unsafe_names() {
    for name in [
        "",
        ".",
        "..",
        "a/b",
        "a\\b",
        "a:b",
        "nUl.txt",
        "lpt¹.pdf",
        "com9",
        "a.",
        "a ",
        "x\n",
        "a?",
        "AUX .foo",
    ] {
        assert!(!safe_filename(OsStr::new(name)), "{name:?}");
    }
    for name in [
        "hello.txt",
        "имя.zip",
        "test (2).pdf",
        "lpt10.txt",
        ".hidden",
    ] {
        assert!(safe_filename(OsStr::new(name)), "{name:?}");
    }
}
#[test]
fn duplicate_names_are_not_overwritten() {
    let dir =
        std::env::temp_dir().join(format!("chrome-rust-download-test-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("data.zip"), b"existing").unwrap();
    let reserved = [dir.join("DATA (1).ZIP")];
    let next = choose_unique(&dir, OsStr::new("data.zip"), &reserved).unwrap();
    assert_eq!(next, dir.join("data (2).zip"));
    assert_eq!(std::fs::read(dir.join("data.zip")).unwrap(), b"existing");
    assert!(choose_unique(&PathBuf::from("relative"), OsStr::new("x"), &[]).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn atomic_directories_keep_same_filename_separate() {
    let root = std::env::temp_dir().join(format!("chrome-cef-reserve-test-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let first = reserve(&root, 123, OsStr::new("same.zip")).unwrap();
    std::fs::write(&first, b"preserve").unwrap();
    let second = reserve(&root, 123, OsStr::new("same.zip")).unwrap();
    assert_ne!(first, second);
    assert!(first.parent().unwrap().is_dir());
    assert!(second.parent().unwrap().is_dir());
    assert!(!second.exists());
    assert_eq!(std::fs::read(first).unwrap(), b"preserve");
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn registry_is_weak_and_keys_do_not_resolve_on_other_threads() {
    use std::{cell::RefCell, rc::Rc};
    thread_local! {
        static LOCAL: RefCell<LocalRegistry<u32>> = const { RefCell::new(LocalRegistry::new()) };
    }
    let value = Rc::new(7);
    let key = LOCAL.with(|r| r.borrow_mut().register(&value));
    assert_eq!(LOCAL.with(|r| r.borrow().get(key).map(|p| *p)), Some(7));
    assert_eq!(Rc::strong_count(&value), 1);
    std::thread::spawn(move || {
        // Different thread even with another value registered cannot resolve this key.
        let other = Rc::new(99);
        let other_key = LOCAL.with(|r| r.borrow_mut().register(&other));
        assert_ne!(other_key, key);
        assert!(LOCAL.with(|r| r.borrow().get(key).is_none()));
    })
    .join()
    .unwrap();
    drop(value);
    assert!(LOCAL.with(|r| r.borrow().get(key).is_none()));
    let later = Rc::new(8);
    let later_key = LOCAL.with(|r| r.borrow_mut().register(&later));
    assert_ne!(key, later_key);
    assert_eq!(LOCAL.with(|r| r.borrow().len()), 1);
}
#[test]
fn pending_commands_require_native_ack_and_expire() {
    let now = Instant::now();
    let pause = Pending::new(Action::Pause, now);
    assert!(!pause.confirmed(State::Running));
    assert!(pause.confirmed(State::Paused));
    let resume = Pending::new(Action::Resume, now);
    assert!(!resume.confirmed(State::Interrupted));
    assert!(!resume.confirmed(State::Paused));
    assert!(resume.confirmed(State::Running));
    let cancel = Pending::new(Action::Cancel, now);
    assert!(!cancel.confirmed(State::Running));
    assert!(!cancel.confirmed(State::Paused));
    assert!(cancel.confirmed(State::Cancelled));
    assert!(cancel.confirmed(State::Complete));
    assert!(!cancel.expired(now + Duration::from_secs(7)));
    assert!(cancel.expired(now + Duration::from_secs(8)));
}
#[test]
fn cleanup_only_removes_empty_owned_reservation() {
    let root = std::env::temp_dir().join(format!("chrome-cef-clean-test-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let selected = reserve(&root, 55, OsStr::new("safe.bin")).unwrap();
    std::fs::write(&selected, b"preserve").unwrap();
    assert!(!clean_empty_reservation(&root, 55, &selected));
    assert_eq!(std::fs::read(&selected).unwrap(), b"preserve");
    std::fs::remove_file(&selected).unwrap();
    assert!(!clean_empty_reservation(&root, 56, &selected));
    assert!(selected.parent().unwrap().exists());
    assert!(clean_empty_reservation(&root, 55, &selected));
    assert!(!selected.parent().unwrap().exists());
    std::fs::remove_dir(&root).unwrap();
}

#[test]
fn idle_history_stays_dirty_until_panel_open_and_snapshot_consumes_it() {
    let mut gate = MaintenanceGate::default();
    assert_eq!(gate.begin(), None);
    assert!(!gate.take_view_changed());
    gate.changed(true);
    assert_eq!(gate.begin(), Some(true));
    gate.finish(false, false);
    // Closed panel runs maintain only; its pending view remains available.
    for _ in 0..7_200 {
        assert_eq!(gate.begin(), None);
    }
    assert!(gate.take_view_changed());
    assert!(!gate.take_view_changed());
    // Native progress/event or an explicit command wakes work and the view.
    gate.changed(false);
    assert_eq!(gate.begin(), Some(false));
    gate.finish(true, false);
    assert!(gate.take_view_changed());
    assert_eq!(gate.begin(), Some(false));
    gate.finish(true, true);
    assert!(gate.take_view_changed());
    assert_eq!(gate.begin(), Some(false));
    gate.finish(false, false);
    assert_eq!(gate.begin(), None);
}

#[test]
fn cleanup_retries_are_timed_bounded_and_do_not_spend_on_extra_snapshots() {
    let start = Instant::now();
    let mut retry = CleanupRetry::default();
    assert!(retry.attempt(start));
    for millis in [0, 1, 100, 499] {
        assert!(!retry.attempt(start + Duration::from_millis(millis)));
        assert!(retry.pending());
    }
    for millis in [500, 1000, 1500, 2000] {
        assert!(retry.attempt(start + Duration::from_millis(millis)));
    }
    assert!(!retry.pending());
    assert!(!retry.attempt(start + Duration::from_secs(30)));
    let mut successful = CleanupRetry::default();
    assert!(successful.attempt(start));
    successful.complete();
    assert!(!successful.pending());
}

#[test]
fn pending_and_cleanup_keep_gate_awake_until_they_settle() {
    let start = Instant::now();
    let mut gate = MaintenanceGate::default();
    let pending = Pending::new(Action::Resume, start);
    let mut retry = CleanupRetry::default();
    gate.changed(false);
    for half_seconds in 0..17 {
        let now = start + Duration::from_millis(half_seconds * 500);
        assert!(
            gate.begin().is_some(),
            "must tick pending resume or cleanup"
        );
        if retry.pending() {
            retry.attempt(now);
        }
        let resume_waiting = !pending.expired(now);
        gate.finish(resume_waiting || retry.pending(), !resume_waiting);
    }
    assert!(!retry.pending());
    assert_eq!(gate.begin(), None);
    assert!(gate.take_view_changed());
}

#[test]
fn history_pruning_retains_200_newest_terminal_and_all_protected_rows() {
    // Each third item is running/paused/pending resume: preserve at any position.
    let mut rows: Vec<_> = (0..315).map(|id| (id, id % 3 == 0)).collect();
    let old = rows.clone();
    let evicted = evict_excess(&mut rows, 200, |row| row.1);
    let expected_evicted: Vec<_> = old.iter().copied().filter(|row| !row.1).take(10).collect();
    assert_eq!(evicted, expected_evicted);
    assert_eq!(rows.iter().filter(|row| !row.1).count(), 200);
    assert_eq!(rows.iter().filter(|row| row.1).count(), 105);
    assert_eq!(
        rows,
        old.into_iter()
            .filter(|row| !expected_evicted.contains(row))
            .collect::<Vec<_>>()
    );
    assert!(evict_excess(&mut rows, 200, |row| row.1).is_empty());
}

#[test]
fn idle_work_count_at_half_second_ticks() {
    const ROWS: usize = 200;
    const TICKS: usize = 7_200; // one hour of 500 ms UI ticks
    let mut gate = MaintenanceGate::default();
    gate.changed(true);
    assert_eq!(gate.begin(), Some(true));
    gate.finish(false, false);
    assert!(gate.take_view_changed()); // initial force snapshot
    let mut visited = 0;
    let mut formatted = 0;
    for _ in 0..TICKS {
        if let Some(prune) = gate.begin() {
            visited += ROWS + if prune { ROWS } else { 0 };
            gate.finish(false, false);
        }
        if gate.take_view_changed() {
            formatted += ROWS;
        }
    }
    assert_eq!(visited, 0);
    assert_eq!(formatted, 0);
    assert_eq!(ROWS * TICKS * 2, 2_880_000); // beta.3 two maintenance scans
    assert_eq!(ROWS * TICKS, 1_440_000); // beta.3 visible poll row snapshots
}

/// Synthetic idle-maintenance kernel only. No CEF, UI, RSS, or device FPS claims.
#[test]
#[ignore = "manual optimized microbench; prints timing, never a pass/fail speed threshold"]
fn idle_maintenance_microbench() {
    use std::hint::black_box;
    const ROWS: usize = 200;
    const TICKS: usize = 100_000;
    let mut rows: Vec<_> = (0..ROWS)
        .map(|_| (State::Complete, Speed::default()))
        .collect();
    let now = Instant::now();
    let mut baseline_ns = Vec::new();
    let mut gate_ns = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        for _ in 0..TICKS {
            for row in black_box(&mut rows) {
                black_box(row.1.sample(now, 0, false));
            }
            let mut done = 0;
            for row in black_box(&rows).iter().rev() {
                if !row.0.active() {
                    done += 1;
                }
            }
            black_box(done);
        }
        baseline_ns.push(start.elapsed().as_nanos());
        let mut gate = MaintenanceGate::default();
        let start = Instant::now();
        for _ in 0..TICKS {
            black_box(black_box(&mut gate).begin());
        }
        gate_ns.push(start.elapsed().as_nanos());
    }
    baseline_ns.sort_unstable();
    gate_ns.sort_unstable();
    println!(
        "Synthetic {ROWS} settled rows x {TICKS} ticks, median of 5: beta3-style two scans={} ns; beta4 gate={} ns; row visits {} -> 0",
        baseline_ns[2],
        gate_ns[2],
        ROWS * TICKS * 2
    );
}
