//! Own temp directories only. The gate delays the real Model::save path and
//! has a finite timeout, so accidentally blocking the caller fails, not hangs.
use super::*;
use crate::model::{HISTORY_FILE, SESSION_FILE};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const MAX_WAIT: Duration = Duration::from_secs(8);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("chrome-rust-writer-{}-{n}", std::process::id()));
            match fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => panic!("{e}"),
            }
        }
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

type State = (bool, usize, bool);
fn state(model: &Model) -> State {
    (
        model.prefs.history_enabled,
        model.history().len(),
        model.prefs.check_updates_on_start,
    )
}
fn seed(dir: &Path) -> Model {
    let mut m = Model::default();
    m.set_history_enabled(true);
    assert!(m.record_history("https://example.test/temporary", ""));
    m.save(dir).unwrap();
    m
}
struct Gate {
    writer: Writer,
    started: Receiver<()>,
    release: SyncSender<()>,
    checkpoints: Receiver<State>,
}
fn gated(dir: &Path) -> Gate {
    let path = dir.to_owned();
    let (permit, gate) = mpsc::sync_channel(1);
    let (ready, entered) = mpsc::channel();
    let (stored, states) = mpsc::channel();
    let mut first = true;
    let writer = Writer::spawn(move |m| {
        if first {
            first = false;
            ready.send(()).unwrap();
            gate.recv_timeout(MAX_WAIT).map_err(|e| {
                io::Error::other(format!(
                    "caller did not advance while disk was delayed: {e}"
                ))
            })?;
        }
        m.save(&path)?;
        stored.send(state(&Model::load(&path))).unwrap();
        Ok(())
    })
    .unwrap();
    Gate {
        writer,
        started: entered,
        release: permit,
        checkpoints: states,
    }
}
fn receipt(w: &mut Writer) -> Receipt {
    let deadline = Instant::now() + MAX_WAIT;
    loop {
        if let Some(done) = w.poll() {
            return done;
        }
        assert!(Instant::now() < deadline, "missing worker acknowledgement");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn gated_disk_does_not_block_caller_or_publish_success_or_reorder_consent() {
    let t = Temp::new();
    let mut live = seed(&t.0);
    let mut g = gated(&t.0);
    assert_eq!(g.writer.offer(&live), Ok(true));
    g.started.recv_timeout(MAX_WAIT).unwrap(); // real worker now held at the disk boundary

    g.writer.change(&mut live, Change::ClearHistory).unwrap();
    g.writer
        .change(&mut live, Change::StartupCheck(true))
        .unwrap();
    g.writer
        .change(&mut live, Change::Recording(false))
        .unwrap();
    // Exactly four unacknowledged snapshots, including the executing autosave.
    assert!(
        g.writer
            .change(&mut live, Change::StartupCheck(false))
            .is_err()
    );
    assert_eq!(state(&live), (false, 0, true)); // rejected change did not mutate the preference
    live.new_tab("https://example.test/after-snapshot");
    for _ in 0..64 {
        // Production caller paths stay live even with the queue full. Do not
        // mistake this controlled caller-loop check for a CEF frame benchmark.
        assert!(g.writer.poll().is_none());
        assert_eq!(g.writer.offer(&live), Ok(false));
    }
    assert_eq!(state(&Model::load(&t.0)), (true, 1, false));
    assert!(g.checkpoints.try_recv().is_err());
    g.release.send(()).unwrap();

    // Each observed disk checkpoint is read before the next write on the one
    // worker. The superseded clear report doesn't contradict the later disable.
    for expected in [
        (true, 1, false),
        (true, 0, false),
        (true, 0, true),
        (false, 0, true),
    ] {
        assert_eq!(g.checkpoints.recv_timeout(MAX_WAIT).unwrap(), expected);
    }
    for expected in [Change::StartupCheck(true), Change::Recording(false)] {
        let done = receipt(&mut g.writer);
        assert_eq!(
            done.changes.into_iter().flatten().collect::<Vec<_>>(),
            [expected]
        );
        done.result.unwrap();
    }
    assert!(g.writer.poll().is_none());
    assert_ne!(Model::load(&t.0).active().url, live.active().url);
    assert_eq!(g.writer.offer(&live), Ok(true));
    assert!(receipt(&mut g.writer).result.is_ok());
    assert_eq!(Model::load(&t.0).active().url, live.active().url);
    g.writer.finish(&live).unwrap();
}

#[test]
fn wrong_duplicate_or_superseded_ack_never_confirms_new_request() {
    let t = Temp::new();
    let mut live = Model::default();
    let mut g = gated(&t.0);
    g.writer
        .change(&mut live, Change::StartupCheck(true))
        .unwrap();
    g.started.recv_timeout(MAX_WAIT).unwrap();
    g.writer
        .change(&mut live, Change::StartupCheck(false))
        .unwrap();
    let first = g.writer.pending[0];
    let latest = g.writer.pending[1];
    assert!(g.writer.startup_unconfirmed());
    assert!(g.writer.acknowledge(Report(latest, Ok(()))).is_none());
    assert!(g.writer.acknowledge(Report(first - 1, Ok(()))).is_none());
    assert_eq!(g.writer.pending.len(), 2);
    g.release.send(()).unwrap();
    let done = receipt(&mut g.writer);
    assert_eq!(done.changes, [None, Some(Change::StartupCheck(false))]);
    assert!(!g.writer.startup_unconfirmed());
    done.result.unwrap();
    assert!(
        g.writer
            .acknowledge(Report(first, Err("stale".into())))
            .is_none()
    );
    assert!(!Model::load(&t.0).prefs.check_updates_on_start);
    g.writer.finish(&live).unwrap();
}

#[test]
fn io_failure_is_not_success_and_last_completed_session_survives() {
    let t = Temp::new();
    let mut live = Model::default();
    live.new_tab("https://example.test/last-confirmed");
    live.save(&t.0).unwrap();
    let original = fs::read(t.0.join(SESSION_FILE)).unwrap();
    // An ordinary test-owned directory where Model::save requires a file.
    // Fails through the production save_history implementation on Windows/Unix.
    fs::create_dir(t.0.join(HISTORY_FILE)).unwrap();
    let mut w = Writer::new(t.0.clone()).unwrap();
    w.change(&mut live, Change::Recording(true)).unwrap();
    w.change(&mut live, Change::StartupCheck(true)).unwrap();
    let done = receipt(&mut w);
    assert!(w.pending.is_empty()); // only the last queued failure is actionable
    assert!(w.startup_unconfirmed());
    assert_eq!(done.changes, [None; 2]);
    assert!(done.result.is_err());
    assert_eq!(fs::read(t.0.join(SESSION_FILE)).unwrap(), original);
    assert!(!Model::load(&t.0).prefs.history_enabled);
    assert!(live.prefs.history_enabled); // desired live value, not a durable success
    fs::remove_dir(t.0.join(HISTORY_FILE)).unwrap();
    // A real normal autosave retry must publish the original explicit change
    // only now; an earlier error never becomes an implicit saved state.
    assert_eq!(w.offer(&live), Ok(true));
    let retried = receipt(&mut w);
    retried.result.unwrap();
    assert_eq!(
        retried.changes,
        [
            Some(Change::Recording(true)),
            Some(Change::StartupCheck(true))
        ]
    );
    assert!(!w.startup_unconfirmed());
    w.finish(&live).unwrap();
    assert!(Model::load(&t.0).prefs.history_enabled);
}

#[test]
fn normal_close_drains_queued_changes_then_writes_latest_live_snapshot() {
    let t = Temp::new();
    let mut live = seed(&t.0);
    let mut g = gated(&t.0);
    assert_eq!(g.writer.offer(&live), Ok(true));
    g.started.recv_timeout(MAX_WAIT).unwrap();
    g.writer.change(&mut live, Change::ClearHistory).unwrap();
    g.writer
        .change(&mut live, Change::Recording(false))
        .unwrap();
    live.new_tab("https://example.test/last-navigation");
    // No poll/autosave after the queued changes: shutdown owns the final flush.
    let Gate {
        mut writer,
        release,
        checkpoints,
        ..
    } = g;
    let closed = thread::spawn(move || writer.finish(&live));
    release.send(()).unwrap();
    closed.join().unwrap().unwrap();
    assert_eq!(
        checkpoints.iter().collect::<Vec<_>>(),
        [
            (true, 1, false),
            (true, 0, false),
            (false, 0, false),
            (false, 0, false)
        ]
    );
    let restored = Model::load(&t.0);
    assert_eq!(
        restored.active().url,
        "https://example.test/last-navigation"
    );
    assert_eq!(state(&restored), (false, 0, false));
}

#[test]
fn normal_close_reports_a_failed_final_save_even_after_previous_success() {
    let t = Temp::new();
    let live = Model::default();
    let mut w = Writer::new(t.0.clone()).unwrap();
    assert_eq!(w.offer(&live), Ok(true));
    receipt(&mut w).result.unwrap();
    let original = fs::read(t.0.join(SESSION_FILE)).unwrap();
    fs::create_dir(t.0.join(HISTORY_FILE)).unwrap();
    assert!(w.finish(&live).is_err());
    assert_eq!(fs::read(t.0.join(SESSION_FILE)).unwrap(), original);
}
