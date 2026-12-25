//! Native chrome state, commands and periodic work; no direct renderer data extraction.
use super::*;

impl App {
    pub(super) fn refresh_tabs(&self) {
        let tabs: Vec<_> = self
            .model
            .tabs
            .iter()
            .map(|t| TabView {
                id: t.id,
                title: Self::tab_label(t),
            })
            .collect();
        self.window.set_tabs(&tabs, Some(self.current_id()));
    }

    fn tab_label(t: &crate::model::Tab) -> String {
        if let Some(identity) = t.transient_address {
            identity.to_owned()
        } else if t.title.is_empty() {
            display_url(&t.url)
        } else {
            t.title.clone()
        }
    }

    pub(super) fn refresh_tab(&self, id: u64) {
        if let Some(t) = self.model.tab(id)
            && !self.window.patch_tab_title(id, &Self::tab_label(t))
        {
            self.refresh_tabs();
        }
    }

    pub(super) fn refresh_bookmarks(&self) {
        if self.panel != Panel::Bookmarks {
            return;
        }
        let bookmarks: Vec<_> = self
            .model
            .bookmarks
            .iter()
            .map(|b| (b.title.clone(), b.url.clone()))
            .collect();
        self.window.set_bookmarks(&bookmarks);
    }

    pub(super) fn update_active_chrome(&self, force: bool) {
        let t = self.model.active();
        let address = t
            .transient_address
            .map(str::to_owned)
            .unwrap_or_else(|| display_url(&t.url));
        if force {
            self.window.force_address(&address);
        } else {
            self.window.set_address(&address);
        }
        self.window.set_nav(t.can_go_back, t.can_go_forward);
        self.window.set_bookmarked(self.model.is_bookmarked(&t.url));
        let site = host_of(&t.url);
        let excepted = site.is_some_and(|s| self.model.prefs.ad_block_exceptions.contains(&s));
        self.window
            .set_adblock(self.model.prefs.ad_block_enabled, excepted);
    }

    pub(super) fn toggle_panel(&mut self, target: Panel) {
        // A panel retained beneath fullscreen is not currently visible.
        // Opening it must first leave fullscreen, not toggle the hidden panel off.
        let panel = if self.panel == target && !self.fullscreen {
            Panel::None
        } else {
            target
        };
        self.set_panel(panel);
    }

    pub(super) fn set_panel(&mut self, panel: Panel) {
        // Toolbar commands remain useful when entered from a fullscreen page:
        // make the requested panel visible instead of toggling a hidden panel.
        if panel != Panel::None && self.fullscreen {
            self.leave_fullscreen();
        }
        if self.panel == Panel::Settings && panel != Panel::Settings {
            // Preview is reversible chrome-only state. Closing settings cannot persist it.
            let _ = self.window.set_theme(self.model.prefs.theme);
        }
        self.panel = panel;
        self.window.set_panel(panel);
        if panel == Panel::Downloads {
            self.window.set_downloads(&self.downloads.poll());
        }
        if panel == Panel::Bookmarks {
            self.refresh_bookmarks();
        }
        if panel == Panel::History {
            self.refresh_history();
        }
        if panel == Panel::Settings {
            self.window.set_preferences(&self.model.prefs);
            self.refresh_settings();
        }
        self.sync_views();
        if panel == Panel::None {
            self.focus_page();
        } else {
            // A late CEF OnAfterCreated must not take focus from a user-opened panel.
            self.focus_pending = None;
            self.window.focus_panel();
        }
    }

    pub(super) fn set_fullscreen(&mut self, value: bool) {
        if self.fullscreen == value {
            return;
        }
        self.fullscreen = value;
        self.window.set_fullscreen(value);
        self.sync_views();
    }

    pub(super) fn leave_fullscreen(&mut self) {
        if !self.fullscreen {
            return;
        }
        if let Some(v) = self.active_view() {
            let _ = v.exit_fullscreen();
        }
        self.set_fullscreen(false);
    }

