//! DPI-aware GDI font ownership, color palette and transient control hints.
use super::*;

impl State {
    pub(super) fn font(&self) -> Handle {
        let h = self.font.get();
        if h.is_null() { font() } else { h }
    }
    pub(super) fn font_for_control(&self, id: usize) -> Handle {
        if id == ID_PANEL_HEADER || settings::heading(id) {
            let heading = self.heading_font.get();
            if !heading.is_null() {
                return heading;
            }
        }
        self.font()
    }
    pub(super) fn refresh_font(&self) {
        // Two owned fonts per DPI: 14-DIP body and 16-DIP semibold headings.
        // No font construction in WM_DRAWITEM or text-row measurement.
        let create = |dip, weight| unsafe {
            CreateFontW(
                -self.scale(dip).max(1),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                wide("Segoe UI").as_ptr(),
            )
        };
        let new = create(14, 400);
        if new.is_null() {
            return;
        }
        let heading = create(16, 600);
        let old = self.font.replace(new);
        let old_heading = self.heading_font.replace(heading);
        self.settings_text_measures.borrow_mut().clear();
        let controls: Vec<_> = self
            .controls
            .borrow()
            .iter()
            .map(|(&id, c)| (id, c.hwnd))
            .collect();
        for (id, h) in controls {
            unsafe {
                SendMessageW(h, WM_SETFONT, self.font_for_control(id) as usize, 1);
            }
        }
        for owned in [old, old_heading] {
            if !owned.is_null() {
                unsafe {
                    DeleteObject(owned);
                }
            }
        }
    }
    fn refresh_brand_icons(&self) {
        let hwnd = self.hwnd.get();
        if hwnd.is_null() {
            return;
        }
        for (kind, dip, slot) in [(0usize, 16, &self.icon_small), (1, 32, &self.icon_large)] {
            let px = self.scale(dip).clamp(16, 96);
            let mut bytes = brand::icon_resource(px as u32);
            let icon = unsafe {
                CreateIconFromResourceEx(
                    bytes.as_mut_ptr(),
                    bytes.len() as u32,
                    1,
                    0x00030000,
                    px,
                    px,
                    0,
                )
            };
            if icon.is_null() {
                continue;
            }
            // No LR_SHARED flag: the replacement is owned. Windows no longer
            // paints the old icon after WM_SETICON returns on this UI thread.
            let old = slot.replace(icon);
            unsafe {
                SendMessageW(hwnd, WM_SETICON, kind, icon as isize);
                if !old.is_null() {
                    DestroyIcon(old);
                }
            }
        }
    }
    pub(super) fn update_dpi(&self, dpi: u32) {
        let dpi = if dpi == 0 { 96 } else { dpi };
        let changed = self.dpi.replace(dpi) != dpi;
        if changed || self.font.get().is_null() {
            self.refresh_font();
        }
        if changed || self.icon_small.get().is_null() || self.icon_large.get().is_null() {
            self.refresh_brand_icons();
        }
    }
    pub(super) fn render_status(&self) {
        let h = self.h(ID_STATUS);
        if h.is_null() {
            return;
        }
        // The owned STATIC keeps the latest genuine action result/idle text
        // for accessibility and fixture QA even when its visual toast expires.
        // Hover never replaces this message or generates a visible toast.
        let text = self.status_base.borrow().clone();
        if get_text(h) != text {
            set_text(h, &text);
        }
        self.place_feedback(self.geometry().viewport);
    }
    pub(super) fn place_feedback(&self, view: layout::BoxPx) {
        let h = self.h(ID_STATUS);
        if h.is_null() {
            return;
        }
        let visible = !self.full.get()
            && feedback::visible(self.action_until.get(), Instant::now())
            && unsafe { IsIconic(self.hwnd.get()) } == 0;
        if !visible {
            self.place_box(h, Default::default(), false);
            return;
        }
        let width = layout::feedback_width(view, self.dpi.get());
        let measured = self.text_metrics(ID_STATUS, (width - 2 * self.scale(12)).max(0), 112);
        let target = layout::feedback_box(view, self.dpi.get(), measured);
        self.place_box(h, target, target.usable());
        // Only raise the passive native child among its own host siblings,
        // never the host window itself. Existing CEF child dimensions and
        // focus remain untouched. Unchanged z-order needs no Win32 write.
        if target.usable() && unsafe { GetTopWindow(self.hwnd.get()) } != h {
            unsafe {
                SetWindowPos(
                    h,
                    NULL,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
    pub(super) fn expire_status_hint(&self) {
        if self
            .action_until
            .get()
            .is_some_and(|until| Instant::now() >= until)
        {
            self.action_until.set(None);
            self.render_status();
        }
    }
    pub(super) fn hover_control(&self, hwnd: Handle) {
        if hwnd == self.h(ID_STATUS)
            || hwnd == self.h(ID_PANEL_HEADER)
            || hwnd == self.h(ID_HISTORY_INFO)
            || hwnd == self.h(ID_BOOKMARK_PAGE_INFO)
        {
            return;
        }
        if self.hover.get() == hwnd {
            return;
        }
        let mut track = TrackMouse {
            size: mem::size_of::<TrackMouse>() as u32,
            flags: 2,
            hwnd,
            hover_time: 0,
        };
        if unsafe { TrackMouseEvent(&mut track) } != 0 {
            let previous = self.hover.replace(hwnd);
            unsafe {
                if !previous.is_null() {
                    InvalidateRect(previous, ptr::null(), 0);
                }
                InvalidateRect(hwnd, ptr::null(), 0);
            }
        }
    }
    pub(super) fn clear_hover(&self, hwnd: Handle) {
        if self.hover.get() == hwnd {
            self.hover.set(NULL);
            unsafe {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
        }
    }
}

impl Window {
    /// Replace the two owned Win32 brushes once per validated palette change;
    /// existing native controls and CEF pages survive. Theme affects chrome only.
    pub fn set_theme(&self, theme: ThemePalette) -> Result<()> {
        let s = &self.state;
        if s.palette.get() == theme {
            return Ok(());
        }
        unsafe {
            let bg = CreateSolidBrush(theme.background().colorref());
            let control = CreateSolidBrush(theme.control().colorref());
            if bg.is_null() || control.is_null() {
                if !bg.is_null() {
                    DeleteObject(bg);
                }
                if !control.is_null() {
                    DeleteObject(control);
                }
                return Err(Error::from_thread());
            }
            let old_bg = s.bg.replace(bg);
            let old_control = s.button_bg.replace(control);
            s.palette.set(theme);
            let dark = i32::from(theme.is_dark());
            DwmSetWindowAttribute(
                s.hwnd.get(),
                20,
                (&dark as *const i32).cast(),
                mem::size_of::<i32>() as u32,
            );
            if !old_bg.is_null() {
                DeleteObject(old_bg);
            }
            if !old_control.is_null() {
                DeleteObject(old_control);
            }
            InvalidateRect(s.hwnd.get(), ptr::null(), 1);
            let handles: Vec<_> = s.controls.borrow().values().map(|c| c.hwnd).collect();
            for h in handles {
                InvalidateRect(h, ptr::null(), 1);
            }
        }
        Ok(())
    }
}
