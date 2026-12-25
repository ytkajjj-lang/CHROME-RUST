//! Regression tests run only in temporary test-owned profiles.
use super::sanitize::MAX_EXCEPTIONS;
use super::storage::TEMP_SEQUENCE;
use super::*;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

struct TempProfile(PathBuf);
impl TempProfile {
    fn new() -> Self {
        loop {
            let serial = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("chrome-rust-model-{}-{serial}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
}
impl Drop for TempProfile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn selection_and_closed_tab_order_and_unique_ids() {
    let mut model = Model::default();
    let first = model.active_id();
    let second = model.new_tab("https://example.com/");
    let third = model.new_tab("https://example.org/");
    assert_eq!(model.cycle(true), Some(first));
    assert_eq!(model.cycle(false), Some(third));
    assert!(model.select(second));
    assert!(!model.select(900));
    assert!(model.close(second));
    assert_eq!(model.active_id(), third);
    assert!(!model.close(second));
    let reopened = model.reopen().unwrap();
    assert_ne!(reopened, second);
    assert_eq!(
        model.tabs.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![first, reopened, third]
    );
    assert_eq!(model.active_id(), reopened);
    assert_eq!(model.reopen(), None);
}

#[test]
fn generation_and_real_history_state() {
    let mut model = Model::default();
    let id = model.active_id();
    assert!(model.set_loaded(id, true));
    let generation = model.active().generation;
    model.active_mut().can_go_back = true;
    model.active_mut().can_go_forward = true;
    assert!(model.set_loaded(id, false));
    assert_eq!(model.active().generation, generation + 1);
    assert!(!model.active().can_go_back && !model.active().can_go_forward);
    assert!(model.set_loaded(id, false));
    assert_eq!(model.active().generation, generation + 1);
    assert!(model.set_loaded(id, true));
    assert_eq!(model.active().generation, generation + 1);
}

#[test]
fn roundtrip_lazy_order_active_preferences_bookmarks_no_userinfo() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    let first = model.active_id();
    let private = "https://username:secret@example.org/path?q=rust#section";
    let canonical = "https://example.org/path?q=rust#section";
    let second = model.new_tab(private);
    model.active_mut().title = private.to_string();
    model.active_mut().can_go_back = true;
    model.set_loaded(second, true);
    assert!(model.bookmark_toggle(private, private));
    assert!(model.is_bookmarked(canonical));
    model.prefs.ad_block_enabled = true;
    model.prefs.ad_block_exceptions = vec![
        "EXAMPLE.Org.".into(),
        "example.org".into(),
        "user:pass@example.com".into(),
        "пример.рф".into(),
    ];
    model.select(first);
    model.save(&profile.0).unwrap();
    let bytes = fs::read_to_string(profile.0.join(SESSION_FILE)).unwrap();
    for secret in ["username", "secret", "generation", "can_go_back", "loaded"] {
        assert!(!bytes.contains(secret));
    }
    let mut restored = Model::load(&profile.0);
    assert_eq!(restored.tabs.len(), 2);
    assert_eq!(restored.tabs[0].url, START_URL);
    assert_eq!(restored.tabs[1].url, canonical);
    assert_eq!(restored.tabs[1].title, canonical);
    assert_eq!(restored.active().url, START_URL);
    assert!(
        restored
            .tabs
            .iter()
            .all(|t| !t.loaded && !t.can_go_back && !t.can_go_forward)
    );
    assert!(restored.prefs.ad_block_enabled);
    assert_eq!(
        restored.prefs.ad_block_exceptions,
        ["example.org", "xn--e1afmkfd.xn--p1ai"]
    );
    assert!(!restored.bookmark_toggle(canonical, "Some title"));
    assert!(restored.bookmarks.is_empty());
}

#[test]
fn strips_named_credentials_without_reencoding_normal_url_components() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    let private = "https://person:pass@example.org/a?q=hello%20world&%61ccess_token=private&n=1#id_token=private&section=3";
    let public = "https://example.org/a?q=hello%20world&n=1#section=3";
    model.new_tab(private);
    model.active_mut().title = format!("Page: {private}");
    assert!(model.bookmark_toggle(private, private));
    model.save(&profile.0).unwrap();
    let restored = Model::load(&profile.0);
    assert_eq!(restored.active().url, public);
    assert_eq!(restored.active().title, format!("Page: {public}"));
    assert_eq!(restored.bookmarks[0].url, public);
    let bytes = fs::read_to_string(profile.0.join(SESSION_FILE)).unwrap();
    assert!(!bytes.contains("private"));
    assert!(!bytes.contains("person:pass"));
    assert!(!bytes.contains("access_token"));
}

#[test]
fn valid_backup_survives_corrupt_primary_and_load_is_read_only() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    model.new_tab("https://example.org/");
    model.save(&profile.0).unwrap();
    model.new_tab("https://example.com/");
    model.save(&profile.0).unwrap();
    let backup = fs::read(profile.0.join(BACKUP_FILE)).unwrap();
    fs::write(profile.0.join(SESSION_FILE), b"corrupt").unwrap();
    let restored = Model::load(&profile.0);
    assert_eq!(restored.tabs.len(), 2);
    assert_eq!(restored.active().url, "https://example.org/");
    assert_eq!(fs::read(profile.0.join(SESSION_FILE)).unwrap(), b"corrupt");
    restored.save(&profile.0).unwrap();
    assert_eq!(fs::read(profile.0.join(BACKUP_FILE)).unwrap(), backup);
    assert_eq!(Model::load(&profile.0).tabs.len(), 2);
}

