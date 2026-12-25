//! Explicit, local, opt-in history. It is not the engine's cookie/cache store.
use super::*;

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
            self.history_since = Instant::now();
            self.model.set_history_enabled(enabled);
            self.refresh_history();
            self.commit_history(if enabled {
                "Локальная история включена."
            } else {
                "Локальная история отключена и очищена."
            });
        }
    }

    pub(super) fn clear_history(&mut self) {
        // A previous disable could have failed on disk. Keep explicit clear
        // available even while recording is off, to retry the durable removal.
        if ask(
            self.window.hwnd(),
            "Очистить локальную историю? Это не удалит вкладки, закладки, cookies или кэш.",
        ) {
            self.history_since = Instant::now();
            self.model.clear_history();
            self.refresh_history();
            self.commit_history("Локальная история очищена.");
        }
    }

    fn commit_history(&mut self, success: &str) {
        // Barrier after older async snapshots. Once success is displayed, no
        // older queued history snapshot can overwrite the cleared file later.
        match self.writer.commit(&self.model) {
            Ok(()) => {
                // Earlier asynchronous failures have been superseded by this
                // successful ordered snapshot. Do not display their stale error.
                while self.writer.reports.try_recv().is_ok() {}
                self.dirty = false;
                self.last_save = Instant::now();
                self.status(success);
            }
            Err(error) => {
                self.dirty = true;
                self.status(&format!("Не удалось сохранить изменение истории: {error}. Очистка/настройка ещё не подтверждена на диске."));
                show_error(
                    Some(self.window.hwnd()),
                    "Изменение истории пока не сохранено на диске. Повторите после устранения ошибки профиля.",
                );
            }
        }
    }
}
