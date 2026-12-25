//! Explicit local preferences, consent, privacy operations, history, and verified update UI.
use super::*;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
pub(super) fn ask(hwnd: HWND, text: &str) -> bool {
    let text = wide(text);
    let title = wide("Chrome-Rust");
    // SAFETY: hwnd belongs to this UI thread; both UTF-16 buffers are terminated and live for the call.
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONWARNING,
        ) == IDYES
    }
}
pub(super) fn show_error(hwnd: Option<HWND>, text: &str) {
    let text = wide(text);
    let title = wide("Chrome-Rust");
    // SAFETY: the strings remain live during this synchronous call.
    unsafe {
        MessageBoxW(
            hwnd,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

impl App {
    pub(super) fn show_gpu_status(&mut self) {
        if self.media_probe.is_some() {
            self.status("Снимок Media текущей вкладки уже выполняется.");
            return;
        }
        let current = self.model.active();
        let key = self.current_key();
        let result = if current.transient_address.is_some() {
            Err("Снимок недоступен для текущего временного адреса.".to_owned())
        } else {
            self.active_view()
                .ok_or_else(|| "Активная вкладка ещё не готова.".to_owned())
                .and_then(|v| v.start_media_probe(key.tab_id, key.generation, &current.url))
        };
        match result {
            Ok(probe) => {
                self.media_probe = Some((key, probe));
                self.status("Снимаем сведения CEF Media текущей вкладки (2 секунды)…");
            }
            Err(reason) => {
                self.show_gpu_report(&format!("CEF Media: {reason} Текущий декодер неизвестен."))
            }
        }
    }
    pub(super) fn cancel_media_probe(&mut self) {
        self.media_probe.take();
    }
    pub(super) fn poll_media_probe(&mut self) {
        let Some((key, probe)) = self.media_probe.as_ref() else {
            return;
        };
        if self.current_key() != *key
            || self.model.active().transient_address.is_some()
            || !self.window.can_layout_surface()
            || self
                .active_view()
                .is_none_or(|v| !v.media_probe_current(probe))
        {
            self.cancel_media_probe();
            self.status("Снимок Media отменён: активная вкладка или документ изменились.");
            return;
        }
        if !probe.complete(Instant::now()) {
            return;
        }
        let (_, probe) = self
            .media_probe
            .take()
            .expect("pending media probe invariant");
        let current = self.model.active();
        let report = if self
            .active_view()
            .is_some_and(|v| v.media_probe_confirmed(&probe, &current.url))
        {
            probe.report()
        } else {
            "CEF Media: текущий документ изменился. Текущий декодер неизвестен.".into()
        };
        // Release subscription before displaying a modal or entering CEF again.
        drop(probe);
        self.show_gpu_report(&report);
    }
    fn show_gpu_report(&self, report: &str) {
        let setting = match crate::cef_browser::hardware_acceleration_pref() {
            Some(true) => "Включено (настройка Chromium)",
            Some(false) => "Выключено (настройка Chromium)",
            None => "Неизвестно (настройка недоступна)",
        };
        let message = format!(
            "Аппаратное ускорение: {setting}\nДвижок: CEF / Chromium 158, архитектура {}.\nНастройка не доказывает аппаратное декодирование текущего видео.\n\n{report}\n\nДля проверки физической GPU: Диспетчер задач → Производительность → GPU → Video Decode. Подробности плеера: локальный DevTools (F12) → More tools → Media → Players/Properties и Timeline.\nНи настройки GPU, ни кодеки, ни данные страницы не изменены.",
            std::env::consts::ARCH,
        );
        let title = wide("Chrome-Rust — Графика и видео");
        let text = wide(&message);
        // Read-only owned dialog. Both buffers live through the call.
        unsafe {
            MessageBoxW(
                Some(self.window.hwnd()),
                PCWSTR(text.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_OK | windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION,
            );
        }
    }
}

// Native user-selected theme files. No directory enumeration or arbitrary web
// file access. Only the theme DTO is read (bounded) or written (new file).
fn theme_path(hwnd: HWND, save: bool) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
        OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    use windows::core::PWSTR;
    let mut buffer = vec![0u16; 32768];
    if save {
        for (out, ch) in buffer
            .iter_mut()
            .zip("chrome-rust-theme.json".encode_utf16())
        {
            *out = ch;
        }
    }
    let filter: Vec<u16> = "Chrome-Rust theme (*.json)\0*.json\0\0"
        .encode_utf16()
        .collect();
    let def: Vec<u16> = "json\0".encode_utf16().collect();
    let title = wide(if save {
        "Экспорт применённой темы"
    } else {
        "Импорт только цветов темы"
    });
    let mut info = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(buffer.as_mut_ptr()),
        nMaxFile: buffer.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        lpstrDefExt: PCWSTR(def.as_ptr()),
        Flags: OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | OFN_PATHMUSTEXIST
            | if save {
                Default::default()
            } else {
                OFN_FILEMUSTEXIST
            },
        ..Default::default()
    };
    // SAFETY: all buffers and the parent HWND remain live during the synchronous user dialog.
    let chosen = unsafe {
        if save {
            GetSaveFileNameW(&mut info)
        } else {
            GetOpenFileNameW(&mut info)
        }
    }
    .as_bool();
    if !chosen {
        return None;
    }
    let end = buffer.iter().position(|&x| x == 0)?;
    if end == 0 {
        return None;
    }
    Some(PathBuf::from(std::ffi::OsString::from_wide(&buffer[..end])))
}

impl App {
    // Only re-render the active local home after explicit preference application.
    // Actual websites, focused forms, background playback and downloads are untouched.
    fn update_home(&mut self) {
        if self.model.active().url == BLANK_URL
            && self.model.active().transient_address.is_none()
            && let Some(view) = self.active_view()
        {
            let _ = view.navigate(BLANK_URL, &self.model.prefs);
        }
    }
    pub(super) fn set_search(&mut self, provider: crate::navigation::SearchProvider) {
        if self.model.prefs.search_provider != provider {
            self.model.prefs.search_provider = provider;
            self.dirty = true;
            self.update_home();
        }
        self.window
            .set_search_preferences(&self.model.prefs.search_provider);
        self.status(&format!(
            "Поиск: {}. Запрос отправляется только при поиске.",
            self.model.prefs.search_provider.host()
        ));
    }
    pub(super) fn apply_theme(&mut self, persist: bool) {
        let palette = match self.window.draft_theme() {
            Ok(p) => p,
            Err(e) => {
                self.status(&e.to_string());
                return;
            }
        };
        if let Err(e) = self.window.set_theme(palette) {
            self.status(&e.to_string());
            return;
        }
        if persist {
            self.model.prefs.theme = palette;
            self.dirty = true;
            self.update_home();
            self.window.stage_theme(&palette);
            self.status("Тема применена. Настройки сохраняются локально.");
        } else {
            self.status("Предпросмотр: изменена только оболочка, нажмите Применить или Отменить.");
        }
    }
    pub(super) fn import_theme(&mut self) {
        let Some(path) = theme_path(self.window.hwnd(), false) else {
            return;
        };
        use std::{io::Read, os::windows::fs::MetadataExt};
        let result = (|| -> AppResult<crate::model::ThemePalette> {
            let info = std::fs::symlink_metadata(&path)?;
            if !info.is_file()
                || info.file_attributes() & 0x400 != 0
                || info.len() > crate::model::MAX_THEME_BYTES as u64
            {
                return Err("Выберите обычный небольшой JSON-файл темы.".into());
            }
            let mut data = Vec::new();
            File::open(&path)?
                .take((crate::model::MAX_THEME_BYTES + 1) as u64)
                .read_to_end(&mut data)?;
            Ok(crate::model::ThemePalette::import_json(&data)?)
        })();
        match result {
            Ok(theme) => {
                self.window.stage_theme(&theme);
                self.status("Только цвета импортированы в редактор. Нажмите Применить.");
            }
            Err(_) => self.status(
                "Не удалось импортировать тему. Допустим только JSON версии 1 с валидными цветами.",
            ),
        }
    }
    pub(super) fn export_theme(&self) {
        use std::io::Write;
        let Some(path) = theme_path(self.window.hwnd(), true) else {
            return;
        };
        // Never overwrite an existing file; the user can choose a fresh name.
        let result = (|| -> std::io::Result<()> {
            let mut f = OpenOptions::new().create_new(true).write(true).open(path)?;
            f.write_all(&self.model.prefs.theme.export_json())?;
            f.sync_all()
        })();
        match result {Ok(())=>self.status("Экспортированы только цвета текущей темы."),Err(_)=>self.status("Не удалось экспортировать. Выберите новое доступное имя файла (перезапись запрещена).")}
    }
    pub(super) fn show_page_security(&self) {
        let current = self.model.active();
        let result = if current.transient_address.is_none() {
            self.active_view()
                .and_then(|view| view.page_security(&current.url))
        } else {
            None
        };
        let text=wide(result.as_deref().unwrap_or("Соединение текущего документа ещё не подтверждено CEF. Это не проверка репутации сайта."));
        let title = wide("Chrome-Rust — сведения о соединении");
        unsafe {
            MessageBoxW(
                Some(self.window.hwnd()),
                PCWSTR(text.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_OK | windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION,
            );
        }
    }
    pub(super) fn clear_privacy(&mut self, cookies: bool) {
        if self.privacy.is_some() {
            self.status("Операция профиля уже выполняется.");
            return;
        }
        let prompt = if cookies {
            "Удалить все cookies ТОЛЬКО текущего профиля Chrome-Rust? Некоторые сайты потребуют повторный вход. Закладки, история, загрузки и другие данные не очищаются; открытые страницы могут создать cookies снова."
        } else {
            "Очистить только HTTP-кэш текущего профиля Chrome-Rust? Cookies, закладки, история, загрузки, IndexedDB и service workers не удаляются."
        };
        if !ask(self.window.hwnd(), prompt) {
            return;
        }
        let result = if cookies {
            crate::cef_browser::clear_profile_cookies()
        } else {
            crate::cef_browser::clear_profile_http_cache()
        };
        match result {
            Ok(receiver) => {
                self.privacy = Some((receiver, Instant::now(), false));
                self.status("Запрошена операция текущего профиля CEF. Ждём подтверждение.");
            }
            Err(e) => self.status(&e),
        }
    }
    pub(super) fn tick_privacy(&mut self) {
        let Some((receiver, started, warned)) = self.privacy.as_mut() else {
            return;
        };
        match receiver.try_recv() {
            Ok(done) => {
                let msg = done.message();
                self.privacy = None;
                self.status(&msg);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.privacy = None;
                self.status("CEF завершил операцию без подтверждения результата.");
            }
            Err(mpsc::TryRecvError::Empty)
                if started.elapsed() >= Duration::from_secs(30) && !*warned =>
            {
                *warned = true;
                self.status("Операция ещё не подтверждена CEF; браузер продолжает работу.");
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
    pub(super) fn open_devtools(&self) {
        match self
            .active_view()
            .ok_or_else(|| "Активная вкладка ещё не готова.".to_owned())
            .and_then(|v| v.open_devtools())
        {
            Ok(()) => self.status("CEF подтвердил локальный DevTools текущей вкладки."),
            Err(e) => self.status(&e),
        }
    }
}

impl App {
    pub(super) fn refresh_history(&self) {
        if self.panel != Panel::History {
            return;
        }
        let rows: Vec<_> = self
            .model
            .history()
            .iter()
            .map(|entry| (entry.title.clone(), entry.url.clone()))
            .collect();
        self.window
            .set_history(self.model.prefs.history_enabled, &rows);
    }

    pub(super) fn record_history(&mut self, url: &str, title: &str, committed_at: Instant) {
        if committed_at > self.history_since && self.model.record_history(url, title) {
            self.dirty = true;
            self.refresh_history();
        }
    }

    pub(super) fn open_history(&mut self, url: String) {
        // A background commit can reorder rows between native click and command
        // handling. Carry/validate the exact clicked address, not a row index.
        if self.model.prefs.history_enabled
            && self.model.history().iter().any(|entry| entry.url == url)
        {
            self.navigate_url(url);
        }
    }

    pub(super) fn toggle_history_recording(&mut self) {
        let enabled = !self.model.prefs.history_enabled;
        let prompt = if enabled {
            "Включить локальную историю? Сохраняются до 500 адресов посещённых HTTP(S)-страниц без параметров запроса и фрагментов. История не отправляется на сервер. Настройку можно отключить и очистить."
        } else {
            "Отключить и очистить локальную историю? Текущие вкладки, закладки, cookies и кэш не удаляются."
        };
        if ask(self.window.hwnd(), prompt) {
            self.change_profile(Change::Recording(enabled));
        }
    }

    pub(super) fn clear_history(&mut self) {
        // A previous disable could have failed on disk. Keep explicit clear
        // available even while recording is off, to retry the durable removal.
        if ask(
            self.window.hwnd(),
            "Очистить локальную историю? Это не удалит вкладки, закладки, cookies или кэш.",
        ) {
            self.change_profile(Change::ClearHistory);
        }
    }
}

use crate::update::{Platform, UpdateError, UpdateInfo, check_for_update};

#[derive(Default)]
pub(super) struct UpdateController {
    receiver: Option<Receiver<Result<Option<UpdateInfo>, UpdateError>>>,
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
        let pending;
        let status = if self.writer.startup_unconfirmed() {
            pending = format!("{status} Настройка автопроверки на диске ещё не подтверждена.");
            &pending
        } else {
            status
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
        // Explicit OS + CPU architecture; pointer width alone would select
        // an incorrect package on ARM64. Never fall back to another platform.
        let (sender, receiver) = mpsc::sync_channel(1);
        let started = thread::Builder::new()
            .name("chrome-rust-update".into())
            .spawn(move || {
                let result = Platform::current()
                    .and_then(|platform| check_for_update(env!("CARGO_PKG_VERSION"), platform));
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
            Err(mpsc::TryRecvError::Disconnected) => Err(UpdateError::WorkerDisconnected),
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
            Err(UpdateError::StaleChannel) => (UpdateError::StaleChannel.to_string(), None),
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
        self.change_profile(Change::StartupCheck(enabled));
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