#[test]
fn corrupt_or_unknown_session_defaults_without_rewrite() {
    let profile = TempProfile::new();
    let raw = br#"{"version":99,"tabs":[{"url":"https://example.org/"}],"active":0}"#;
    fs::write(profile.0.join(SESSION_FILE), raw).unwrap();
    let model = Model::load(&profile.0);
    assert_eq!(model.active().url, START_URL);
    assert_eq!(fs::read(profile.0.join(SESSION_FILE)).unwrap(), raw);
}

#[test]
fn rejects_invalid_urls_and_restricts_bounds() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    assert!(!model.bookmark_toggle("javascript:alert(1)", "bad"));
    assert!(!model.bookmark_toggle(BLANK_URL, "blank"));
    for _ in 0..MAX_TABS + 10 {
        model.new_tab(BLANK_URL);
    }
    assert_eq!(model.tabs.len(), MAX_TABS);
    let id = model.active_id();
    for _ in 0..MAX_CLOSED + 2 {
        model.close(model.active_id());
    }
    assert!(model.tab(id).is_none());
    for _ in 0..MAX_CLOSED {
        assert!(model.reopen().is_some());
    }
    assert_eq!(model.reopen(), None);
    model.active_mut().url = "javascript:alert(1)".to_string();
    model.save(&profile.0).unwrap();
    assert!(
        Model::load(&profile.0)
            .tabs
            .iter()
            .all(|t| t.url != "javascript:alert(1)")
    );
}

#[test]
fn preferences_are_bounded_and_invalid_schema_recovers() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    model.prefs.ad_block_exceptions = (0..MAX_EXCEPTIONS + 50)
        .map(|i| format!("site{i}.example"))
        .collect();
    model.save(&profile.0).unwrap();
    assert_eq!(
        Model::load(&profile.0).prefs.ad_block_exceptions.len(),
        MAX_EXCEPTIONS
    );
    fs::write(profile.0.join(SESSION_FILE), br#"{"version":1,"tabs":[{"url":"https://example.org/"}],"active":0,"prefs":{"ad_block_exceptions":123}}"#).unwrap();
    let recovered = Model::load(&profile.0);
    assert_eq!(recovered.active().url, "https://example.org/");
    assert_eq!(recovered.prefs, Preferences::default());
}

