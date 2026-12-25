//! Browser orchestration.
use super::*;

impl App {
    pub(super) fn status(&self, s: &str) {
        self.window.set_status(s);
    }

    pub(super) fn current_id(&self) -> u64 {
        self.model.active_id()
    }

    pub(super) fn key(&self, id: u64) -> Option<Key> {
        self.model.tab(id).map(|t| Key {
            tab_id: id,
            generation: t.generation,
        })
    }

    pub(super) fn current_key(&self) -> Key {
        self.key(self.current_id()).expect("active model invariant")
    }

    pub(super) fn valid(&self, id: u64, generation: u64) -> bool {
        let key = Key {
            tab_id: id,
            generation,
        };
        self.key(id) == Some(key) && self.life.live_browser(key).is_some()
    }

    pub(super) fn view(&self, id: u64) -> Option<&View> {
        let cef_id = self.life.live_browser(self.key(id)?)?;
        self.views.get(&cef_id)
    }

    pub(super) fn active_view(&self) -> Option<&View> {
        self.view(self.current_id())
    }

    pub(super) fn local_rect(&self) -> RECT {
        let r = self.window.viewport();
        RECT {
            left: 0,
            top: 0,
            right: (r.right - r.left).max(1),
            bottom: (r.bottom - r.top).max(1),
        }
    }

    pub(super) fn ensure_active(&mut self) {
        let id = self.current_id();
        let key = self.current_key();
        if self.life.is_shutting_down() || self.life.state(key).is_some() {
            return;
        }
        let hwnd = match self.window.create_tab_container(id) {
            Ok(h) => h,
            Err(e) => {
                self.status(&format!("Не удалось создать окно вкладки: {e}"));
                return;
            }
        };
        self.window.show_tab_container(id, false);
        if !self.life.begin_create(key) {
            return;
        }
        let initial_url = self.model.active().url.clone();
        self.model.set_loaded(id, true);
        self.creating_urls.insert(key, initial_url.clone());
        self.status("Загрузка…");
        if let Err(e) = create_view(
            hwnd,
            self.local_rect(),
            id,
            key.generation,
            &initial_url,
            self.events.clone(),
            self.commands.clone(),
            self.downloads.clone(),
            self.blocker.clone(),
        ) {
            self.life.creation_failed(key);
            self.creating_urls.remove(&key);
            self.model.set_loaded(id, false);
            self.window.destroy_tab_container(id);
            self.status(&format!(
                "CEF: ошибка создания вкладки: {e}. Нажмите обновить."
            ));
        }
    }

    pub(super) fn sync_views(&self) {
        let active = self.current_id();
        if let Some(view) = self.active_view() {
            // The window registry already hides all sibling containers and
            // places the active parent. Do not ShowWindow and resize the same
            // HWND a second (or third) time. CEF remains loaded and unmuted.
            let _ = view.resize(self.local_rect());
            self.window.show_tab_container(active, true);
        } else {
            // A lazy/creating tab must not display the previous loaded page.
            for tab in &self.model.tabs {
                self.window.show_tab_container(tab.id, false);
            }
        }
    }

    pub(super) fn activate(&mut self, focus: bool) {
        self.set_fullscreen(false);
        self.refresh_tabs();
        self.update_active_chrome(true);
        self.sync_views();
        self.ensure_active();
        let id = self.current_id();
        if focus {
            if let Some(view) = self.active_view() {
                let _ = view.focus();
            } else {
                self.focus_pending = Some(id);
            }
        }
        self.dirty = true;
    }

    pub(super) fn navigate(&mut self, input: &str) {
        match parse_input(input) {
            InputAction::Navigate(url) | InputAction::Search { url, .. } => self.navigate_url(url),
            InputAction::Reject { message } => self.status(&message),
            InputAction::Ignore => {}
        }
    }

    pub(super) fn navigate_url(&mut self, url: String) {
        if !is_allowed_navigation_url(&url) {
            self.status("Этот адрес не поддерживается.");
            return;
        }
        self.leave_fullscreen();
        let id = self.current_id();
        self.window.force_address(&display_url(&url));
        self.status("Загрузка…");
        if let Some(view) = self.view(id) {
            // The model keeps the committed URL until CEF emits Source.
            // A rejected beforeunload/navigation never becomes persisted history.
            if let Err(e) = view.navigate(&url) {
                self.status(&format!("Ошибка перехода: {e}"));
                self.update_active_chrome(true);
            } else {
                let _ = view.focus();
            }
        } else {
            let tab = self.model.active_mut();
            tab.url = url;
            tab.title.clear();
            self.dirty = true;
            self.refresh_tabs();
            self.focus_pending = Some(id);
            self.ensure_active();
        }
    }

    pub(super) fn restore_actual_url(&mut self, id: u64) {
        let url = self.view(id).and_then(|v| v.current_url());
        if let Some(url) = url
            && self.model.apply_source(id, &url)
        {
            self.dirty = true;
            self.refresh_tabs();
        }
        if id == self.current_id() {
            self.update_active_chrome(true);
        }
    }

    pub(super) fn focus_page(&mut self) {
        if let Some(view) = self.active_view() {
            let _ = view.focus();
            self.focus_pending = None;
        } else {
            self.focus_pending = Some(self.current_id());
            self.ensure_active();
        }
    }

    pub(super) fn new_background_tab(&mut self, url: &str) {
        if self.model.new_background_tab(url).is_none() {
            self.status("Достигнут предел числа вкладок.");
            return;
        }
        self.refresh_tabs();
        self.dirty = true;
        // Deliberately leave active CEF, fullscreen and keyboard focus alone.
        self.status("Фоновая вкладка добавлена; загрузится при выборе.");
    }

    pub(super) fn new_tab(&mut self, url: &str, focus_address: bool) {
        let previous = self.current_id();
        self.leave_fullscreen();
        let new = self.model.new_tab(url);
        if previous == new {
            self.status("Достигнут предел числа вкладок.");
            return;
        }
        self.focus_pending = None;
        self.activate(!focus_address);
        if focus_address {
            self.window.focus_address();
        }
    }

    pub(super) fn close_tab(&mut self, id: u64) {
        if self.model.tab(id).is_none() {
            return;
        }
        if self.downloads.active_for_tab(id) {
            self.status(
                "В этой вкладке незавершённая загрузка. Завершите или отмените её в Ctrl+J.",
            );
            self.set_panel(Panel::Downloads);
            return;
        }
        if self.model.tabs.len() == 1 {
            self.request_exit();
            return;
        }
        self.close_browser(id, Reason::Tab, false);
    }

    pub(super) fn close_browser(&mut self, id: u64, reason: Reason, force: bool) {
        let Some(key) = self.key(id) else {
            return;
        };
        match self.life.request_close(key, reason) {
            CloseAction::Close(browser_id) => {
                if let Some(view) = self.views.get(&browser_id) {
                    view.close(force);
                }
            }
            CloseAction::Pending | CloseAction::AlreadyClosing => {}
            CloseAction::Missing => {
                if reason == Reason::Tab {
                    if self.model.tabs.len() == 1 {
                        self.begin_shutdown();
                        return;
                    }
                    let active = self.current_id() == id;
                    self.model.close(id);
                    if active {
                        self.activate(true);
                    } else {
                        self.refresh_tabs();
                        self.dirty = true;
                    }
                }
            }
        }
    }
}
