//! Resource orchestration.
use super::*;

impl App {
    pub(super) fn unload_active(&mut self) {
        let id = self.current_id();
        use crate::resource_policy::{UnloadConsent, UnloadDecision, manual_unload};
        match manual_unload(
            self.model.tabs.len(),
            self.downloads.active_for_tab(id),
            self.view(id).is_some(),
        ) {
            UnloadDecision::LastTab => {
                self.status("Для выгрузки оставьте ещё одну вкладку.");
                return;
            }
            UnloadDecision::DownloadProtected => {
                self.status("Дождитесь загрузки.");
                return;
            }
            UnloadDecision::NotLoaded => {
                self.status("Вкладка еще не загружена.");
                return;
            }
            UnloadDecision::NeedsConsent => {}
        }
        let Some(key) = self.key(id) else {
            return;
        };
        let Some(browser_id) = self.life.live_browser(key) else {
            return;
        };
        let consent = UnloadConsent::new(key, browser_id);
        if !ask(
            self.window.hwnd(),
            "Выгрузить вкладку? Музыка, видео, звонок, несохранённый ввод и временная история могут прерваться. URL и заголовок сохранятся.",
        ) {
            return;
        }
        let still_safe = |app: &Self| {
            consent
                .revalidate(
                    app.key(id),
                    app.key(id).and_then(|key| app.life.live_browser(key)),
                    app.model.tabs.len(),
                    app.downloads.active_for_tab(id),
                )
                .is_ok()
        };
        if !still_safe(self) {
            self.status("Вкладка изменилась или началась загрузка. Выгрузка отменена.");
            return;
        }
        self.model.cycle(true);
        self.activate(true);
        // Native operations can deliver callbacks. Revalidate at the actual
        // close boundary as well, and let CEF honor page beforeunload prompts.
        if !still_safe(self) {
            self.status("Вкладка защищена. Выгрузка отменена.");
            return;
        }
        self.close_browser(id, Reason::Unload, false);
        self.status("Закрытие контроллера выгруженной вкладки…");
    }
}