#[test]
fn malformed_optional_records_do_not_discard_valid_session() {
    let profile = TempProfile::new();
    let raw = br#"{
        "version":1,"tabs":[{"url":"https://one.example/","title":"One"},
          {"url":"javascript:bad"},{"url":"https://two.example/","title":17}],
        "active":1,
        "bookmarks":[false,{"url":"https://one.example/","title":"One"},
         {"url":"https://one.example/","title":"Duplicate"},{"url":"https://two.example/","title":9}],
        "prefs":{"ad_block_enabled":true,"ad_block_exceptions":[7,"EXAMPLE.org.","example.org"]}
    }"#;
    fs::write(profile.0.join(SESSION_FILE), raw).unwrap();
    let restored = Model::load(&profile.0);
    assert_eq!(
        restored
            .tabs
            .iter()
            .map(|t| t.url.as_str())
            .collect::<Vec<_>>(),
        ["https://one.example/", "https://two.example/"]
    );
    assert_eq!(restored.active().url, "https://one.example/"); // nearest previous on tie
    assert_eq!(restored.tabs[1].title, "");
    assert_eq!(restored.bookmarks.len(), 2);
    assert_eq!(restored.bookmarks[1].title, "");
    assert!(restored.prefs.ad_block_enabled);
    assert_eq!(restored.prefs.ad_block_exceptions, ["example.org"]);
    assert_eq!(fs::read(profile.0.join(SESSION_FILE)).unwrap(), raw);
    restored.save(&profile.0).unwrap();
    assert_eq!(Model::load(&profile.0).tabs.len(), 2);
}

#[test]
fn repeated_identical_save_keeps_distinct_checkpoint() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    model.new_tab("https://one.example/");
    model.save(&profile.0).unwrap();
    model.new_tab("https://two.example/");
    model.save(&profile.0).unwrap();
    let checkpoint = fs::read(profile.0.join(BACKUP_FILE)).unwrap();
    let primary = fs::read(profile.0.join(SESSION_FILE)).unwrap();
    assert_ne!(checkpoint, primary);
    for _ in 0..10 {
        model.save(&profile.0).unwrap();
    }
    assert_eq!(fs::read(profile.0.join(BACKUP_FILE)).unwrap(), checkpoint);
    assert_eq!(fs::read(profile.0.join(SESSION_FILE)).unwrap(), primary);
    fs::write(profile.0.join(SESSION_FILE), b"corrupt").unwrap();
    assert_eq!(Model::load(&profile.0).active().url, "https://one.example/");
}

#[test]
fn repeated_close_reopen_then_restart_restores_order_but_not_fake_history() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    let one = model.new_tab("https://one.example/");
    let mut two = model.new_tab("https://two.example/");
    model.active_mut().title = "Two".into();
    model.bookmark_toggle("https://one.example/", "One");
    model.prefs.ad_block_enabled = true;
    for _ in 0..40 {
        model.set_loaded(two, true);
        model.active_mut().can_go_back = true;
        assert!(model.close(two));
        let reopened = model.reopen().unwrap();
        assert_ne!(reopened, two);
        assert!(model.tab(two).is_none());
        assert!(!model.active().loaded && !model.active().can_go_back);
        two = reopened;
    }
    model.select(one);
    model.save(&profile.0).unwrap();
    let mut restored = Model::load(&profile.0);
    assert_eq!(
        restored
            .tabs
            .iter()
            .map(|t| t.url.as_str())
            .collect::<Vec<_>>(),
        [START_URL, "https://one.example/", "https://two.example/"]
    );
    assert_eq!(restored.active().url, "https://one.example/");
    assert!(
        restored
            .tabs
            .iter()
            .all(|t| !t.loaded && !t.can_go_back && !t.can_go_forward)
    );
    assert_eq!(restored.bookmarks[0].url, "https://one.example/");
    assert!(restored.prefs.ad_block_enabled);
    assert_eq!(restored.reopen(), None); // do not record closed browsing history on disk
}

