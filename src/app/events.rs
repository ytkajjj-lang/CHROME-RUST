//! Events orchestration.
use super::*;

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
                            let _ = view.navigate(&t.url);
                        }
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
                                let active = self.current_id() == id;
                                self.model.close(id);
                                if active {
                                    self.activate(true);
                                } else {
                                    self.refresh_tabs();
                                }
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
                        self.audible.remove(&id);
                        if self.focus_pending == Some(id) {
                            self.focus_pending = None;
                        }
                        match closed.reason {
                            Reason::Tab | Reason::External => {
                                if self.model.tabs.len() == 1 {
                                    self.begin_shutdown();
                                } else if !self.life.is_shutting_down() {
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
                    self.refresh_tabs();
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
            BrowserEvent::Audio {
                id,
                generation,
                audible,
            } if self.valid(id, generation) => {
                let changed = if audible {
                    self.audible.insert(id)
                } else {
                    self.audible.remove(&id)
                };
                if changed {
                    self.refresh_tabs();
                }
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
