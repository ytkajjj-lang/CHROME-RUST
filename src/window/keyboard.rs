//! Native shortcuts, visual focus order and panel keyboard scrolling.
use super::*;

impl State {
    pub(super) fn shortcut(&self, key: usize) -> bool {
        let (ctrl, shift, alt) = unsafe {
            (
                GetKeyState(0x11) < 0,
                GetKeyState(0x10) < 0,
                GetKeyState(0x12) < 0,
            )
        };
        let cmd = match (key, ctrl, shift, alt) {
            (0x54, true, true, false) => Command::ReopenTab,
            (0x54, true, false, false) => Command::NewTab,
            (0x57, true, _, false) => Command::CloseActive,
            (0x4c, true, _, false) | (0x75, false, _, false) => Command::FocusAddress,
            (0x09, true, true, false) => Command::PreviousTab,
            (0x09, true, false, false) => Command::NextTab,
            (0x52, true, _, false) | (0x74, false, _, false) => Command::Reload,
            (0x25, false, _, true) => Command::Back,
            (0x27, false, _, true) => Command::Forward,
            (0x4a, true, _, false) => Command::ToggleDownloads,
            (0x48, true, _, false) => Command::ToggleHistory,
            (0x47, true, true, false) => Command::ShowGpuStatus,
            (0xbc, true, false, false) => Command::ToggleSettings,
            (0x44, true, _, false) => Command::ToggleBookmark,
            (0x42, true, _, false) => Command::ToggleBookmarks,
            (0x7a, false, _, false) => Command::ToggleFullscreen,
            (0x1b, false, _, false) if self.full.get() => Command::ExitFullscreen,
            _ => return false,
        };
        self.emit(cmd);
        true
    }
    pub(super) fn scroll_panel(&self, down: bool) {
        self.scroll_panel_rows(down, 1);
    }
    pub(super) fn scroll_panel_rows(&self, down: bool, rows: usize) {
        let old = self.panel_offset.get();
        let focused = unsafe { GetFocus() };
        let was_panel = self.panel_control(focused);
        self.panel_offset.set(if down {
            old.saturating_add(rows)
        } else {
            old.saturating_sub(rows)
        });
        self.relayout();
        // If a focused row has scrolled out of view, retain keyboard control on
        // the first/last visible row instead of losing focus into the host.
        if was_panel && !focusable(focused) {
            let candidates: Vec<_> = if self.panel.get() == Panel::Settings {
                self.settings_handles()
                    .into_iter()
                    .filter(|&h| focusable(h))
                    .collect()
            } else {
                self.panel_rows
                    .borrow()
                    .iter()
                    .flat_map(|r| r.controls.iter().copied())
                    .filter(|&h| focusable(h))
                    .collect()
            };
            let target = if down {
                candidates.first()
            } else {
                candidates.last()
            }
            .copied()
            .unwrap_or_else(|| self.h(ID_PANEL_CLOSE));
            if focusable(target) {
                unsafe {
                    SetFocus(target);
                }
            }
        }
    }
    pub(super) fn panel_control(&self, hwnd: Handle) -> bool {
        [
            ID_PANEL_UP,
            ID_PANEL_DOWN,
            ID_PANEL_CLOSE,
            ID_PANEL_HEADER,
            ID_HISTORY_RECORD,
            ID_HISTORY_CLEAR,
            ID_HISTORY_INFO,
        ]
        .into_iter()
        .any(|id| self.h(id) == hwnd)
            || self.settings_control(hwnd)
            || self
                .panel_rows
                .borrow()
                .iter()
                .any(|r| r.controls.contains(&hwnd))
    }
    pub(super) fn panel_page(&self, down: bool) {
        let line = self.scale(27);
        let heights: Vec<_> = if self.panel.get() == Panel::Settings {
            self.settings_heights().to_vec()
        } else {
            self.panel_rows
                .borrow()
                .iter()
                .map(|r| {
                    if r.controls.len() > 1 {
                        line * 2 + self.scale(3)
                    } else {
                        line + self.scale(3)
                    }
                })
                .collect()
        };
        let view = self.viewport();
        let scroll = layout::panel_scroll(
            &heights,
            view.bottom
                - view.top
                - layout::panel_list_top(self.dpi.get(), self.panel.get() == Panel::History),
            self.panel_offset.get(),
        );
        self.scroll_panel_rows(down, (scroll.end - scroll.start).max(1));
    }
    pub(super) fn move_focus(&self, reverse: bool) {
        // Visual order, not creation-ID order. Disabled/hidden controls do not trap focus.
        let current = unsafe { GetFocus() };
        let mut order: Vec<_> = self
            .tabs
            .borrow()
            .iter()
            .flat_map(|t| [t.hwnd, t.close])
            .collect();
        order.extend(
            [
                ID_TAB_PREV,
                ID_TAB_NEXT,
                ID_NEW,
                ID_BACK,
                ID_FORWARD,
                ID_REFRESH,
                ID_EDIT,
                ID_MARK,
                ID_BOOKMARKS,
                ID_DOWNLOADS,
                ID_HISTORY,
                ID_ADBLOCK,
                ID_EXCEPTION,
                ID_UNLOAD,
                ID_FULL,
                ID_CLOSE,
                ID_SETTINGS_GEAR,
                ID_PANEL_UP,
                ID_PANEL_DOWN,
                ID_PANEL_CLOSE,
                ID_HISTORY_RECORD,
                ID_HISTORY_CLEAR,
                ID_SETTINGS_CHECK,
                ID_SETTINGS_AUTO,
                ID_SETTINGS_RELEASE,
                ID_SETTINGS_GPU,
            ]
            .into_iter()
            .map(|id| self.h(id)),
        );
        order.extend(
            self.panel_rows
                .borrow()
                .iter()
                .flat_map(|r| r.controls.iter().copied()),
        );
        order.retain(|&h| focusable(h));
        if order.is_empty() {
            return;
        }
        let index = match order.iter().position(|&h| h == current) {
            Some(i) if reverse => (i + order.len() - 1) % order.len(),
            Some(i) => (i + 1) % order.len(),
            None if reverse => order.len() - 1,
            None => 0,
        };
        unsafe {
            SetFocus(order[index]);
        }
    }
}

fn focusable(h: Handle) -> bool {
    !h.is_null()
        && unsafe {
            IsWindowEnabled(h) != 0
                && (GetWindowLongPtrW(h, GWL_STYLE) as u32 & (WS_VISIBLE | WS_TABSTOP))
                    == (WS_VISIBLE | WS_TABSTOP)
        }
}