#[test]
fn invalid_active_index_clamps_to_nearest_surviving_tab() {
    let profile = TempProfile::new();
    fs::write(profile.0.join(SESSION_FILE), br#"{"version":1,"tabs":[{"url":"https://one.example/"},{"url":"https://two.example/"},{"url":"bad"}],"active":999}"#).unwrap();
    assert_eq!(Model::load(&profile.0).active().url, "https://two.example/");
}

#[test]
fn last_tab_keeps_invariant_and_next_id() {
    let mut model = Model::default();
    let previous = model.active_id();
    assert!(model.close(previous));
    assert_eq!(model.active().url, BLANK_URL);
    assert_ne!(model.active_id(), previous);
    assert_eq!(model.tabs.len(), 1);
}

#[test]
fn history_is_opt_in_and_disabled_profile_creates_no_history_file() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    assert!(!model.prefs.history_enabled);
    assert!(!model.record_history("https://history-only.example/path", "No consent"));
    assert!(model.history().is_empty());
    model.save(&profile.0).unwrap();
    assert!(!profile.0.join(HISTORY_FILE).exists());
    let restored = Model::load(&profile.0);
    assert!(!restored.prefs.history_enabled);
    assert!(restored.history().is_empty());
}

#[test]
fn history_keeps_only_http_paths_and_distinct_recent_entries() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    assert!(model.set_history_enabled(true));
    for url in [
        "file:///C:/test.html",
        "about:blank",
        "javascript:alert(1)",
        "https://user:password@example.org/",
        "https:///path",
    ] {
        assert!(!model.record_history_at(url, "Secret", 1));
    }
    assert!(model.record_history_at("https://history-only.example/one", "First title", 2));
    assert!(model.record_history_at(
        "https://history-only.example/two?q=secret#token",
        "Sensitive search terms",
        3
    ));
    assert!(model.record_history_at("https://history-only.example/one", "Updated", 4));
    assert_eq!(model.history().len(), 2);
    assert_eq!(model.history()[0].url, "https://history-only.example/one");
    assert_eq!(model.history()[0].title, "Updated");
    assert_eq!(model.history()[0].visited_unix, 4);
    assert_eq!(model.history()[1].url, "https://history-only.example/two");
    assert_eq!(model.history()[1].title, "");
    assert!(!model.update_history_title("https://not-visited.example/", "Uncommitted"));
    assert!(!model.update_history_title(
        "https://history-only.example/two?q=secret#token",
        "Not persisted"
    ));
    model.save(&profile.0).unwrap();
    model.new_tab("https://example.com/");
    model.save(&profile.0).unwrap();
    let raw = fs::read_to_string(profile.0.join(HISTORY_FILE)).unwrap();
    for denied in ["secret", "token", "Sensitive", "password", "?q="] {
        assert!(!raw.contains(denied));
    }
    for name in [SESSION_FILE, BACKUP_FILE] {
        assert!(
            !fs::read_to_string(profile.0.join(name))
                .unwrap()
                .contains("history-only.example")
        );
    }
    let restored = Model::load(&profile.0);
    assert!(restored.prefs.history_enabled);
    assert_eq!(restored.history(), model.history());
}

