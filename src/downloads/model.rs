//! Event-confirmed download lifecycle and smoothed speed/ETA.
use std::time::Instant;
#[derive(Debug, Default)]
pub struct Speed {
    last: Option<(Instant, u64)>,
    pub bytes_per_second: f64,
}
impl Speed {
    pub fn sample(&mut self, now: Instant, bytes: u64, running: bool) {
        if !running {
            self.last = None;
            self.bytes_per_second = 0.0;
            return;
        }
        if let Some((then, previous)) = self.last {
            let elapsed = now.saturating_duration_since(then).as_secs_f64();
            if elapsed < 0.1 {
                return;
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
