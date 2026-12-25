//! Chrome orchestration.
use super::*;

impl App {
    pub(super) fn refresh_tabs(&self) {
        let tabs: Vec<_> = self
            .model
            .tabs
            .iter()
            .map(|t| TabView {
                id: t.id,
                title: if let Some(identity) = t.transient_address {
                    identity.to_owned()
                } else if t.title.is_empty() {
                    display_url(&t.url)
                } else {
                    t.title.clone()
                },
                audible: self.audible.contains(&t.id),
            })
            .collect();
        self.window.set_tabs(&tabs, Some(self.current_id()));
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
        self.blocker.configure(
            self.model.prefs.ad_block_enabled,
            &self.model.prefs.ad_block_exceptions,
        );
        self.dirty = true;
        self.update_active_chrome(false);
        self.status(if added {
            "Сайт добавлен в исключения; перезагрузите страницу."
        } else {
            "Сайт удалён из исключений; перезагрузите страницу."
        });
    }
}
