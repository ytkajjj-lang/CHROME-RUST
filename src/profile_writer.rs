//! Single-writer profile FIFO. Running UI paths only offer and poll; the final
//! ordered flush may wait, after all browser views have closed. No clock-based
//! "success", process-wide test knobs, or production worker injection points.
use crate::model::Model;
use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::thread::{self, JoinHandle};

// Includes queued, executing AND not-yet-consumed acknowledgements. Autosave
// takes one idle slot at most, leaving room for explicit changes on slow disks.
const CAPACITY: usize = 4;
const UNAVAILABLE: &str = "Хранилище профиля недоступно.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Recording(bool),
    ClearHistory,
    StartupCheck(bool),
}
impl Change {
    fn apply(self, model: &mut Model) {
        match self {
            Self::Recording(on) => {
                model.set_history_enabled(on);
            }
            Self::ClearHistory => {
                model.clear_history();
            }
            Self::StartupCheck(on) => model.prefs.check_updates_on_start = on,
        }
    }

    pub(crate) fn history(self) -> bool {
        !matches!(self, Self::StartupCheck(_))
    }
}

type SaveResult = Result<(), String>;
type Ticket = u64;
struct Request(Ticket, Model);
struct Report(Ticket, SaveResult);

pub(crate) struct Receipt {
    pub(crate) changes: [Option<Change>; 2],
    pub(crate) result: SaveResult,
}
pub(crate) struct Writer {
    sender: Option<SyncSender<Request>>,
    reports: Receiver<Report>,
    join: Option<JoinHandle<()>>,
    pending: VecDeque<Ticket>,
    // Latest unconfirmed wish per independent class, retained over disk errors
    // until this exact or a later full snapshot actually succeeds.
    intents: [Option<(Ticket, Change)>; 2],
    next: Ticket,
}
impl Writer {
    pub(crate) fn new(profile: PathBuf) -> io::Result<Self> {
        Self::spawn(move |model| model.save(&profile))
    }
    fn spawn(mut write: impl FnMut(&Model) -> io::Result<()> + Send + 'static) -> io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel::<Request>(CAPACITY);
        // No worker ever waits for the UI to read acknowledgements, including
        // during shutdown. At most CAPACITY normal reports + one final report.
        let (tx, reports) = mpsc::channel();
        let join = thread::Builder::new()
            .name("chrome-rust-profile".into())
            .spawn(move || {
                while let Ok(Request(id, model)) = receiver.recv() {
                    let result = write(&model).map_err(|e| e.to_string());
                    if tx.send(Report(id, result)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            sender: Some(sender),
            reports,
            join: Some(join),
            pending: VecDeque::with_capacity(CAPACITY),
            intents: [None; 2],
            next: 1,
        })
    }

    fn enqueue(&mut self, snapshot: Model, change: Option<Change>) -> Result<(), &'static str> {
        let id = self.next;
        let next = id.checked_add(1).ok_or(UNAVAILABLE)?;
        self.sender
            .as_ref()
            .ok_or(UNAVAILABLE)?
            .try_send(Request(id, snapshot))
            .map_err(|e| match e {
                TrySendError::Full(_) => "Очередь сохранения занята.",
                TrySendError::Disconnected(_) => UNAVAILABLE,
            })?;
        self.next = next;
        self.pending.push_back(id);
        if let Some(change) = change {
            self.intents[usize::from(!change.history())] = Some((id, change));
        }
        Ok(())
    }

    pub(crate) fn offer(&mut self, model: &Model) -> Result<bool, &'static str> {
        if !self.pending.is_empty() {
            return Ok(false);
        }
        self.enqueue(model.clone(), None)?;
        Ok(true)
    }

    /// The caller already obtained user consent. Refuse before changing live
    /// state when full; do not retry an unaccepted action behind the user's back.
    pub(crate) fn change(&mut self, model: &mut Model, change: Change) -> Result<(), &'static str> {
        if self.pending.len() >= CAPACITY {
            return Err("Очередь сохранения занята. Изменение не применено; повторите позже.");
        }
        let mut snapshot = model.clone();
        change.apply(&mut snapshot);
        self.enqueue(snapshot, Some(change))?;
        change.apply(model);
        Ok(())
    }

    fn acknowledge(&mut self, Report(id, result): Report) -> Option<Receipt> {
        if self.pending.front() != Some(&id) {
            return None;
        } // duplicate, stale or not ours
        self.pending.pop_front();
        let mut changes = [None; 2];
        if result.is_ok() {
            for (notice, intent) in changes.iter_mut().zip(&mut self.intents) {
                if intent.is_some_and(|(requested, _)| requested <= id) {
                    *notice = intent.take().map(|(_, change)| change);
                }
            }
        }
        // Later queued snapshots already retry the complete profile. Do not
        // publish transient errors or obsolete success, or clear a newer wish.
        if changes == [None; 2] && !self.pending.is_empty() {
            return None;
        }
        Some(Receipt { changes, result })
    }
    pub(crate) fn startup_unconfirmed(&self) -> bool {
        self.intents[1].is_some()
    }
    pub(crate) fn poll(&mut self) -> Option<Receipt> {
        loop {
            let report = match self.reports.try_recv() {
                Ok(report) => report,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    Report(*self.pending.front()?, Err(UNAVAILABLE.into()))
                }
            };
            if let Some(done) = self.acknowledge(report) {
                return Some(done);
            }
        }
    }

    pub(crate) fn finish(&mut self, model: &Model) -> SaveResult {
        let sender = self.sender.take().ok_or(UNAVAILABLE)?;
        let final_id = self.next;
        let sent = sender.send(Request(final_id, model.clone())).is_ok();
        drop(sender);
        let joined = self.join.take().is_some_and(|t| t.join().is_ok());
        // Final snapshot includes ALL accepted changes and subsequent navigation.
        // Old failures cannot masquerade as the final result (or vice versa).
        self.pending.clear();
        if sent && joined {
            for Report(id, result) in self.reports.try_iter() {
                if id == final_id {
                    return result;
                }
            }
        }
        Err(UNAVAILABLE.into())
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        // Also keep the profile lock over worker lifetime on failed App::new.
        drop(self.sender.take());
        if let Some(worker) = self.join.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests;
