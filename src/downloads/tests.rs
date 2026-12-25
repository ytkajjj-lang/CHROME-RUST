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

struct BoundaryFixture(PathBuf);
impl BoundaryFixture {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "chrome-rust-folder-boundary-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("{error}"),
            }
        }
    }
}
impl Drop for BoundaryFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn folder_boundary_only_returns_exact_owned_folder_not_executable_file() {
    use super::boundary::{completed_owned_folder, potentially_executable};
    let fixture = BoundaryFixture::new();
    let root = fixture.0.join("downloads");
    let selected = reserve(&root, 10, OsStr::new("installer.exe")).unwrap();
    // Synthetic text, not an actual executable, and never opened/launched.
    std::fs::write(&selected, b"fixture only").unwrap();
    assert!(potentially_executable(OsStr::new("installer.exe")));
    let folder = completed_owned_folder(&root, 10, &selected, &selected).unwrap();
    assert!(folder.is_dir());
    assert_ne!(folder, selected);
    assert_eq!(
        std::fs::canonicalize(folder).unwrap(),
        std::fs::canonicalize(selected.parent().unwrap()).unwrap()
    );
    assert_eq!(std::fs::read(&selected).unwrap(), b"fixture only");
}

#[test]
fn folder_boundary_rejects_mismatched_selection_foreign_paths_and_wrong_reservation() {
    use super::boundary::completed_owned_folder;
    let fixture = BoundaryFixture::new();
    let root = fixture.0.join("downloads");
    let selected = reserve(&root, 10, OsStr::new("data.bin")).unwrap();
    std::fs::write(&selected, b"fixture").unwrap();
    let different_file = selected.parent().unwrap().join("different.bin");
    std::fs::write(&different_file, b"different").unwrap();
    assert!(completed_owned_folder(&root, 10, &selected, &different_file).is_err());
    assert!(completed_owned_folder(&root, 11, &selected, &selected).is_err());
    assert!(completed_owned_folder(&fixture.0, 10, &selected, &selected).is_err());
    let foreign = fixture.0.join("foreign.bin");
    std::fs::write(&foreign, b"foreign").unwrap();
    assert!(completed_owned_folder(&root, 10, &selected, &foreign).is_err());
    let wrong = root.join(format!("chrome-{}-10-1000", std::process::id()));
    std::fs::create_dir(&wrong).unwrap();
    let wrong_file = wrong.join("data.bin");
    std::fs::write(&wrong_file, b"unowned").unwrap();
    assert!(completed_owned_folder(&root, 10, &wrong_file, &wrong_file).is_err());
    assert_eq!(std::fs::read(&foreign).unwrap(), b"foreign");
}

#[test]
fn folder_boundary_rejects_missing_file_directory_and_traversal() {
    use super::boundary::completed_owned_folder;
    let fixture = BoundaryFixture::new();
    let root = fixture.0.join("downloads");
    let selected = reserve(&root, 10, OsStr::new("data.bin")).unwrap();
    assert!(completed_owned_folder(&root, 10, &selected, &selected).is_err());
    std::fs::create_dir(&selected).unwrap();
    assert!(completed_owned_folder(&root, 10, &selected, &selected).is_err());
    std::fs::remove_dir(&selected).unwrap();
    std::fs::write(&selected, b"fixture").unwrap();
    let traversal = selected
        .parent()
        .unwrap()
        .join("..")
        .join(selected.parent().unwrap().file_name().unwrap())
        .join("data.bin");
    assert!(completed_owned_folder(&root, 10, &selected, &traversal).is_err());
    assert!(completed_owned_folder(&root, 10, &traversal, &traversal).is_err());
}

#[cfg(unix)]
#[test]
fn folder_boundary_rejects_symlink_file_reservation_and_root_ancestor() {
    use super::boundary::completed_owned_folder;
    use std::os::unix::fs::symlink;
    let fixture = BoundaryFixture::new();
    let root = fixture.0.join("downloads");
    let outside = fixture.0.join("outside");
    std::fs::create_dir(&outside).unwrap();
    let foreign = outside.join("data.bin");
    std::fs::write(&foreign, b"foreign fixture").unwrap();
    let selected = reserve(&root, 10, OsStr::new("data.bin")).unwrap();
    symlink(&foreign, &selected).unwrap();
    assert!(completed_owned_folder(&root, 10, &selected, &selected).is_err());
    std::fs::remove_file(&selected).unwrap();
    let reserved_dir = selected.parent().unwrap();
    std::fs::remove_dir(reserved_dir).unwrap();
    symlink(&outside, reserved_dir).unwrap();
    assert!(completed_owned_folder(&root, 10, &selected, &selected).is_err());
    let target_root = outside.join("real-downloads");
    std::fs::create_dir(&target_root).unwrap();
    let link = fixture.0.join("linked-parent");
    symlink(&outside, &link).unwrap();
    let symlink_root = link.join("real-downloads");
    let via_link = reserve(&symlink_root, 11, OsStr::new("data.bin")).unwrap();
    std::fs::write(&via_link, b"fixture through link").unwrap();
    assert!(completed_owned_folder(&symlink_root, 11, &via_link, &via_link).is_err());
    assert_eq!(std::fs::read(&foreign).unwrap(), b"foreign fixture");
}

