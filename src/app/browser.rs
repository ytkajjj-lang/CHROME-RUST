//! Browser/tab generation ownership, navigation, event dispatch and manual resource lifecycle.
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
            &self.model.prefs,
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
        // A queued Resize or creation callback can arrive after minimize.
        // Retain every loaded page at its last real viewport until restore.
        if !self.window.can_layout_surface() {
            return;
        }
        let active = self.current_id();
        if let Some(view) = self.active_view() {
            // The window registry already hides all sibling containers and
            // places the active parent. Do not ShowWindow and resize the same
            // HWND a second (or third) time. CEF remains loaded and unmuted.
            if !self.window.show_tab_container(active, true) && self.window.can_layout_surface() {
                let _ = view.resize(self.local_rect());
            }
        } else {
            // A lazy/creating tab must not display the previous loaded page.
            self.window.hide_tab_containers_except(None);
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
        match parse_input_with_provider(input, &self.model.prefs.search_provider) {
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
            if let Err(e) = view.navigate(&url, &self.model.prefs) {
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
                    self.remove_tab(id);
                }
            }
        }
    }
    pub(super) fn remove_tab(&mut self, id: u64) {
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

impl App {
    pub(super) fn event(&mut self, evt: BrowserEvent) {
        match evt {
            BrowserEvent::Created {
                id,
                generation,
                view,
            } => {
                let key = Key {
                    tab_id: id,
                    generation,
                };
                let browser_id = view.browser_id();
                let initial = self.creating_urls.remove(&key);
                let current = self.key(id) == Some(key);
                match self.life.on_created(key, browser_id, current) {
                    Created::Attach => {
                        // This registered container is already hidden while
                        // creating. sync_views selects and sizes the exact
                        // active view; dormant tabs resize on activation.
                        self.window.show_tab_container(id, false);
                        if let Some(t) = self.model.tab(id)
                            && initial.as_deref() != Some(t.url.as_str())
                        {
                            let _ = view.navigate(&t.url, &self.model.prefs);
                        }
                        self.window.bind_engine_child(id, view.child_hwnd());
                        self.views.insert(browser_id, view);
                        self.sync_views();
                        if self.focus_pending == Some(id) && id == self.current_id() {
                            if let Some(v) = self.active_view() {
                                let _ = v.focus();
                            }
                            self.focus_pending = None;
                        }
                    }
                    Created::Close => {
                        let _ = view.set_visible(false);
                        self.views.insert(browser_id, view);
                        if let Some(v) = self.views.get(&browser_id) {
                            v.close(true);
                        }
                    }
                    Created::IgnoreDuplicate => {}
                }
            }
            BrowserEvent::CreateFailed {
                id,
                generation,
                message,
            } => {
                let key = Key {
                    tab_id: id,
                    generation,
                };
                let reason = match self.life.state(key) {
                    Some(State::Creating { close }) => close,
                    _ => None,
                };
                if self.life.creation_failed(key) {
                    self.creating_urls.remove(&key);
                    if self.key(id) == Some(key) {
                        self.model.set_loaded(id, false);
                        self.window.destroy_tab_container(id);
                        if reason == Some(Reason::Tab) && !self.life.is_shutting_down() {
                            if self.model.tabs.len() == 1 {
                                self.begin_shutdown();
                            } else {
                                self.remove_tab(id);
                            }
                        }
                    }
                    if !self.life.is_shutting_down() {
                        self.status(&format!(
                            "Не удалось создать вкладку: {message}. Нажмите обновить."
                        ));
                    }
                }
            }
            BrowserEvent::ReadyToClose {
                id,
                generation,
                browser_id,
            } => {
                let key = Key {
                    tab_id: id,
                    generation,
                };
                // The native child is owned by this one exact browser; never
                // destroy a tab container for an old callback or a different instance.
                if self.life.live_browser(key) == Some(browser_id) {
                    let _ = self.life.request_close(key, Reason::External);
                }
                if matches!(self.life.state(key),Some(State::Closing{browser_id:b,..}) if b==browser_id)
                    && self.key(id) == Some(key)
                {
                    self.window.destroy_tab_container(id);
                } else if let Some(view) = self.views.get(&browser_id) {
                    let _ = view.finish_close();
                }
            }
            BrowserEvent::BeforeClose {
                id,
                generation,
                browser_id,
            } => {
                let key = Key {
                    tab_id: id,
                    generation,
                };
                if let Some(closed) = self.life.on_before_close(key, browser_id) {
                    self.views.remove(&browser_id);
                    if !closed.orphan && self.key(id) == Some(key) {
                        self.window.destroy_tab_container(id);
                        self.downloads.tab_closed(id);
                        self.model.set_loaded(id, false);
                        if self.focus_pending == Some(id) {
                            self.focus_pending = None;
                        }
                        match closed.reason {
                            Reason::Tab | Reason::External => {
                                if self.model.tabs.len() == 1 {
                                    self.begin_shutdown();
                                } else if !self.life.is_shutting_down() {
                                    self.remove_tab(id);
                                }
                            }
                            Reason::Unload if !self.life.is_shutting_down() => {
                                self.refresh_tabs();
                                if id == self.current_id() {
                                    self.ensure_active();
                                } else {
                                    self.status("Вкладка выгружена.");
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            BrowserEvent::BeforeUnload {
                id,
                generation,
                browser_id,
                callback,
            } => {
                if !callback.is_pending() {
                    return;
                }
                let key = Key {
                    tab_id: id,
                    generation,
                };
                let mut allow = self.life.is_shutting_down()
                    || ask(
                        self.window.hwnd(),
                        "Страница предупреждает о несохранённых изменениях. Продолжить?",
                    );
                if !callback.is_pending() {
                    return;
                }
                // A download can start while a beforeunload modal is open.
                // Protect only the exact pending tab/unload close, not normal
                // navigation or the explicitly confirmed application shutdown.
                if allow
                    && !self.life.is_shutting_down()
                    && self.key(id) == Some(key)
                    && matches!(self.life.state(key), Some(State::Closing { browser_id: closing, reason: Reason::Tab | Reason::Unload }) if closing == browser_id)
                    && self.downloads.active_for_tab(id)
                {
                    allow = false;
                    self.status("Началась загрузка. Закрытие вкладки отменено.");
                }
                if !allow {
                    self.life.cancel_close(key, browser_id);
                    if self.life.is_live(key, browser_id) {
                        self.restore_actual_url(id);
                    }
                }
                callback.cont(i32::from(allow), None);
            }
            BrowserEvent::Source {
                id,
                generation,
                url,
            } if self.valid(id, generation) => {
                if self.model.apply_source(id, &url) {
                    self.dirty = true;
                    self.refresh_tabs();
                }
                if id == self.current_id() {
                    self.update_active_chrome(false);
                }
            }
            BrowserEvent::Title {
                id,
                generation,
                title,
            } if self.valid(id, generation) => {
                if let Some(t) = self.model.tab_mut(id)
                    && t.transient_address.is_none()
                    && t.title != title
                {
                    t.title = title;
                    self.dirty = true;
                    self.refresh_tab(id);
                }
            }
            BrowserEvent::NavState {
                id,
                generation,
                back,
                forward,
            } if self.valid(id, generation) => {
                if let Some(t) = self.model.tab_mut(id) {
                    t.can_go_back = back;
                    t.can_go_forward = forward;
                }
                if id == self.current_id() {
                    self.window.set_nav(back, forward);
                }
            }
            BrowserEvent::NavigationCompleted {
                id,
                generation,
                success,
                message,
            } if self.valid(id, generation) => {
                if id == self.current_id() {
                    if success {
                        self.status("Готово.");
                    } else if !message.is_empty() {
                        self.restore_actual_url(id);
                        self.status(&format!("Ошибка загрузки: {message}. Нажмите обновить."));
                    } else {
                        self.restore_actual_url(id);
                        self.status("Переход завершён или отменён.");
                    }
                }
            }
            BrowserEvent::Committed {
                id,
                generation,
                browser_id,
                url,
                title,
                committed_at,
            } if self.valid(id, generation)
                && self.life.live_browser(Key {
                    tab_id: id,
                    generation,
                }) == Some(browser_id) =>
            {
                self.record_history(&url, &title, committed_at);
            }
            BrowserEvent::FocusBoundary {
                id,
                generation,
                reverse,
            } if self.valid(id, generation) && id == self.current_id() && !self.fullscreen => {
                self.focus_pending = None;
                self.window.focus_from_page(reverse);
            }
            BrowserEvent::Fullscreen {
                id,
                generation,
                full,
            } if self.valid(id, generation) => {
                if id == self.current_id() {
                    self.set_fullscreen(full);
                }
            }
            BrowserEvent::Popup {
                id,
                generation,
                url,
                background,
            } if self.valid(id, generation) => {
                if !self.life.is_shutting_down() && is_allowed_navigation_url(&url) {
                    if background {
                        self.new_background_tab(&url);
                    } else {
                        self.new_tab(&url, false);
                    }
                } else {
                    self.status("Неподдерживаемая ссылка в новом окне заблокирована.");
                }
            }
            BrowserEvent::ProcessFailed {
                id,
                generation,
                message,
            } if self.valid(id, generation) => {
                self.status(&format!(
                    "Процесс страницы завершился: {message}. Нажмите обновить."
                ));
                // CEF can recreate a renderer on explicit Reload; don't replay forms automatically.
            }
            _ => {}
        }
    }
}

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
