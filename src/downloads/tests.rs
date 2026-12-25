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
