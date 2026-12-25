//! Native CEF handler and app-facing download manager; browser transfers the bytes.
use super::{
    boundary::{completed_owned_folder, potentially_executable},
    model::{
        Action, CleanupRetry, MaintenanceGate, Pending, Speed, State, can_admit_download,
        evict_excess,
    },
    paths::{clean_empty_reservation, reserve, safe_filename},
    registry::LocalRegistry,
};
use crate::app_types::DownloadView;
use cef::*;
use std::{cell::RefCell, ffi::OsStr, path::PathBuf, rc::Rc as Shared, time::Instant};

const MAX_COMPLETED: usize = 200;

struct Item {
    id: u64,
    tab: u64,
    cef_id: u32,
    selected: Option<PathBuf>,
    actual: Option<PathBuf>,
    label: String,
    callback: Option<DownloadItemCallback>,
    state: State,
    received: u64,
    total: Option<u64>,
    speed: Speed,
    pending: Option<Pending>,
    unconfirmed: bool,
    cleanup: CleanupRetry,
}
impl Item {
    fn active(&self) -> bool {
        self.state.active() || self.pending.is_some_and(|p| p.action == Action::Resume)
    }
    fn view(&self) -> DownloadView {
        let mut detail = format!("{} · {}", self.state.label(), size(self.received));
        if let Some(total) = self.total {
            detail.push_str(&format!(" / {}", size(total)));
        }
        if self.state == State::Running {
            detail.push_str(&format!(
                " · {}/с",
                size(self.speed.bytes_per_second.max(0.0) as u64)
            ));
            if let Some(seconds) = self.speed.eta(self.received, self.total) {
                detail.push_str(&format!(
                    " · {:02}:{:02}:{:02}",
                    seconds / 3600,
                    seconds / 60 % 60,
                    seconds % 60
                ));
            }
        }
        if potentially_executable(OsStr::new(&self.label)) {
            detail.push_str(" · потенциально исполняемый файл/ярлык: браузер не запускает");
        }
        let ready = self.actual.is_some() && self.callback.is_some();
        let can_resume = ready
            && self.pending.is_none()
            && matches!(self.state, State::Paused | State::Interrupted);
        if let Some(pending) = self.pending {
            detail.push_str(" · ");
            detail.push_str(pending.label());
        } else if self.unconfirmed {
            detail.push_str(" · команда не подтверждена движком");
        }
        if self.state == State::Interrupted && can_resume {
            detail.push_str(" · можно попробовать продолжить");
        }
        DownloadView {
            id: self.id,
            label: self.label.clone(),
            detail,
            // The existing UI uses this field only to enable the Folder action.
            // Never hand the UI a potentially executable file. Full filesystem
            // validation runs at the explicit click rather than every panel tick.
            path: if self.state == State::Complete && self.selected == self.actual {
                self.selected
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                String::new()
            },
            active: self.active(),
            can_pause: ready && self.pending.is_none() && self.state == State::Running,
            can_resume,
            can_cancel: self.callback.is_some()
                && self.state.active()
                && !self.pending.is_some_and(|p| p.action == Action::Cancel),
        }
    }
}

fn size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} Б");
    }
    let units = ["КиБ", "МиБ", "ГиБ", "ТиБ"];
    let mut value = bytes as f64 / 1024.0;
    let mut i = 0;
    while value >= 1024.0 && i < units.len() - 1 {
        i += 1;
        value /= 1024.0;
    }
    format!("{value:.1} {}", units[i])
}

struct Inner {
    next_id: u64,
    directory: Option<PathBuf>,
    items: Vec<Item>,
    gate: MaintenanceGate,
    notice: Option<&'static str>,
}

thread_local! {
    static MANAGERS: RefCell<LocalRegistry<RefCell<Inner>>> =
        const { RefCell::new(LocalRegistry::new()) };
}

/// The app uses a single CEF UI event loop. Never transfer this Rc across threads.
#[derive(Clone)]
pub struct DownloadManager(Shared<RefCell<Inner>>, u64);

