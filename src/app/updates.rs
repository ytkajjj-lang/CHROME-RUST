//! Explicit update checking and user-controlled navigation to a verified release.
//! No installer download, process launch, account token, or silent update.
use super::*;
use crate::update::{Architecture, UpdateInfo, check_for_update};

#[derive(Default)]
pub(super) struct UpdateController {
    receiver: Option<Receiver<Result<Option<UpdateInfo>, String>>>,
    info: Option<UpdateInfo>,
    status: String,
    last_manual: bool,
}

impl App {
    pub(super) fn refresh_settings(&self) {
        if self.panel != Panel::Settings {
            return;
        }
        let status = if self.updates.status.is_empty() {
            "Проверка обновлений ещё не выполнялась."
        } else {
            &self.updates.status
        };
        self.window.set_settings(
            self.model.prefs.check_updates_on_start,
            status,
            self.updates.info.is_some(),
        );
    }

    pub(super) fn start_update_check(&mut self, manual: bool) {
        if self.updates.receiver.is_some() {
            if manual {
                self.updates.last_manual = true;
            }
            return;
        }
        // Architecture-specific beta package, never fall back to another arch.
        let arch = if cfg!(target_pointer_width = "32") {
            Architecture::X86
        } else {
            Architecture::X64
        };
        let (sender, receiver) = mpsc::sync_channel(1);
        let started = thread::Builder::new()
            .name("chrome-rust-update".into())
            .spawn(move || {
                let result = check_for_update(env!("CARGO_PKG_VERSION"), arch)
                    .map_err(|error| error.to_string());
                let _ = sender.send(result);
            });
        self.updates.info = None;
        self.updates.last_manual = manual;
        if started.is_ok() {
            self.updates.receiver = Some(receiver);
            self.updates.status = "Проверяем официальный GitHub релиз…".into();
        } else {
            self.updates.status = "Не удалось запустить проверку обновлений.".into();
        }
        self.refresh_settings();
    }

    pub(super) fn tick_updates(&mut self) {
        let Some(receiver) = self.updates.receiver.as_ref() else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("Проверка завершилась без ответа.".into()),
        };
        self.updates.receiver = None;
        let (status, info) = match result {
            Ok(Some(info)) => (
                format!(
                    "Доступна beta {}. Хеш из API совпал с опубликованным SHA-256. Файл не скачан и не проверен; beta может быть неподписанной.",
                    info.version
                ),
                Some(info),
            ),
            Ok(None) => (
                "Более новой проверенной beta для этой архитектуры нет.".into(),
                None,
            ),
            Err(error) => (format!("Не удалось проверить обновления: {error}"), None),
        };
        self.updates.status = status;
        self.updates.info = info;
        self.refresh_settings();
        if self.updates.last_manual || self.updates.info.is_some() {
            self.status(&self.updates.status);
        }
    }

    pub(super) fn toggle_startup_update_check(&mut self) {
        let enabled = !self.model.prefs.check_updates_on_start;
        if enabled
            && !ask(
                self.window.hwnd(),
                "Разрешить при запуске проверять публичные beta-релизы Chrome-Rust на GitHub? Проверка не входит в аккаунт, не скачивает и не запускает установщик.",
            )
        {
            return;
        }
        self.model.prefs.check_updates_on_start = enabled;
        match self.writer.commit(&self.model) {
            Ok(()) => {
                while self.writer.reports.try_recv().is_ok() {}
                self.dirty = false;
                self.last_save = Instant::now();
                self.status(if enabled {
                    "Автопроверка при следующем запуске включена."
                } else {
                    "Автопроверка выключена."
                });
            }
            Err(error) => {
                // The user explicitly changed this setting; retry current state
                // through normal autosave, without claiming it is durable yet.
                self.dirty = true;
                self.status(&format!("Настройка пока не сохранена: {error}"));
                show_error(
                    Some(self.window.hwnd()),
                    "Настройка проверки обновлений пока не сохранена на диске.",
                );
            }
        }
        self.refresh_settings();
    }

    pub(super) fn open_verified_update(&mut self) {
        let Some(info) = self.updates.info.as_ref() else {
            return;
        };
        let prompt = format!(
            "Открыть официальный релиз {}?\n\nФайл: {}\nSHA-256: {}\n\nУстановщик ещё не скачан. Сверьте SHA-256 скачанного файла перед запуском. Beta может быть неподписанной; не отключайте защиту Windows. Браузер ничего не установит автоматически.",
            info.version, info.asset_name, info.sha256
        );
        let url = info.release_url.clone();
        if ask(self.window.hwnd(), &prompt) {
            self.new_tab(&url, false);
        }
    }
}
