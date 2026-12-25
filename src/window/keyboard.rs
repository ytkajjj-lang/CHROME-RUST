//! Native shortcuts, visual focus order and panel keyboard scrolling.
use super::*;

impl State {
    pub(super) fn modifiers(&self) -> (bool, bool, bool) {
        unsafe {
            (
                GetKeyState(0x11) < 0,
                GetKeyState(0x10) < 0,
                GetKeyState(0x12) < 0,
            )
        }
    }
    pub(super) fn shortcut(&self, key: usize, lparam: isize) -> bool {
        let (ctrl, shift, alt) = self.modifiers();
        let Some(command) = shortcuts::dispatch(key, ctrl, shift, alt, self.full.get(), lparam)
        else {
            return false;
        };
        if let Some(command) = command {
            self.emit(command);
        }
        true
    }
    pub(super) fn shortcut_char(&self, ch: usize) -> bool {
        let (ctrl, shift, alt) = self.modifiers();
        if !ctrl || alt {
            return false;
        }
        let key = match ch {
            2 => 0x42,
            4 => 0x44,
            7 => 0x47,
            8 if unsafe { GetKeyState(0x48) < 0 } => 0x48,
            10 => 0x4a,
            12 => 0x4c,
            18 => 0x52,
            20 => 0x54,
            23 => 0x57,
            0x2c if unsafe { GetKeyState(0xbc) < 0 } => 0xbc,
            _ => return false,
        };
        shortcuts::command(key, ctrl, shift, alt, self.full.get(), false).is_some()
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
                self.settings_scroll_handles()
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
            ID_BOOKMARK_PAGE_PREV,
            ID_BOOKMARK_PAGE_NEXT,
            ID_BOOKMARK_PAGE_INFO,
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
        let line = self.scale(32);
        let heights: Vec<_> = if self.panel.get() == Panel::Settings {
            self.settings_heights()
        } else {
            self.panel_rows
                .borrow()
                .iter()
                .map(|r| {
                    if r.controls.len() > 1 {
                        line * 2 + self.scale(4)
                    } else {
                        line + self.scale(4)
                    }
                })
                .collect()
        };
        let view = self.viewport();
        let scroll = layout::panel_scroll(
            &heights,
            if self.panel.get() == Panel::Settings {
                self.settings_scroll_room()
            } else {
                view.bottom - view.top - self.panel_rows_top()
            },
            self.panel_offset.get(),
        );
        self.scroll_panel_rows(down, (scroll.end - scroll.start).max(1));
    }
    pub(super) fn move_focus(&self, reverse: bool) {
        // Visual order, not creation-ID order. Disabled/hidden controls do not trap focus.
        let current = unsafe { GetFocus() };
        if self.settings_focus_step(current, reverse) {
            return;
        }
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
                ID_WINDOW_MIN,
                ID_WINDOW_MAX,
                ID_WINDOW_CLOSE,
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
                ID_BOOKMARK_PAGE_PREV,
                ID_BOOKMARK_PAGE_NEXT,
            ]
            .into_iter()
            .map(|id| self.h(id)),
        );
        if self.panel.get() == Panel::Settings {
            order.extend(self.settings_handles());
        }
        order.extend(
            self.panel_rows
                .borrow()
                .iter()
                .flat_map(|r| r.controls.iter().copied()),
        );
        order.retain(|&h| focusable(h));
        let current_index = order.iter().position(|&h| h == current);
        let index = shortcuts::focus_step(order.len(), current_index, reverse);
        if let Some(i) = index {
            unsafe {
                SetFocus(order[i]);
            }
        } else {
            self.emit(Command::FocusContent);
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

impl Window {
    pub fn focus_from_page(&self, reverse: bool) {
        self.state.move_focus(reverse);
    }

    pub fn focus_panel(&self) {
        let s = &self.state;
        if s.full.get() || s.panel.get() == Panel::None {
            return;
        }
        let candidates: Vec<_> = match s.panel.get() {
            Panel::Settings => s.settings_handles(),
            Panel::History => vec![s.h(ID_HISTORY_RECORD), s.h(ID_HISTORY_CLEAR)],
            _ => s
                .panel_rows
                .borrow()
                .iter()
                .flat_map(|r| r.controls.iter().copied())
                .collect(),
        };
        let target = candidates
            .into_iter()
            .find(|&h| focusable(h))
            .unwrap_or_else(|| s.h(ID_PANEL_CLOSE));
        if focusable(target) {
            unsafe {
                SetFocus(target);
            }
        }
    }
}
