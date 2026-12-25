//! Resource orchestration.
use super::*;

impl App {
    pub(super) fn unload_active(&mut self) {
        let id = self.current_id();
        use crate::resource_policy::{UnloadDecision, manual_unload};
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
        if !ask(
            self.window.hwnd(),
            "Выгрузить вкладку? Музыка, видео, звонок, несохранённый ввод и временная история могут прерваться. URL и заголовок сохранятся.",
        ) {
            return;
        }
        self.model.cycle(true);
        self.activate(true);
        self.close_browser(id, Reason::Unload, true);
        self.status("Закрытие контроллера выгруженной вкладки…");
    }
}
