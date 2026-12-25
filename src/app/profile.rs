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

struct WriteRequest {
    model: Model,
    reply: Option<SyncSender<Result<(), String>>>,
}

pub(super) struct Writer {
    sender: Option<SyncSender<WriteRequest>>,
    pub(super) reports: Receiver<Result<(), String>>,
    join: Option<JoinHandle<()>>,
}
impl Writer {
    pub(super) fn new(profile: PathBuf) -> Self {
        let (sender, receiver) = mpsc::sync_channel::<WriteRequest>(1);
        let (tx, reports) = mpsc::channel();
        let join = thread::spawn(move || {
            while let Ok(request) = receiver.recv() {
                let result = request.model.save(&profile).map_err(|e| e.to_string());
                if let Some(reply) = request.reply {
                    let _ = reply.send(result);
                } else {
                    let _ = tx.send(result);
                }
            }
        });
        Self {
            sender: Some(sender),
            reports,
            join: Some(join),
        }
    }
    pub(super) fn offer(&self, m: &Model) -> bool {
        self.sender.as_ref().is_some_and(|s| {
            match s.try_send(WriteRequest {
                model: m.clone(),
                reply: None,
            }) {
                Ok(()) => true,
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
            }
        })
    }
    /// Privacy commands must be ordered after any previously queued snapshot.
    /// Acknowledge only after the actual durable profile write completed. This is
    /// used only for explicit history enable/clear/disable, not the normal tick.
    pub(super) fn commit(&self, model: &Model) -> Result<(), String> {
        let sender = self.sender.as_ref().ok_or("Хранилище закрыто")?;
        let (reply, result) = mpsc::sync_channel(1);
        sender
            .send(WriteRequest {
                model: model.clone(),
                reply: Some(reply),
            })
            .map_err(|_| "Хранилище недоступно".to_string())?;
        result
            .recv()
            .map_err(|_| "Хранилище недоступно".to_string())?
    }

    pub(super) fn finish(&mut self, model: &Model) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(WriteRequest {
                model: model.clone(),
                reply: None,
            });
        }
        if let Some(thread) = self.join.take() {
            let _ = thread.join();
        }
    }
}

impl App {
    // Ordered explicit privacy/preferences barrier. Old async reports cannot
    // override success of the newest committed state; retry dirty on failure.
    pub(super) fn save_now(&mut self) -> Result<(), String> {
        let result = self.writer.commit(&self.model);
        if result.is_ok() {
            while self.writer.reports.try_recv().is_ok() {}
            self.dirty = false;
            self.last_save = Instant::now();
        } else {
            self.dirty = true;
        }
        result
    }
}