#[test]
fn folder_boundary_lexical_device_unc_relative_paths_and_remote_drive_types() {
    use super::boundary::{allowed_drive_type, local_path};
    use std::path::Path;
    for input in [
        "relative",
        "C:relative",
        r"\\server\share\folder",
        r"\\?\C:\folder",
        r"\\.\C:\folder",
        "//server/share/folder",
    ] {
        assert!(local_path(Path::new(input), false).is_err(), "{input}");
    }
    for kind in [0, 1, 4, 5, 6, 7] {
        assert!(!allowed_drive_type(kind));
    }
    assert!(allowed_drive_type(2));
    assert!(allowed_drive_type(3));
    #[cfg(windows)]
    {
        assert!(local_path(Path::new(r"C:\folder\..\outside"), false).is_err());
        assert!(local_path(Path::new(r"C:\folder"), false).is_ok());
        // Canonicalization may produce verbatim disk syntax internally; the
        // returned ordinary drive path must never retain the extended prefix.
        assert_eq!(
            local_path(Path::new(r"\\?\C:\folder"), true).unwrap(),
            PathBuf::from(r"C:\folder")
        );
        assert!(local_path(Path::new(r"\\?\UNC\server\share\folder"), true).is_err());
    }
}

#[test]
fn executable_name_warning_is_advisory_case_insensitive_and_not_save_block() {
    use super::boundary::potentially_executable;
    for name in [
        "Setup.EXE",
        "report.pdf.exe",
        ".scr",
        "command.CmD",
        "script.ps1",
        "shortcut.lnk",
        "site.URL",
        "package.msi",
        "test.hta",
        "foo\u{202e}txt",
    ] {
        assert!(potentially_executable(OsStr::new(name)), "{name}");
        assert!(
            safe_filename(OsStr::new(name)),
            "warning must not prevent save: {name}"
        );
    }
    for name in [
        "readme.txt",
        "document.pdf",
        "archive.zip",
        "image.png",
        "video.mp4",
    ] {
        assert!(!potentially_executable(OsStr::new(name)), "{name}");
    }
}

#[test]
fn new_download_admission_limits_active_writes() {
    use super::model::can_admit_download;
    for total in 0..=10 {
        for per_tab in 0..=6 {
            assert_eq!(can_admit_download(total, per_tab), total < 8 && per_tab < 4);
        }
    }
}

fn displayed(state: State) -> ViewState {
    ViewState {
        state,
        received: 1024,
        total: Some(4096),
        rate: if state == State::Running { 2048 } else { 0 },
        eta: if state == State::Running {
            Some(62)
        } else {
            None
        },
        pending: None,
        unconfirmed: false,
        callback_present: matches!(state, State::Running | State::Paused | State::Interrupted),
        actual_present: true,
        folder_available: state == State::Complete,
    }
}