#[test]
fn history_clear_removes_entries_and_only_app_owned_stale_temps() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    model.set_history_enabled(true);
    model.record_history_at("https://history-only.example/path", "Clear me", 10);
    model.save(&profile.0).unwrap();
    let stale = profile.0.join(".history.json.42.17.tmp");
    let unrelated = profile.0.join(".history.json.someone.17.tmp");
    let keep = profile.0.join("download.bin");
    fs::write(&stale, b"old app history").unwrap();
    fs::write(&unrelated, b"unowned").unwrap();
    fs::write(&keep, b"user file").unwrap();
    assert!(model.clear_history());
    model.save(&profile.0).unwrap();
    assert!(!stale.exists());
    assert_eq!(fs::read(&unrelated).unwrap(), b"unowned");
    assert_eq!(fs::read(&keep).unwrap(), b"user file");
    let restored = Model::load(&profile.0);
    assert!(restored.prefs.history_enabled);
    assert!(restored.history().is_empty());
    assert!(
        !fs::read_to_string(profile.0.join(HISTORY_FILE))
            .unwrap()
            .contains("history-only.example")
    );
}

#[test]
fn durable_disable_tombstone_wins_over_pre_disable_session_after_crash() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    model.set_history_enabled(true);
    model.record_history_at("https://history-only.example/path", "Old", 10);
    model.save(&profile.0).unwrap();
    let before_disable = fs::read(profile.0.join(SESSION_FILE)).unwrap();
    assert!(model.set_history_enabled(false));
    assert!(model.history().is_empty());
    // Model::save writes the history state first. Simulate process/power loss in
    // between by leaving the old primary session bytes in place.
    super::history::save_history(&profile.0, false, &[]).unwrap();
    assert_eq!(
        fs::read(profile.0.join(SESSION_FILE)).unwrap(),
        before_disable
    );
    let restored = Model::load(&profile.0);
    assert!(!restored.prefs.history_enabled);
    assert!(restored.history().is_empty());
    let raw = fs::read_to_string(profile.0.join(HISTORY_FILE)).unwrap();
    assert!(!raw.contains("history-only.example"));
    assert!(raw.contains("\"enabled\": false"));
}

#[test]
fn uncommitted_opt_in_and_backup_recovery_fail_closed() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    model.save(&profile.0).unwrap();
    model.set_history_enabled(true);
    model.record_history_at("https://history-only.example/path", "Opt-in", 10);
    // Crash during first consent save: history file written, old session still off.
    super::history::save_history(&profile.0, true, model.history()).unwrap();
    assert!(!Model::load(&profile.0).prefs.history_enabled);
    model.save(&profile.0).unwrap();
    model.new_tab("https://example.org/");
    model.save(&profile.0).unwrap(); // backup had valid previous enabled preference
    fs::write(profile.0.join(SESSION_FILE), b"corrupt").unwrap();
    let mut recovered = Model::load(&profile.0);
    assert!(!recovered.prefs.history_enabled);
    assert!(recovered.history().is_empty());
    recovered.save(&profile.0).unwrap();
    assert!(
        !fs::read_to_string(profile.0.join(HISTORY_FILE))
            .unwrap()
            .contains("history-only.example")
    );
    assert!(recovered.set_history_enabled(true));
    assert!(recovered.history().is_empty());
}

#[test]
fn history_corruption_does_not_restore_entries_or_opt_in() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    model.set_history_enabled(true);
    model.save(&profile.0).unwrap();
    fs::write(profile.0.join(HISTORY_FILE), b"corrupt").unwrap();
    let restored = Model::load(&profile.0);
    assert_eq!(restored.active().url, START_URL);
    assert!(!restored.prefs.history_enabled);
    assert!(restored.history().is_empty());
}

#[test]
fn clearing_history_reports_io_failure_before_session_change() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    model.save(&profile.0).unwrap();
    let primary = fs::read(profile.0.join(SESSION_FILE)).unwrap();
    // Invalid path deliberately created inside temporary test-owned profile only.
    fs::create_dir(profile.0.join(HISTORY_FILE)).unwrap();
    model.set_history_enabled(true);
    model.record_history_at("https://history-only.example/path", "Old", 10);
    model.clear_history();
    assert!(model.save(&profile.0).is_err());
    assert_eq!(fs::read(profile.0.join(SESSION_FILE)).unwrap(), primary);
    assert!(!Model::load(&profile.0).prefs.history_enabled);
}