impl DownloadManager {
    pub fn new(directory: Option<PathBuf>) -> Self {
        let directory = match directory {
            Some(path) if path.is_absolute() => Some(path),
            Some(path) => std::env::current_dir().ok().map(|base| base.join(path)),
            None => std::env::var_os("USERPROFILE")
                .map(|p| PathBuf::from(p).join("Downloads").join("Chrome-Rust")),
        };
        let state = Shared::new(RefCell::new(Inner {
            next_id: 1,
            directory,
            items: Vec::new(),
            gate: MaintenanceGate::default(),
            notice: None,
        }));
        let key = MANAGERS.with(|registry| registry.borrow_mut().register(&state));
        Self(state, key)
    }
    fn from_key(key: u64) -> Option<Self> {
        MANAGERS
            .try_with(|registry| registry.try_borrow().ok()?.get(key))
            .ok()
            .flatten()
            .map(|state| Self(state, key))
    }
    pub fn maintain(&self) {
        // Idle path only borrows a tiny gate. No row scans or path allocations.
        let (evicted, cleanup) = {
            let mut inner = self.0.borrow_mut();
            let Some(mut prune) = inner.gate.begin() else {
                return;
            };
            let now = Instant::now();
            let root = inner.directory.clone();
            let mut cleanup = Vec::new();
            let mut recurring = false;
            let mut view_changed = false;
            for item in &mut inner.items {
                if item.pending.is_some_and(|p| p.expired(now)) {
                    let before = item.active();
                    item.pending = None;
                    item.unconfirmed = true;
                    prune |= before != item.active();
                    view_changed = true;
                }
                if item.state == State::Running {
                    view_changed |= item.speed.sample(now, item.received, true);
                    recurring = true; // also decays speed during a stalled transfer
                }
                recurring |= item.pending.is_some();
                // Native engine owns partial data. Only remove an already-empty
                // reservation after confirmed cancellation, with timed retries.
                if item.state == State::Cancelled
                    && item.cleanup.pending()
                    && let (Some(root), Some(selected)) = (&root, &item.selected)
                {
                    if item.cleanup.attempt(now) {
                        cleanup.push((item.id, root.clone(), selected.clone()));
                    }
                    recurring |= item.cleanup.pending();
                }
            }
            let evicted = if prune {
                evict_excess(&mut inner.items, MAX_COMPLETED, Item::active)
            } else {
                Vec::new()
            };
            view_changed |= !evicted.is_empty();
            inner.gate.finish(recurring, view_changed);
            (evicted, cleanup)
        };
        drop(evicted);
        for (id, root, selected) in cleanup {
            if clean_empty_reservation(&root, id, &selected)
                && let Some(item) = self.0.borrow_mut().items.iter_mut().find(|i| i.id == id)
            {
                item.cleanup.complete();
            }
        }
    }
    /// Force a full snapshot on panel open or explicitly requested inspection.
    pub fn poll(&self) -> Vec<DownloadView> {
        self.maintain();
        let mut inner = self.0.borrow_mut();
        let _ = inner.gate.take_view_changed();
        inner.items.iter().rev().map(Item::view).collect()
    }
    /// Incremental panel tick: an unchanged settled history costs no row work.
    pub fn poll_changed(&self) -> Option<Vec<DownloadView>> {
        self.maintain();
        let mut inner = self.0.borrow_mut();
        if !inner.gate.take_view_changed() {
            return None;
        }
        Some(inner.items.iter().rev().map(Item::view).collect())
    }
    pub fn has_active(&self) -> bool {
        self.0.borrow().items.iter().any(Item::active)
    }
    pub fn active_for_tab(&self, tab: u64) -> bool {
        self.0
            .borrow()
            .items
            .iter()
            .any(|i| i.tab == tab && i.active())
    }
    /// Bound concurrent renderer-initiated writes. Paused and pending resume
    /// transfers still reserve capacity; completed rows never count.
    fn can_accept(&self, tab: u64) -> bool {
        let mut inner = self.0.borrow_mut();
        let mut total = 0;
        let mut per_tab = 0;
        for item in &inner.items {
            if item.active() {
                total += 1;
                if item.tab == tab {
                    per_tab += 1;
                }
            }
        }
        let allowed = can_admit_download(total, per_tab);
        if !allowed {
            inner.notice = Some(
                "Лимит активных загрузок: 8 всего и 4 на вкладку. Повторите после завершения.",
            );
        }
        allowed
    }
    pub fn take_notice(&self) -> Option<&'static str> {
        self.0.borrow_mut().notice.take()
    }

    fn request(&self, id: u64, action: Action) -> Result<(), String> {
        if action == Action::Resume {
            let needs_slot = self
                .0
                .borrow()
                .items
                .iter()
                .find(|item| item.id == id && !item.active())
                .map(|item| item.tab);
            if let Some(tab) = needs_slot
                && !self.can_accept(tab)
            {
                return Err("Лимит активных загрузок. Завершите другую загрузку.".into());
            }
        }
        let callback = {
            let mut inner = self.0.borrow_mut();
            let Some(item) = inner.items.iter_mut().find(|i| i.id == id) else {
                return Err("Загрузка не найдена".to_owned());
            };
            if let Some(pending) = item.pending {
                if pending.action == action {
                    return Ok(()); // suppress double clicks, do not enqueue repeated CEF tasks
                }
                if action != Action::Cancel || pending.action == Action::Cancel {
                    return Err("Дождитесь подтверждения команды".to_owned());
                }
            }
            let permitted = match action {
                Action::Pause => item.state == State::Running && item.actual.is_some(),
                Action::Resume => {
                    matches!(item.state, State::Paused | State::Interrupted)
                        && item.actual.is_some()
                }
                Action::Cancel => item.state.active(),
            };
            if !permitted {
                return Err("Действие недоступно для загрузки".to_owned());
            }
            let callback = if action == Action::Cancel {
                item.callback.take()
            } else {
                item.callback.clone()
            }
            .ok_or_else(|| "Загрузка завершена".to_owned())?;
            let before = item.active();
            item.pending = Some(Pending::new(action, Instant::now()));
            item.unconfirmed = false;
            let membership_changed = before != item.active();
            inner.gate.changed(membership_changed);
            callback
        };
        // No borrow of app state while CEF may schedule or execute its UI task.
        match action {
            Action::Pause => callback.pause(),
            Action::Resume => callback.resume(),
            Action::Cancel => callback.cancel(),
        }
        Ok(())
    }
    pub fn pause(&self, id: u64) -> Result<(), String> {
        self.request(id, Action::Pause)
    }
    pub fn resume(&self, id: u64) -> Result<(), String> {
        self.request(id, Action::Resume)
    }
    pub fn cancel(&self, id: u64) -> Result<(), String> {
        self.request(id, Action::Cancel)
    }
    /// Explicit close only, called after the app has ensured active downloads have finished/cancelled.
    pub fn tab_closed(&self, tab: u64) {
        let callbacks = {
            let mut inner = self.0.borrow_mut();
            let mut changed = false;
            let mut membership_changed = false;
            let now = Instant::now();
            let callbacks = inner
                .items
                .iter_mut()
                .filter(|i| i.tab == tab)
                .filter_map(|i| {
                    let active = i.active();
                    if active {
                        i.state = State::Failed;
                        let _ = i.speed.sample(now, i.received, false);
                    }
                    membership_changed |= active;
                    changed |= active || i.pending.is_some() || i.callback.is_some();
                    i.pending = None;
                    i.callback.take()
                })
                .collect::<Vec<_>>();
            if changed {
                inner.gate.changed(membership_changed);
            }
            callbacks
        };
        drop(callbacks);
    }
    /// Only the explicit Folder command uses this method. It never returns a
    /// downloaded file, invokes a shell, or authorizes executing that file.
    pub fn completed_folder(&self, id: u64) -> Result<PathBuf, String> {
        let (root, selected, actual) = {
            let inner = self.0.borrow();
            let item = inner
                .items
                .iter()
                .find(|i| i.id == id && i.state == State::Complete)
                .ok_or_else(|| "Загрузка не найдена или ещё не завершена.".to_owned())?;
            let root = inner
                .directory
                .clone()
                .ok_or_else(|| "Папка загрузок недоступна.".to_owned())?;
            let selected = item
                .selected
                .clone()
                .ok_or_else(|| "Исходный путь загрузки неизвестен.".to_owned())?;
            let actual = item
                .actual
                .clone()
                .ok_or_else(|| "Завершённый файл недоступен.".to_owned())?;
            (root, selected, actual)
        };
        completed_owned_folder(&root, id, &selected, &actual).map_err(|_| {
            "Папка загрузки не подтверждена: файл отсутствует, путь изменён или небезопасен."
                .to_owned()
        })
    }
}

mod callbacks;