    pub(super) fn toggle_site_exception(&mut self) {
        let Some(site) = host_of(&self.model.active().url) else {
            self.status("Для этой страницы нет домена.");
            return;
        };
        let list = &mut self.model.prefs.ad_block_exceptions;
        let added = if let Some(i) = list.iter().position(|v| v == &site) {
            list.remove(i);
            false
        } else {
            if list.len() >= 1024 {
                self.status("Список исключений заполнен.");
                return;
            }
            list.push(site);
            true
        };
        self.refresh_filter();
        self.status(if added {
            "Сайт добавлен в исключения; перезагрузите страницу."
        } else {
            "Сайт удалён из исключений; перезагрузите страницу."
        });
    }
    pub(super) fn refresh_filter(&mut self) {
        self.blocker.configure(
            self.model.prefs.ad_block_enabled,
            &self.model.prefs.ad_block_exceptions,
        );
        self.dirty = true;
        self.update_active_chrome(false);
    }
}

impl App {
    pub(super) fn tick(&mut self) {
        // Maintain progress/cleanup regardless of panel visibility, but do not
        // allocate or format all download rows while the panel is closed.
        if self.panel == Panel::Downloads {
            if let Some(views) = self.downloads.poll_changed() {
                self.window.set_downloads(&views);
            }
        } else {
            self.downloads.maintain();
        }
        if let Some(notice) = self.downloads.take_notice() {
            self.status(notice);
        }
        self.tick_updates();
        self.tick_privacy();
        while let Ok(result) = self.writer.reports.try_recv() {
            if let Err(e) = result {
                self.status(&format!("Не удалось сохранить сессию: {e}"));
                self.dirty = true;
            }
        }
        if self.dirty
            && self.last_save.elapsed() >= Duration::from_secs(2)
            && self.writer.offer(&self.model)
        {
            self.dirty = false;
            self.last_save = Instant::now();
        }
    }

