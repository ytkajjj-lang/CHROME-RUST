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
