//! DPI-aware GDI font ownership, color palette and transient control hints.
use super::*;

pub(super) const BACKGROUND: u32 = 0x00221f1d;
pub(super) const CONTROL: u32 = 0x00312d29;
pub(super) const ACTIVE: u32 = 0x00514339;
pub(super) const TEXT: u32 = 0x00f6f3ef;
pub(super) const MUTED: u32 = 0x00898581;
pub(super) const ACCENT: u32 = 0x00b1a476;

impl State {
    pub(super) fn font(&self) -> Handle {
        let h = self.font.get();
        if h.is_null() { font() } else { h }
    }
    pub(super) fn refresh_font(&self) {
        // Negative height specifies character height; 14 DIP ~= 10.5 pt.
        let new = unsafe {
            CreateFontW(
                -self.scale(14).max(1),
                0,
                0,
                0,
                400,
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
        if new.is_null() {
            return;
        }
        let old = self.font.replace(new);
        let controls: Vec<_> = self.controls.borrow().values().map(|c| c.hwnd).collect();
        for h in controls {
            unsafe {
                SendMessageW(h, WM_SETFONT, new as usize, 1);
            }
        }
        // Delete only custom fonts, after all controls use the replacement.
        if !old.is_null() {
            unsafe {
                DeleteObject(old);
            }
        }
    }
    pub(super) fn update_dpi(&self, dpi: u32) {
        let dpi = if dpi == 0 { 96 } else { dpi };
        if self.dpi.replace(dpi) != dpi || self.font.get().is_null() {
            self.refresh_font();
        }
    }
    pub(super) fn render_status(&self) {
        let hovered = self.hover.get();
        let hint = if hovered.is_null() {
            None
        } else if hovered == self.h(ID_EDIT) {
            Some("Введите адрес сайта или запрос · Ctrl+L".to_owned())
        } else {
            let known = self.controls.borrow().values().any(|c| c.hwnd == hovered);
            if known && hovered != self.h(ID_STATUS) && hovered != self.h(ID_PANEL_HEADER) {
                Some(get_text(hovered))
            } else {
                None
            }
        };
        let text = hint
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| self.status_base.borrow().clone());
        let h = self.h(ID_STATUS);
        if get_text(h) != text {
            set_text(h, &text);
        }
    }
    pub(super) fn hover_control(&self, hwnd: Handle) {
        if hwnd == self.h(ID_STATUS) || hwnd == self.h(ID_PANEL_HEADER) {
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
            self.hover.set(hwnd);
            self.render_status();
        }
    }
    pub(super) fn clear_hover(&self, hwnd: Handle) {
        if self.hover.get() == hwnd {
            self.hover.set(NULL);
            self.render_status();
        }
    }
}
