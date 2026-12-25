//! Native control placement and initialization.
use super::*;

impl State {
    pub(super) fn forget_placement(&self, h: Handle) {
        self.placement_epoch
            .set(self.placement_epoch.get().wrapping_add(1));
        self.placements.borrow_mut().remove(&h);
    }
    pub(super) fn invalidate_placements(&self) {
        self.placement_epoch
            .set(self.placement_epoch.get().wrapping_add(1));
        self.placements.borrow_mut().clear();
        self.painted_layout.set(None);
    }
    /// A native child is changed only when its requested geometry/visibility
    /// differs from the last successful operation. Do not retain a RefCell
    /// borrow across SetWindowPos: it may synchronously dispatch messages.
    pub(super) fn apply_placement(&self, h: Handle, requested: layout::ChildPlacement) {
        if h.is_null() {
            return;
        }
        let old = self
            .placements
            .borrow()
            .get(&h)
            .copied()
            .unwrap_or_default();
        let Some(change) = old.plan(requested) else {
            return;
        };
        self.forget_placement(h);
        let epoch = self.placement_epoch.get();
        let r = change.rect.unwrap_or_default();
        let flags = match change.visible {
            Some(true) => SWP_SHOWWINDOW,
            Some(false) => {
                self.clear_hover(h);
                SWP_HIDEWINDOW | SWP_NOSIZE | SWP_NOMOVE
            }
            None => 0,
        };
        // clear_hover can call Win32 synchronously. A destruction or placement
        // in that nested call invalidates the previously selected HWND/state.
        if self.placement_epoch.get() != epoch {
            return;
        }
        let placed = unsafe {
            SetWindowPos(
                h,
                NULL,
                r.x,
                r.y,
                r.w,
                r.h,
                SWP_NOZORDER | SWP_NOACTIVATE | flags,
            )
        } != 0;
        // A reentrant native destruction, DPI change or second placement may
        // have invalidated this operation; leave it unknown for the next layout.
        if placed && self.placement_epoch.get() == epoch {
            self.placements.borrow_mut().insert(h, requested);
        } else {
            self.placements.borrow_mut().remove(&h);
        }
    }
    pub(super) fn place(&self, h: Handle, x: i32, y: i32, width: i32, height: i32, visible: bool) {
        let r = layout::BoxPx {
            x,
            y,
            w: width,
            h: height,
        };
        self.place_box(h, r, visible);
    }
    pub(super) fn place_box(&self, h: Handle, r: layout::BoxPx, visible: bool) {
        self.apply_placement(
            h,
            if visible && r.usable() {
                layout::ChildPlacement::Shown(r)
            } else {
                layout::ChildPlacement::Hidden
            },
        );
    }
    fn chrome_background(&self, geometry: layout::ChromeLayout) {
        let desired = Some((geometry, self.dpi.get()));
        if self.painted_layout.get() != desired
            && unsafe { InvalidateRect(self.hwnd.get(), ptr::null(), 1) } != 0
        {
            self.painted_layout.set(desired);
        }
    }
    // WM_SIZE for a verified native tab container also occurs inside Win32's
    // interactive sizing loop. Resize only its previously bound child with
    // native geometry calls; never pump CEF recursively or show a hidden tab.
    pub(super) fn resize_engine_child(&self, parent: Handle) -> bool {
        if unsafe { IsIconic(self.hwnd.get()) } != 0 {
            return false;
        }
        let child = self.engine_children.borrow().get(&parent).copied();
        let Some(child) = child else {
            return false;
        };
        if unsafe { IsWindow(parent) == 0 || IsWindow(child) == 0 || GetParent(child) != parent } {
            return false;
        }
        let target = rect(parent);
        if target.right <= 0 || target.bottom <= 0 {
            return false;
        }
        // CEF may have already sized the widget; avoid a redundant native write.
        use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
        let mut a = RECT::default();
        let mut b = RECT::default();
        if unsafe { GetWindowRect(HWND(parent), &mut a) }.is_ok()
            && unsafe { GetWindowRect(HWND(child), &mut b) }.is_ok()
            && b.left == a.left
            && b.top == a.top
            && b.right - b.left == target.right
            && b.bottom - b.top == target.bottom
        {
            return true;
        }

        // Child positioning is local to the container; SetWindowPos with no
        // activation/z-order/visibility changes preserves site focus and media.
        unsafe {
            SetWindowPos(
                child,
                NULL,
                0,
                0,
                target.right,
                target.bottom,
                SWP_NOACTIVATE | SWP_NOZORDER,
            ) != 0
        }
    }
    pub(super) fn layout_active_surface(&self, viewport: layout::BoxPx) {
        if !layout::surface_layout_allowed(unsafe { IsIconic(self.hwnd.get()) != 0 }, viewport) {
            return;
        }
        let Some(id) = self.active.get() else {
            return;
        };
        let current = self.containers.borrow().get(&id).copied();
        let Some(parent) = current else {
            return;
        };
        let was_shown = match self.placements.borrow().get(&parent) {
            Some(layout::ChildPlacement::Shown(_)) => true,
            Some(layout::ChildPlacement::Hidden) => false,
            // DPI invalidation discards geometry but not the container's actual
            // visibility. Inspect only this registered child, never reveal a
            // lazy window whose WS_VISIBLE bit was not set by the App.
            None | Some(layout::ChildPlacement::Unknown) => unsafe {
                IsWindow(parent) != 0
                    && GetWindowLongPtrW(parent, GWL_STYLE) as u32 & WS_VISIBLE != 0
            },
        };
        // Never reveal a creating/lazy tab. The normal App lifecycle remains
        // sole authority to show it once OnAfterCreated is accepted.
        if was_shown && self.engine_children.borrow().contains_key(&parent) {
            self.apply_placement(parent, layout::ChildPlacement::Shown(viewport));
        }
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
        if self.panel.get() == Panel::Settings {
            self.settings_rows_top()
        } else if self.panel.get() == Panel::Bookmarks {
            self.scale(88)
        } else {
            layout::panel_list_top(self.dpi.get(), self.panel.get() == Panel::History)
        }
    }
    pub(super) fn relayout(&self) {
        // Other commands and DPI notifications can request layout while the
        // window is minimized. Preserve chrome and its live native CEF child;
        // the next restored WM_SIZE will apply current real client geometry.
        if unsafe { IsIconic(self.hwnd.get()) } != 0 {
            return;
        }
        let r = rect(self.hwnd.get());
        let s = |n| self.scale(n);
        let full = self.full.get();
        let w = r.right.max(0);
        let h = r.bottom.max(0);
        let layout =
            layout::chrome_layout(w, h, self.dpi.get(), full, self.panel.get() != Panel::None);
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
        let caption = layout::caption_frame(w, h, self.dpi.get());
        for (id, box_px) in [ID_WINDOW_MIN, ID_WINDOW_MAX, ID_WINDOW_CLOSE]
            .into_iter()
            .zip(caption.buttons)
        {
            self.place_box(self.h(id), box_px, !full);
        }
        if !full {
            let max = self.h(ID_WINDOW_MAX);
            let (label, glyph) = if unsafe { IsZoomed(self.hwnd.get()) } != 0 {
                ("Восстановить размер окна", "▣")
            } else {
                ("Развернуть окно", "□")
            };
            if !max.is_null() && get_text(max) != label {
                set_text(max, label);
                self.set_button_visual(max, glyph);
                unsafe {
                    InvalidateRect(max, ptr::null(), 0);
                }
            }
        }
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
        let viewport = layout.viewport;
        self.layout_active_surface(viewport);
        let view = RECT {
            left: viewport.x,
            top: viewport.y,
            right: viewport.x + viewport.w,
            bottom: viewport.y + viewport.h,
        };
        let panel_on = !full && self.panel.get() != Panel::None;
        let frame = layout::panel_frame(viewport, w, self.dpi.get());
        self.place_box(self.h(ID_PANEL_HEADER), frame.title, panel_on);
        for (id, box_px) in [ID_PANEL_UP, ID_PANEL_DOWN, ID_PANEL_CLOSE]
            .into_iter()
            .zip(frame.actions)
        {
            self.place_box(self.h(id), box_px, panel_on);
        }
        let panel_x = frame.content.x;
        let panel_w = frame.content.w;
        let history = panel_on && self.panel.get() == Panel::History;
        let button_space = (panel_w - s(4)).max(0);
        let record_width = button_space * 3 / 5;
        let clear_width = (button_space - record_width).max(0);
        self.place(
            self.h(ID_HISTORY_RECORD),
            panel_x,
            view.top + s(48),
            record_width,
            s(32),
            history,
        );
        self.place(
            self.h(ID_HISTORY_CLEAR),
            panel_x + record_width + s(4),
            view.top + s(48),
            clear_width,
            s(32),
            history,
        );
        self.place(
            self.h(ID_HISTORY_INFO),
            panel_x,
            view.top + s(84),
            panel_w,
            s(20),
            history,
        );
        let bookmarks = panel_on && self.panel.get() == Panel::Bookmarks;
        let page_width = s(32).min(panel_w / 4);
        self.place(
            self.h(ID_BOOKMARK_PAGE_PREV),
            panel_x,
            view.top + s(48),
            page_width,
            s(32),
            bookmarks,
        );
        self.place(
            self.h(ID_BOOKMARK_PAGE_NEXT),
            panel_x + panel_w - page_width,
            view.top + s(48),
            page_width,
            s(32),
            bookmarks,
        );
        self.place(
            self.h(ID_BOOKMARK_PAGE_INFO),
            panel_x + page_width + s(4),
            view.top + s(52),
            (panel_w - 2 * page_width - s(8)).max(0),
            s(24),
            bookmarks,
        );
        let settings = panel_on && self.panel.get() == Panel::Settings;
        self.place_settings(settings, view);
        if settings {
            self.chrome_background(layout);
            return;
        }
        let rows: Vec<_> = self
            .panel_rows
            .borrow()
            .iter()
            .map(|r| r.controls.clone())
            .collect();
        let line = s(32);
        let heights: Vec<_> = rows
            .iter()
            .map(|r| {
                if r.len() > 1 {
                    line * 2 + s(4)
                } else {
                    line + s(4)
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
                self.place(*first, panel_x, y, panel_w, line, visible);
            }
            if controls.len() > 1 {
                let bw = panel_w / (controls.len() as i32 - 1);
                let mut x = panel_x;
                for &c in &controls[1..] {
                    self.place(c, x, y + line, (bw - s(4)).max(0), line, visible);
                    x += bw;
                }
            }
            if visible {
                y += heights[index];
            }
        }
        self.chrome_background(layout);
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
        // Standard owned accessible HWNDs; click/keyboard activation routes
        // to WM_SYSCOMMAND, never a fake drawn-only caption hotzone.
        self.named_button(ID_WINDOW_MIN, "Свернуть окно", "−", None)?;
        self.named_button(ID_WINDOW_MAX, "Развернуть окно", "□", None)?;
        self.named_button(ID_WINDOW_CLOSE, "Закрыть окно", "×", None)?;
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
