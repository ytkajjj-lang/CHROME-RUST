//! Commands orchestration.
use super::*;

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
                self.blocker.configure(
                    self.model.prefs.ad_block_enabled,
                    &self.model.prefs.ad_block_exceptions,
                );
                self.dirty = true;
                self.update_active_chrome(false);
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