#[test]
fn history_bound_retains_most_recent_500_distinct_paths() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    model.set_history_enabled(true);
    let count = super::history::MAX_HISTORY;
    for i in 0..(count + 17) {
        assert!(model.record_history_at(&format!("https://example.org/{i}"), "Page", i as u64));
    }
    assert_eq!(model.history().len(), count);
    assert_eq!(
        model.history().first().unwrap().visited_unix,
        (count + 16) as u64
    );
    assert_eq!(model.history().last().unwrap().visited_unix, 17);
    model.save(&profile.0).unwrap();
    assert_eq!(Model::load(&profile.0).history(), model.history());
}

#[test]
fn history_snapshot_cow_isolation_preserves_fifo_clear_semantics() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    model.set_history_enabled(true);
    model.record_history_at("https://history-only.example/one", "One", 1);
    let before = model.clone();
    // UI snapshot clone must not copy the history vector or its strings.
    assert!(std::sync::Arc::ptr_eq(&model.history, &before.history));
    model.record_history_at("https://history-only.example/two", "Two", 2);
    assert!(!std::sync::Arc::ptr_eq(&model.history, &before.history));
    assert_eq!(before.history().len(), 1);
    assert_eq!(model.history().len(), 2);
    let queued = model.clone();
    assert!(std::sync::Arc::ptr_eq(&model.history, &queued.history));
    assert!(model.update_history_title("https://history-only.example/two", "Changed"));
    assert_eq!(queued.history()[0].title, "Two");
    let latest = model.clone();
    assert!(model.clear_history());
    assert!(model.history().is_empty());
    assert_eq!(latest.history().len(), 2);
    // Ordered writer: queued older snapshots are committed first, clear last.
    before.save(&profile.0).unwrap();
    queued.save(&profile.0).unwrap();
    latest.save(&profile.0).unwrap();
    model.save(&profile.0).unwrap();
    assert!(Model::load(&profile.0).history().is_empty());
}

#[test]
fn update_startup_opt_in_defaults_false_persists_and_fails_closed_on_backup() {
    let profile = TempProfile::new();
    let mut model = Model::default();
    assert!(!model.prefs.check_updates_on_start);
    model.save(&profile.0).unwrap();
    assert!(!Model::load(&profile.0).prefs.check_updates_on_start);
    model.prefs.check_updates_on_start = true;
    model.save(&profile.0).unwrap();
    assert!(Model::load(&profile.0).prefs.check_updates_on_start);
    // A durable disable leaves an older true setting in the ordinary session
    // backup. Corrupting the newer primary must not restore network consent.
    model.prefs.check_updates_on_start = false;
    model.save(&profile.0).unwrap();
    assert!(!Model::load(&profile.0).prefs.check_updates_on_start);
    let backup = fs::read_to_string(profile.0.join(BACKUP_FILE)).unwrap();
    assert!(backup.contains("\"check_updates_on_start\": true"));
    fs::write(profile.0.join(SESSION_FILE), b"corrupt").unwrap();
    assert!(!Model::load(&profile.0).prefs.check_updates_on_start);
    fs::write(profile.0.join(SESSION_FILE), br#"{"version":1,"tabs":[{"url":"https://example.org/"}],"active":0,"prefs":{"check_updates_on_start":"yes"}}"#).unwrap();
    assert!(!Model::load(&profile.0).prefs.check_updates_on_start);
}

#[test]
fn legacy_file_tabs_and_bookmarks_do_not_restore_or_delete_files() {
    let profile = TempProfile::new();
    let marker = profile.0.join("local-marker.txt");
    fs::write(&marker, b"owned inert test file").unwrap();
    // Simulate legacy profile records; Model::load must never visit them or
    // rewrite/delete the file or saved session as a side effect of reading.
    let raw = br#"{
        "version":1,"active":1,
        "tabs":[{"url":"https://example.invalid/one"},
                {"url":"file:///C:/chromerust-fixture/marker.txt"},
                {"url":"file://fixture.invalid/share/marker.txt"}],
        "bookmarks":[{"url":"file:///C:/chromerust-fixture/marker.txt"},
                     {"url":"https://example.invalid/one"}]
    }"#;
    fs::write(profile.0.join(SESSION_FILE), raw).unwrap();
    let mut model = Model::load(&profile.0);
    assert_eq!(model.tabs.len(), 1);
    assert_eq!(model.active().url, "https://example.invalid/one");
    assert_eq!(model.bookmarks.len(), 1);
    assert_eq!(model.bookmarks[0].url, "https://example.invalid/one");
    assert!(!model.bookmark_toggle("file:///C:/chromerust-fixture/marker.txt", "blocked"));
    assert_eq!(fs::read(profile.0.join(SESSION_FILE)).unwrap(), raw);
    assert_eq!(fs::read(marker).unwrap(), b"owned inert test file");
}

