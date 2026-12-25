//! Per-user configuration, exclusive profile lock, asynchronous session writer.
use super::*;

pub(super) struct Config {
    pub(super) profile: PathBuf,
    pub(super) download_dir: Option<PathBuf>,
    pub(super) start_url: Option<String>,
}
impl Config {
    pub(super) fn parse() -> AppResult<Self> {
        let mut profile = None;
        let mut download_dir = None;
        let mut start_url = None;
        let mut args = std::env::args_os().skip(1);
        while let Some(arg) = args.next() {
            let value = args.next().ok_or("Не задано значение параметра запуска")?;
            match arg.to_str() {
                Some("--profile-dir") if profile.is_none() => profile = Some(PathBuf::from(value)),
                Some("--download-dir") if download_dir.is_none() => {
                    download_dir = Some(PathBuf::from(value))
                }
                Some("--start-url") if start_url.is_none() => {
                    let url = value.into_string().map_err(|_| "Некорректный URL")?;
                    if !is_allowed_navigation_url(&url) {
                        return Err("Схема стартового URL не разрешена".into());
                    }
                    start_url = Some(url);
                }
                _ => {
                    return Err(
                        format!("Неизвестный параметр запуска: {}", arg.to_string_lossy()).into(),
                    );
                }
            }
        }
        let profile = match profile {
            Some(p) => p,
            None => {
                PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("Не найден LocalAppData")?)
                    .join("ChromeRust")
            }
        };
        std::fs::create_dir_all(&profile)?;
        let profile = std::path::absolute(profile)?;
        if let Some(dir) = &download_dir {
            std::fs::create_dir_all(dir)?;
        }
        Ok(Self {
            profile,
            download_dir,
            start_url,
        })
    }
}

// This file is exclusively opened by the running browser; after a crash the OS releases
// the handle. Never remove lock files or touch another browser's profile.
pub(super) fn lock_profile(profile: &Path) -> AppResult<File> {
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .share_mode(0)
        .open(profile.join("chrome-rust.lock"))
        .map_err(|e| format!("Профиль недоступен или уже открыт в другом экземпляре: {e}"))?)
}

impl App {
    /// Apply to live state only after this explicit request gets a FIFO slot.
    /// No receipt for submitted work may clear dirty changes made afterwards.
    pub(super) fn change_profile(&mut self, change: Change) {
        if let Err(e) = self.writer.change(&mut self.model, change) {
            self.status(e);
            return;
        }
        self.dirty = false;
        self.last_save = Instant::now();
        if change.history() {
            self.history_since = Instant::now();
            self.refresh_history();
        } else {
            self.refresh_settings();
        }
        self.status("Изменение применено в этом окне. Сохранение на диске ещё не подтверждено.");
    }

    pub(super) fn tick_profile(&mut self) {
        while let Some(done) = self.writer.poll() {
            match done.result {
                Ok(()) => {
                    for change in done.changes.into_iter().flatten() {
                        if !change.history() {
                            self.refresh_settings();
                        }
                        self.status(match change {
                            Change::Recording(true) => "Локальная история включена.",
                            Change::Recording(false) => "Локальная история отключена и очищена.",
                            Change::ClearHistory => "Локальная история очищена.",
                            Change::StartupCheck(true) => {
                                "Автопроверка при следующем запуске включена."
                            }
                            Change::StartupCheck(false) => "Автопроверка выключена.",
                        });
                    }
                }
                Err(e) => {
                    self.dirty = true;
                    self.status(&format!(
                        "Не удалось сохранить профиль: {e}. Изменения на диске не подтверждены."
                    ));
                }
            }
        }
        if self.dirty && self.last_save.elapsed() >= Duration::from_secs(2) {
            match self.writer.offer(&self.model) {
                Ok(true) => {
                    self.dirty = false;
                    self.last_save = Instant::now();
                }
                Ok(false) => {} // busy: no clone, no wait, no lost dirty state
                Err(e) => {
                    self.last_save = Instant::now();
                    self.status(e);
                }
            }
        }
    }
}