#[test]
fn exact_download_presentation_cache_preserves_actions_and_messages() {
    use std::rc::Rc;
    let mut row = Presentation::new(17, "имя.EXE".into());
    let running = displayed(State::Running);
    let first = row.snapshot(running);
    let caption = "имя.EXE · Загружается · 1.0 КиБ / 4.0 КиБ · 2.0 КиБ/с · 00:01:02 · потенциально исполняемый файл/ярлык: браузер не запускает";
    assert_eq!(first.caption, caption);
    assert_eq!(first.control_key(), (17, 0b0101));
    assert!(Rc::ptr_eq(&first, &row.snapshot(running)));
    let mut changed = running;
    changed.received += 1024;
    let progress = row.snapshot(changed);
    assert_eq!(progress.control_key(), first.control_key());
    assert!(progress.caption.contains("2.0 КиБ / 4.0 КиБ"));
    assert!(!Rc::ptr_eq(&progress, &first));
    assert_eq!(
        first.caption, caption,
        "UI-held old snapshot stays immutable"
    );
    changed.total = None;
    assert!(!row.snapshot(changed).caption.contains(" / "));
    changed.rate = 0;
    changed.eta = None;
    assert!(row.snapshot(changed).caption.contains("0 Б/с"));
    assert!(!row.snapshot(changed).caption.contains("00:01:02"));
    // Pending, confirmed, timeout and late callback changes must all invalidate
    // actions/labels. This exercises the very snapshot used by native Item::view.
    for state in [
        State::Running,
        State::Paused,
        State::Interrupted,
        State::Complete,
        State::Cancelled,
        State::Failed,
    ] {
        for pending in [
            None,
            Some(Action::Pause),
            Some(Action::Resume),
            Some(Action::Cancel),
        ] {
            for callback in [false, true] {
                for actual in [false, true] {
                    for unconfirmed in [false, true] {
                        for folder in [false, true] {
                            let v = ViewState {
                                pending,
                                callback_present: callback,
                                actual_present: actual,
                                unconfirmed,
                                folder_available: folder,
                                ..displayed(state)
                            };
                            let rendered = row.snapshot(v);
                            let active = state.active() || pending == Some(Action::Resume);
                            let pause =
                                callback && actual && pending.is_none() && state == State::Running;
                            let resume = callback
                                && actual
                                && pending.is_none()
                                && matches!(state, State::Paused | State::Interrupted);
                            let cancel =
                                callback && state.active() && pending != Some(Action::Cancel);
                            assert_eq!(rendered.active, active);
                            assert_eq!(
                                rendered.control_key(),
                                (
                                    17,
                                    u8::from(pause)
                                        | u8::from(resume) << 1
                                        | u8::from(cancel) << 2
                                        | u8::from(!active && folder) << 3
                                )
                            );
                            assert_eq!(
                                rendered.caption.contains("команда не подтверждена движком"),
                                unconfirmed && pending.is_none()
                            );
                            assert_eq!(
                                rendered.caption.contains("можно попробовать продолжить"),
                                state == State::Interrupted && resume
                            );
                            assert_eq!(
                                rendered.caption.contains("запрошена пауза"),
                                pending == Some(Action::Pause)
                            );
                            assert_eq!(
                                rendered.caption.contains("запрошено продолжение"),
                                pending == Some(Action::Resume)
                            );
                            assert_eq!(
                                rendered.caption.contains("запрошена отмена"),
                                pending == Some(Action::Cancel)
                            );
                            assert!(Rc::ptr_eq(&rendered, &row.snapshot(v)));
                        }
                    }
                }
            }
        }
    }
    let complete = row.snapshot(displayed(State::Complete));
    assert_eq!(complete.control_key(), (17, 0b1000));
    let old = Rc::downgrade(&complete);
    drop(complete);
    row.snapshot(displayed(State::Failed));
    assert!(
        old.upgrade().is_none(),
        "cache retains only latest snapshot"
    );
    assert!(!first.folder_available);
}

#[test]
fn one_active_download_does_not_rebuild_200_settled_presentations() {
    use std::rc::Rc;
    const SETTLED: usize = 200;
    // Same 500ms cadence as App Tick. A sustained hour with one transfer and
    // 200 completed rows; exclude the same initial panel snapshot on both sides.
    const TICKS: usize = 7_200;
    let complete = displayed(State::Complete);
    let mut settled: Vec<_> = (0..SETTLED)
        .map(|id| Presentation::new(id as u64, format!("fixture-{id}.bin")))
        .collect();
    let retained: Vec<_> = settled.iter_mut().map(|r| r.snapshot(complete)).collect();
    let mut active = Presentation::new(SETTLED as u64, "active.bin".into());
    let mut current = active.snapshot(displayed(State::Running));
    let mut rebuilt = 0;
    for tick in 1..=TICKS {
        let next = active.snapshot(ViewState {
            received: 1024 + tick as u64,
            ..displayed(State::Running)
        });
        rebuilt += usize::from(!Rc::ptr_eq(&current, &next));
        assert_eq!(current.control_key(), next.control_key());
        current = next;
        for (row, old) in settled.iter_mut().zip(&retained) {
            let new = row.snapshot(complete);
            rebuilt += usize::from(!Rc::ptr_eq(old, &new));
            assert_eq!(new.control_key(), old.control_key());
        }
    }
    // In beta.5 every changed poll called Item::view() for every row and
    // Window created a caption/map/set for all of them. These are counts of
    // actual immutable snapshot rebuilds, not OS/CEF/device CPU or FPS claims.
    assert_eq!(rebuilt, TICKS);
    let previous = (SETTLED + 1) * TICKS;
    assert_eq!(previous, 1_447_200);
    println!(
        "download row builds: beta.5 {previous}, cached {rebuilt}, unchanged avoided {}",
        previous - rebuilt
    );
}