#[test]
fn background_tab_is_lazy_and_does_not_change_active() {
    let mut model = Model::default();
    let active = model.active_id();
    let background = model
        .new_background_tab("https://example.test/background")
        .unwrap();
    assert_ne!(background, active);
    assert_eq!(model.active_id(), active);
    assert_eq!(
        model.tab(background).unwrap().url,
        "https://example.test/background"
    );
    assert!(!model.tab(background).unwrap().loaded);
    assert!(model.select(background));
    assert_eq!(model.active_id(), background);
    while model.tabs.len() < MAX_TABS {
        model.new_background_tab(BLANK_URL).unwrap();
    }
    assert!(model.new_background_tab(BLANK_URL).is_none());
    assert_eq!(model.active_id(), background);
}

#[test]
fn bookmark_result_distinguishes_invalid_capacity_and_removal() {
    let mut model = Model::default();
    assert_eq!(
        model.bookmark_change(BLANK_URL, "blank"),
        BookmarkChange::InvalidAddress
    );
    assert_eq!(
        model.bookmark_change("https://example.test/one", "One"),
        BookmarkChange::Added
    );
    assert_eq!(
        model.bookmark_change("https://example.test/one", "One"),
        BookmarkChange::Removed
    );
    for i in 0..MAX_BOOKMARKS {
        model.bookmarks.push(Bookmark {
            url: format!("https://example.test/{i}"),
            title: i.to_string(),
        });
    }
    assert_eq!(
        model.bookmark_change("https://example.test/new", "New"),
        BookmarkChange::AtCapacity
    );
    assert_eq!(model.bookmarks.len(), MAX_BOOKMARKS);
    assert_eq!(
        model.bookmark_change("https://example.test/0", "Zero"),
        BookmarkChange::Removed
    );
    assert_eq!(model.bookmarks.len(), MAX_BOOKMARKS - 1);
}

#[test]
fn opaque_engine_page_cannot_inherit_or_persist_previous_site_identity() {
    let mut model = Model::default();
    let id = model.active_id();
    assert!(model.apply_source(id, "https://example.test/one"));
    model.active_mut().title = "Old site title".into();
    assert!(model.apply_source(id, "data:text/html,neutral-fixture"));
    assert_eq!(model.active().url, BLANK_URL);
    assert_eq!(
        model.active().transient_address,
        Some("data: [временная страница]")
    );
    assert_eq!(model.active().title, NEW_TAB_TITLE);
    assert!(crate::navigation::host_of(&model.active().url).is_none());
    assert!(!model.is_bookmarked(&model.active().url));
    let profile = TempProfile::new();
    model.save(&profile.0).unwrap();
    let saved = std::fs::read_to_string(profile.0.join(SESSION_FILE)).unwrap();
    assert!(!saved.contains("neutral-fixture") && !saved.contains("example.test/one"));
    // Defense in depth: a late renderer title cannot persist through save,
    // disposal or recent-tab recovery while the document remains transient.
    model.active_mut().title = "opaque-fixture-marker".into();
    model.save(&profile.0).unwrap();
    let saved = std::fs::read_to_string(profile.0.join(SESSION_FILE)).unwrap();
    assert!(!saved.contains("opaque-fixture-marker"));
    let mut copy = model.clone();
    assert!(copy.close(id));
    let reopened = copy.reopen().unwrap();
    assert_eq!(copy.tab(reopened).unwrap().title, NEW_TAB_TITLE);
    assert!(model.set_loaded(id, false));
    assert_eq!(model.active().title, NEW_TAB_TITLE);
    assert!(model.apply_source(id, "https://example.test/two"));
    assert_eq!(model.active().transient_address, None);
    assert_eq!(model.active().url, "https://example.test/two");
}

