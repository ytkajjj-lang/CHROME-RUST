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

pub(super) struct Writer {
    sender: Option<SyncSender<Model>>,
    pub(super) reports: Receiver<Result<(), String>>,
    join: Option<JoinHandle<()>>,
}
impl Writer {
    pub(super) fn new(profile: PathBuf) -> Self {
        let (sender, receiver) = mpsc::sync_channel::<Model>(1);
        let (tx, reports) = mpsc::channel();
        let join = thread::spawn(move || {
            while let Ok(model) = receiver.recv() {
                let _ = tx.send(model.save(&profile).map_err(|e| e.to_string()));
            }
        });
        Self {
            sender: Some(sender),
            reports,
            join: Some(join),
        }
    }
    pub(super) fn offer(&self, m: &Model) -> bool {
        self.sender
            .as_ref()
            .is_some_and(|s| match s.try_send(m.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
            })
    }
    pub(super) fn finish(&mut self, model: &Model) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(model.clone());
        }
        if let Some(thread) = self.join.take() {
            let _ = thread.join();
        }
    }
}
