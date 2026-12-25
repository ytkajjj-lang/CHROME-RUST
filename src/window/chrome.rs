//! Native control placement and initialization.
use super::*;

impl State {
    pub(super) fn place(&self, h: Handle, x: i32, y: i32, width: i32, height: i32, visible: bool) {
        if h.is_null() {
            return;
        }
        unsafe {
            if visible && width > 0 && height > 0 {
                MoveWindow(h, x, y, width, height, 1);
                ShowWindow(h, SW_SHOWNOACTIVATE);
            } else {
                self.clear_hover(h);
                ShowWindow(h, SW_HIDE);
            }
        }
    }
    pub(super) fn place_box(&self, h: Handle, r: layout::BoxPx, visible: bool) {
        self.place(h, r.x, r.y, r.w, r.h, visible && r.usable());
    }
    pub(super) fn geometry(&self) -> layout::ChromeLayout {
        let r = rect(self.hwnd.get());
        layout::chrome_layout(
            r.right,
            r.bottom,
            self.dpi.get(),
            self.full.get(),
            self.panel.get() != Panel::None,
        )
    }
    pub(super) fn viewport(&self) -> RECT {
        let r = self.geometry().viewport;
        RECT {
            left: r.x,
            top: r.y,
            right: r.x + r.w,
            bottom: r.y + r.h,
        }
    }
    pub(super) fn panel_rows_top(&self) -> i32 {
        if self.panel.get() == Panel::Bookmarks {
            self.scale(74)
        } else {
            layout::panel_list_top(self.dpi.get(), self.panel.get() == Panel::History)
        }
    }
    pub(super) fn relayout(&self) {
        let r = rect(self.hwnd.get());
        let s = |n| self.scale(n);
        let full = self.full.get();
        let w = r.right.max(0);
        let h = r.bottom.max(0);
        let layout = self.geometry();
        let tabs: Vec<_> = self
            .tabs
            .borrow()
            .iter()
            .map(|t| (t.id, t.hwnd, t.close))
            .collect();
        let active_idx = tabs
            .iter()
            .position(|t| Some(t.0) == self.active.get())
            .unwrap_or(0);
        let tab_layout = layout::tab_layout(w, h, self.dpi.get(), tabs.len(), active_idx);
        for (i, &(_, tab, close)) in tabs.iter().enumerate() {
            if !full && let Some((a, b)) = tab_layout.tab(i) {
                self.place_box(tab, a, true);
                self.place_box(close, b, true);
                continue;
            }
            self.place_box(tab, Default::default(), false);
            self.place_box(close, Default::default(), false);
        }
        self.place_box(self.h(ID_TAB_PREV), tab_layout.previous, !full);
        self.place_box(self.h(ID_TAB_NEXT), tab_layout.next, !full);
        self.place_box(self.h(ID_NEW), tab_layout.new_tab, !full);
        for (id, r) in [ID_BACK, ID_FORWARD, ID_REFRESH]
            .into_iter()
            .zip(layout.nav)
        {
            self.place_box(self.h(id), r, !full);
        }
        self.place_box(self.h(ID_EDIT), layout.address, !full);
        let right = [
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
        ];
        for (id, r) in right.into_iter().zip(layout.tools) {
            self.place_box(self.h(id), r, !full);
        }
        self.place_box(self.h(ID_STATUS), layout.status, !full);
        let view = self.viewport();
        let panel_on = !full && self.panel.get() != Panel::None;
        let panel_w = w - view.right;
        let control_w = s(26).min((panel_w - s(12)).max(0) / 4);
        let control_gap = s(3);
        let close_x = w - s(7) - control_w;
        let down_x = close_x - control_gap - control_w;
        let up_x = down_x - control_gap - control_w;
        self.place(
            self.h(ID_PANEL_HEADER),
            view.right + s(8),
            view.top + s(5),
            (up_x - view.right - s(11)).max(0),
            s(28),
            panel_on,
        );
        self.place(
            self.h(ID_PANEL_UP),
            up_x,
            view.top + s(5),
            control_w,
            s(25),
            panel_on,
        );
        self.place(
            self.h(ID_PANEL_DOWN),
            down_x,
            view.top + s(5),
            control_w,
            s(25),
            panel_on,
        );
        self.place(
            self.h(ID_PANEL_CLOSE),
            close_x,
            view.top + s(5),
            control_w,
            s(25),
            panel_on,
        );
        let history = panel_on && self.panel.get() == Panel::History;
        let button_space = (panel_w - s(17)).max(0);
        let record_width = button_space * 3 / 5;
        let clear_width = (button_space - record_width).max(0);
        self.place(
            self.h(ID_HISTORY_RECORD),
            view.right + s(7),
            view.top + s(38),
            record_width,
            s(30),
            history,
        );
        self.place(
            self.h(ID_HISTORY_CLEAR),
            view.right + s(7) + record_width + s(3),
            view.top + s(38),
            clear_width,
            s(30),
            history,
        );
        self.place(
            self.h(ID_HISTORY_INFO),
            view.right + s(8),
            view.top + s(71),
            (panel_w - s(16)).max(0),
            s(20),
            history,
        );
        let bookmarks = panel_on && self.panel.get() == Panel::Bookmarks;
        let page_width = s(30).min((panel_w - s(14)).max(0) / 4);
        self.place(
            self.h(ID_BOOKMARK_PAGE_PREV),
            view.right + s(7),
            view.top + s(38),
            page_width,
            s(30),
            bookmarks,
        );
        self.place(
            self.h(ID_BOOKMARK_PAGE_NEXT),
            w - s(7) - page_width,
            view.top + s(38),
            page_width,
            s(30),
            bookmarks,
        );
        self.place(
            self.h(ID_BOOKMARK_PAGE_INFO),
            view.right + s(10) + page_width,
            view.top + s(42),
            (panel_w - s(20) - 2 * page_width).max(0),
            s(22),
            bookmarks,
        );
        let settings = panel_on && self.panel.get() == Panel::Settings;
        self.place_settings(settings, view);
        if settings {
            unsafe {
                InvalidateRect(self.hwnd.get(), ptr::null(), 1);
            }
            return;
        }
        let rows: Vec<_> = self
            .panel_rows
            .borrow()
            .iter()
            .map(|r| r.controls.clone())
            .collect();
        let line = s(27);
        let heights: Vec<_> = rows
            .iter()
            .map(|r| {
                if r.len() > 1 {
                    line * 2 + s(3)
                } else {
                    line + s(3)
                }
            })
            .collect();
        let mut y = view.top + self.panel_rows_top();
        let scroll = layout::panel_scroll(&heights, view.bottom - y, self.panel_offset.get());
        self.panel_offset.set(scroll.start);
        unsafe {
            EnableWindow(self.h(ID_PANEL_UP), i32::from(scroll.start > 0));
            EnableWindow(
                self.h(ID_PANEL_DOWN),
                i32::from(scroll.start < scroll.max_start),
            );
        }
        for (index, controls) in rows.into_iter().enumerate() {
            let visible = panel_on && (scroll.start..scroll.end).contains(&index);
            if let Some(first) = controls.first() {
                self.place(
                    *first,
                    view.right + s(7),
                    y,
                    (panel_w - s(14)).max(0),
                    line,
                    visible,
                );
            }
            if controls.len() > 1 {
                let bw = (panel_w - s(14)).max(0) / (controls.len() as i32 - 1);
                let mut x = view.right + s(7);
                for &c in &controls[1..] {
                    self.place(c, x, y + line, bw - s(2), line, visible);
                    x += bw;
                }
            }
            if visible {
                y += heights[index];
            }
        }
        unsafe {
            InvalidateRect(self.hwnd.get(), ptr::null(), 1);
        }
    }
    pub(super) fn init(&self) -> Result<()> {
        let edit = self.create(ID_EDIT, "EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL, None)?;
        // Single-line native edit remains editable/accessible; an empty address has a useful cue.
        unsafe {
            SendMessageW(
                edit,
                EM_SETCUEBANNER,
                0,
                wide("Введите адрес или запрос").as_ptr() as isize,
            );
        }
        self.create(ID_STATUS, "STATIC", "Готово", 0, None)?;
        self.create(ID_PANEL_HEADER, "STATIC", "", 0, None)?;
        self.create(ID_HISTORY_INFO, "STATIC", "", 0, None)?;
        for (id, label, glyph, command) in [
            (ID_BACK, "Назад (Alt+←)", "←", Some(Command::Back)),
            (ID_FORWARD, "Вперёд (Alt+→)", "→", Some(Command::Forward)),
            (ID_REFRESH, "Обновить (Ctrl+R)", "↻", Some(Command::Reload)),
            (ID_NEW, "Новая вкладка (Ctrl+T)", "+", Some(Command::NewTab)),
            (
                ID_CLOSE,
                "Закрыть активную вкладку (Ctrl+W)",
                "×",
                Some(Command::CloseActive),
            ),
            (
                ID_MARK,
                "Добавить или убрать закладку (Ctrl+D)",
                "☆",
                Some(Command::ToggleBookmark),
            ),
            (
                ID_BOOKMARKS,
                "Закладки (Ctrl+B)",
                "☰",
                Some(Command::ToggleBookmarks),
            ),
            (
                ID_DOWNLOADS,
                "Загрузки (Ctrl+J)",
                "↓",
                Some(Command::ToggleDownloads),
            ),
            (
                ID_HISTORY,
                "История (Ctrl+H)",
                "◷",
                Some(Command::ToggleHistory),
            ),
            (
                ID_HISTORY_RECORD,
                "Запись истории выключена",
                "Запись: выкл.",
                Some(Command::ToggleHistoryRecording),
            ),
            (
                ID_HISTORY_CLEAR,
                "Очистить всю историю",
                "Очистить",
                Some(Command::ClearHistory),
            ),
            (
                ID_ADBLOCK,
                "Блокировка рекламы",
                "AD",
                Some(Command::ToggleAdBlock),
            ),
            (
                ID_EXCEPTION,
                "Исключение для текущего сайта",
                "EX",
                Some(Command::ToggleSiteException),
            ),
            (
                ID_UNLOAD,
                "Выгрузить активную вкладку",
                "Zz",
                Some(Command::UnloadActive),
            ),
            (
                ID_FULL,
                "Полноэкранный режим (F11)",
                "□",
                Some(Command::ToggleFullscreen),
            ),
            (ID_PANEL_CLOSE, "Закрыть боковую панель", "×", None),
            (
                ID_TAB_PREV,
                "Предыдущая вкладка (Ctrl+Shift+Tab)",
                "‹",
                Some(Command::PreviousTab),
            ),
            (
                ID_TAB_NEXT,
                "Следующая вкладка (Ctrl+Tab)",
                "›",
                Some(Command::NextTab),
            ),
            (ID_PANEL_UP, "Прокрутить панель вверх", "↑", None),
            (ID_PANEL_DOWN, "Прокрутить панель вниз", "↓", None),
        ] {
            self.named_button(id, label, glyph, command)?;
        }
        self.named_button(
            ID_SETTINGS_GEAR,
            "Настройки (Ctrl+,)",
            "⚙",
            Some(Command::ToggleSettings),
        )?;
        self.named_button(
            ID_BOOKMARK_PAGE_PREV,
            "Предыдущая страница закладок",
            "‹",
            None,
        )?;
        self.named_button(
            ID_BOOKMARK_PAGE_NEXT,
            "Следующая страница закладок",
            "›",
            None,
        )?;
        self.create(ID_BOOKMARK_PAGE_INFO, "STATIC", "0 закладок", 0, None)?;
        self.init_settings()?;
        self.relayout();
        Ok(())
    }
}