#[test]
fn new_prefs_roundtrip_and_legacy_migration() {
    let profile = TempProfile::new();
    fs::write(profile.0.join(SESSION_FILE), r#"{"version":1,"tabs":[{"url":"about:blank"},{"url":"https://example.org/"}],"active":1,"bookmarks":[],"prefs":{"ad_block_enabled":true,"check_updates_on_start":true}}"#).unwrap();
    let mut m = Model::load(&profile.0);
    assert_eq!(m.prefs.theme, ThemePalette::default());
    assert_eq!(m.prefs.search_provider, SearchProvider::Yandex);
    assert_eq!(m.active().url, "https://example.org/");
    assert!(m.prefs.ad_block_enabled && m.prefs.check_updates_on_start);
    m.prefs.search_provider =
        SearchProvider::custom("https://example.org/search?q={query}&lang=ru").unwrap();
    m.prefs.theme = ThemePalette::light();
    m.save(&profile.0).unwrap();
    let restored = Model::load(&profile.0);
    assert_eq!(m.prefs, restored.prefs);
    assert_eq!(restored.tabs[0].url, BLANK_URL);
    assert_eq!(restored.active().url, "https://example.org/");
    // Record-level recovery: malformed new fields do not lose any valid tab
    // or existing option, and export never includes other preference fields.
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(profile.0.join(SESSION_FILE)).unwrap()).unwrap();
    value["prefs"]["search_provider"] = serde_json::json!({"custom":"file:///private?q={query}"});
    value["prefs"]["theme"]["colors"]["text"] = serde_json::json!("transparent");
    fs::write(
        profile.0.join(SESSION_FILE),
        serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();
    let repaired = Model::load(&profile.0);
    assert_eq!(repaired.prefs.search_provider, SearchProvider::Yandex);
    assert_eq!(repaired.prefs.theme, ThemePalette::default());
    assert!(repaired.prefs.ad_block_enabled && repaired.prefs.check_updates_on_start);
    assert_eq!(repaired.active().url, "https://example.org/");
    assert_eq!(repaired.tabs.len(), 2);
}
#[test]
fn standalone_theme_import_changes_only_appearance_on_success() {
    let mut p = Preferences {
        search_provider: SearchProvider::Google,
        ad_block_enabled: true,
        history_enabled: true,
        ad_block_exceptions: vec!["example.org".into()],
        check_updates_on_start: true,
        ..Preferences::default()
    };
    let before = p.clone();
    for invalid in [b"{}".as_slice(), b"{\"version\":1,\"history\":[]}"] {
        assert!(p.import_theme_json(invalid).is_err());
        assert_eq!(p, before);
    }
    let out = ThemePalette::light().export_json();
    let json = String::from_utf8_lossy(&out);
    for field in [
        "search_provider",
        "example.org",
        "history",
        "bookmarks",
        "cookie",
        "profile",
        "session",
        "ad_block",
    ] {
        assert!(!json.contains(field));
    }
    p.import_theme_json(&out).unwrap();
    assert_eq!(
        p,
        Preferences {
            theme: ThemePalette::light(),
            ..before
        }
    );
}