    pub(super) fn command(&mut self, cmd: Command) {
        match cmd {
            Command::NewTab => self.new_tab(BLANK_URL, true),
            Command::CloseTab(id) => self.close_tab(id),
            Command::CloseActive => self.close_tab(self.current_id()),
            Command::SelectTab(id) => {
                if id != self.current_id() && self.model.tab(id).is_some() {
                    self.leave_fullscreen();
                    self.model.select(id);
                    self.activate(true);
                }
            }
            Command::NextTab => {
                self.leave_fullscreen();
                self.model.cycle(true);
                self.activate(true);
            }
            Command::PreviousTab => {
                self.leave_fullscreen();
                self.model.cycle(false);
                self.activate(true);
            }
            Command::ReopenTab => {
                self.leave_fullscreen();
                if self.model.reopen().is_some() {
                    self.activate(true);
                }
            }
            Command::Navigate(url) => self.navigate(&url),
            Command::FocusAddress => {
                self.leave_fullscreen();
                self.focus_pending = None;
                self.window.focus_address();
            }
            Command::FocusContent => {
                self.focus_page();
            }
            Command::Back => {
                if let Some(v) = self.active_view()
                    && let Err(e) = v.go_back()
                {
                    self.status(&e.to_string());
                }
            }
            Command::Forward => {
                if let Some(v) = self.active_view()
                    && let Err(e) = v.go_forward()
                {
                    self.status(&e.to_string());
                }
            }
            Command::Reload => {
                if let Some(v) = self.active_view() {
                    if let Err(e) = v.reload() {
                        self.status(&e.to_string());
                    }
                } else {
                    self.ensure_active();
                }
            }
            Command::ToggleDownloads => self.toggle_panel(Panel::Downloads),
            Command::ToggleBookmarks => self.toggle_panel(Panel::Bookmarks),
            Command::ToggleHistory => self.toggle_panel(Panel::History),
            Command::ToggleHistoryRecording => self.toggle_history_recording(),
            Command::ClearHistory => self.clear_history(),
            Command::OpenHistory(url) => self.open_history(url),
            Command::ToggleBookmark => {
                let t = self.model.active();
                let (u, title) = (t.url.clone(), t.title.clone());
                use crate::model::BookmarkChange;
                let result = self.model.bookmark_change(&u, &title);
                if matches!(result, BookmarkChange::Added | BookmarkChange::Removed) {
                    self.dirty = true;
                    self.refresh_bookmarks();
                    self.update_active_chrome(false);
                }
                self.status(match result {
                    BookmarkChange::Added => "Закладка добавлена.",
                    BookmarkChange::Removed => "Закладка удалена.",
                    BookmarkChange::InvalidAddress => "Этот адрес не подходит для закладки.",
                    BookmarkChange::AtCapacity => "Достигнут предел закладок. Удалите ненужную.",
                });
            }
            Command::OpenBookmarkUrl(url) => {
                // The exact clicked URL remains correct if rows reorder while
                // a native command is pending. Never target a stale index.
                if self.model.bookmarks.iter().any(|b| b.url == url) {
                    self.navigate_url(url);
                }
            }
            Command::ToggleAdBlock => {
                self.model.prefs.ad_block_enabled = !self.model.prefs.ad_block_enabled;
                self.refresh_filter();
                self.status(if self.model.prefs.ad_block_enabled {
                    "Фильтр запросов включён. Перезагрузите страницу."
                } else {
                    "Фильтр запросов отключён."
                });
            }
            Command::ToggleSiteException => self.toggle_site_exception(),
            Command::UnloadActive => self.unload_active(),
            Command::ToggleFullscreen => {
                if self.fullscreen {
                    self.leave_fullscreen();
                } else {
                    self.set_fullscreen(true);
                }
            }
            Command::ExitFullscreen => self.leave_fullscreen(),
            Command::ShowGpuStatus => self.show_gpu_status(),
            Command::ToggleSettings => self.toggle_panel(Panel::Settings),
            Command::CheckUpdates => self.start_update_check(true),
            Command::ToggleAutoUpdateCheck => self.toggle_startup_update_check(),
            Command::OpenUpdateRelease => self.open_verified_update(),
            Command::SelectSearch(provider) => self.set_search(provider),
            Command::ApplyCustomSearch => {
                match crate::navigation::SearchProvider::custom(&self.window.custom_search_input())
                {
                    Ok(provider) => self.set_search(provider),
                    Err(e) => self.status(&e.to_string()),
                }
            }
            Command::ThemePreset(light) => {
                let theme = if light {
                    crate::model::ThemePalette::light()
                } else {
                    crate::model::ThemePalette::default()
                };
                self.window.stage_theme(&theme);
                self.status("Цвета подготовлены. Предпросмотр или Применить.");
            }
            Command::PreviewTheme => self.apply_theme(false),
            Command::ApplyTheme => self.apply_theme(true),
            Command::CancelTheme => {
                let theme = self.model.prefs.theme;
                match self.window.set_theme(theme) {
                    Ok(()) => {
                        self.window.stage_theme(&theme);
                        self.status("Предпросмотр отменён.");
                    }
                    Err(e) => self.status(&e.to_string()),
                }
            }
            Command::ImportTheme => self.import_theme(),
            Command::ExportTheme => self.export_theme(),
            Command::ShowPageSecurity => self.show_page_security(),
            Command::ClearCookies => self.clear_privacy(true),
            Command::ClearHttpCache => self.clear_privacy(false),
            Command::OpenDevTools => self.open_devtools(),
            Command::PauseDownload(id) => {
                if let Err(e) = self.downloads.pause(id) {
                    self.status(&e.to_string());
                }
            }
            Command::ResumeDownload(id) => {
                if let Err(e) = self.downloads.resume(id) {
                    self.status(&e.to_string());
                }
            }
            Command::CancelDownload(id) => {
                if let Err(e) = self.downloads.cancel(id) {
                    self.status(&e.to_string());
                }
            }
            Command::OpenDownloadFolder(id) => self.open_completed_download_folder(id),
            Command::Resize => self.sync_views(),
            Command::Tick => self.tick(),
            Command::CloseWindow => self.request_exit(),
        }
    }
}
