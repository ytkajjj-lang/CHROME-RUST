//! Event-confirmed download lifecycle and smoothed speed/ETA.
use std::time::{Duration, Instant};
#[derive(Debug, Default)]
pub struct Speed {
    last: Option<(Instant, u64)>,
    pub bytes_per_second: f64,
}
impl Speed {
    pub fn sample(&mut self, now: Instant, bytes: u64, running: bool) -> bool {
        let previous_rate = self.bytes_per_second;
        if !running {
            self.last = None;
            self.bytes_per_second = 0.0;
            return previous_rate != 0.0;
        }
        if let Some((then, previous)) = self.last {
            let elapsed = now.saturating_duration_since(then).as_secs_f64();
            if elapsed < 0.1 {
                return false;
            }
            if bytes >= previous {
                let rate = (bytes - previous) as f64 / elapsed;
                self.bytes_per_second +=
                    (rate - self.bytes_per_second) * (1.0 - (-elapsed / 2.0).exp());
            } else {
                self.bytes_per_second = 0.0;
            }
        }
        self.last = Some((now, bytes));
        previous_rate != self.bytes_per_second
    }
    pub fn eta(&self, received: u64, total: Option<u64>) -> Option<u64> {
        if self.bytes_per_second < 1.0 {
            return None;
        }
        Some((total?.saturating_sub(received) as f64 / self.bytes_per_second).ceil() as u64)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Pause,
    Resume,
    Cancel,
}
#[derive(Clone, Copy, Debug)]
pub struct Pending {
    pub action: Action,
    since: Instant,
}
impl Pending {
    pub fn new(action: Action, now: Instant) -> Self {
        Self { action, since: now }
    }
    pub fn confirmed(self, state: State) -> bool {
        matches!(state, State::Complete | State::Cancelled | State::Failed)
            || matches!(
                (self.action, state),
                (Action::Pause, State::Paused) | (Action::Resume, State::Running)
            )
    }
    pub fn expired(self, now: Instant) -> bool {
        now.saturating_duration_since(self.since) >= std::time::Duration::from_secs(8)
    }
    #[cfg(windows)]
    pub fn label(self) -> &'static str {
        match self.action {
            Action::Pause => "запрошена пауза",
            Action::Resume => "запрошено продолжение",
            Action::Cancel => "запрошена отмена",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Running,
    Paused,
    Interrupted,
    Complete,
    Cancelled,
    Failed,
}
impl State {
    pub fn active(self) -> bool {
        matches!(self, Self::Running | Self::Paused)
    }
    #[cfg(windows)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "Загружается",
            Self::Paused => "Пауза",
            Self::Interrupted => "Прервана",
            Self::Complete => "Готово",
            Self::Cancelled => "Отменена",
            Self::Failed => "Ошибка загрузки",
        }
    }
}

/// No periodic row scans or formatting when all downloads are settled.
/// Wake from insertion, CEF events, explicit requests or tab close. Running
/// downloads, pending commands and timed cleanup can request recurring ticks.
#[derive(Debug, Default)]
pub struct MaintenanceGate {
    work: bool,
    prune: bool,
    view: bool,
}
impl MaintenanceGate {
    pub fn changed(&mut self, membership_changed: bool) {
        self.work = true;
        self.prune |= membership_changed;
        self.view = true;
    }
    pub fn begin(&mut self) -> Option<bool> {
        if !std::mem::take(&mut self.work) {
            return None;
        }
        Some(std::mem::take(&mut self.prune))
    }
    pub fn finish(&mut self, recurring: bool, view_changed: bool) {
        self.work |= recurring;
        self.view |= view_changed;
    }
    pub fn take_view_changed(&mut self) -> bool {
        std::mem::take(&mut self.view)
    }
}

/// Cleanup retries are time-based, not UI polling-based. Opening the panel or
/// issuing extra snapshots cannot consume all five attempts in one instant.
#[derive(Debug, Default)]
pub struct CleanupRetry {
    attempts: u8,
    next: Option<Instant>,
}
impl CleanupRetry {
    const LIMIT: u8 = 5;
    const INTERVAL: Duration = Duration::from_millis(500);
    pub fn pending(&self) -> bool {
        self.attempts < Self::LIMIT
    }
    pub fn attempt(&mut self, now: Instant) -> bool {
        if !self.pending() || self.next.is_some_and(|next| now < next) {
            return false;
        }
        self.attempts += 1;
        self.next = now.checked_add(Self::INTERVAL);
        true
    }
    pub fn complete(&mut self) {
        self.attempts = Self::LIMIT;
    }
}

/// Oldest non-active entries are evicted in one linear pass only when the
/// terminal membership changed. Active/paused/pending-resume entries survive.
/// Returned rows can release native callbacks after the caller drops its borrow.
pub fn evict_excess<T>(items: &mut Vec<T>, limit: usize, active: impl Fn(&T) -> bool) -> Vec<T> {
    let mut excess = items
        .iter()
        .filter(|item| !active(item))
        .count()
        .saturating_sub(limit);
    if excess == 0 {
        return Vec::new();
    }
    items
        .extract_if(.., |item| {
            if excess > 0 && !active(item) {
                excess -= 1;
                true
            } else {
                false
            }
        })
        .collect()
}

pub const MAX_ACTIVE_DOWNLOADS: usize = 8;
pub const MAX_ACTIVE_PER_TAB: usize = 4;
pub fn can_admit_download(active_total: usize, active_tab: usize) -> bool {
    active_total < MAX_ACTIVE_DOWNLOADS && active_tab < MAX_ACTIVE_PER_TAB
}
