//! The real HWND button paint path. Native captions, roles, focus and commands remain intact.
use super::*;
use visual::{Flags, Icon, Role, button_style};

fn bounds(r: layout::BoxPx) -> RECT {
    RECT {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}
fn inset(mut r: RECT, n: i32) -> RECT {
    let n = n
        .min((r.right - r.left).max(0) / 2)
        .min((r.bottom - r.top).max(0) / 2);
    r.left += n;
    r.right -= n;
    r.top += n;
    r.bottom -= n;
    r
}
fn drawable(r: &RECT) -> bool {
    r.right > r.left && r.bottom > r.top
}

// Callers preserve the DC with SaveDC/RestoreDC. These stock GDI objects are
// never deleted, so hover repaint doesn't create owned brushes or noisy handles.
fn fill_color(dc: Handle, r: &RECT, color: u32) {
    if !drawable(r) {
        return;
    }
    unsafe {
        let brush = GetStockObject(18);
        SelectObject(dc, brush);
        SetDCBrushColor(dc, color);
        FillRect(dc, r, brush);
    }
}
fn rounded(dc: Handle, r: &RECT, radius: i32, fill: Option<u32>, border: u32) {
    if !drawable(r) {
        return;
    }
    unsafe {
        let brush = GetStockObject(if fill.is_some() { 18 } else { 5 });
        SelectObject(dc, brush);
        if let Some(c) = fill {
            SetDCBrushColor(dc, c);
        }
        SelectObject(dc, GetStockObject(19));
        SetDCPenColor(dc, border);
        RoundRect(
            dc,
            r.left,
            r.top,
            r.right,
            r.bottom,
            radius.max(1),
            radius.max(1),
        );
    }
}
fn icon_for(id: usize, role: Role, maximized: bool) -> Option<Icon> {
    if role == Role::TabClose {
        return Some(Icon::Close);
    }
    Some(match id {
        ID_WINDOW_MIN => Icon::MinimizeWindow,
        ID_WINDOW_MAX if maximized => Icon::RestoreWindow,
        ID_WINDOW_MAX => Icon::MaximizeWindow,
        ID_WINDOW_CLOSE => Icon::Close,
        ID_BACK => Icon::Back,
        ID_FORWARD => Icon::Forward,
        ID_REFRESH => Icon::Refresh,
        ID_NEW => Icon::Plus,
        ID_PANEL_CLOSE => Icon::Close,
        ID_MARK => Icon::Star,
        ID_BOOKMARKS => Icon::Bookmarks,
        ID_DOWNLOADS => Icon::Downloads,
        ID_TAB_PREV | ID_BOOKMARK_PAGE_PREV => Icon::Previous,
        ID_TAB_NEXT | ID_BOOKMARK_PAGE_NEXT => Icon::Next,
        ID_PANEL_UP => Icon::Up,
        ID_PANEL_DOWN => Icon::Down,
        ID_HISTORY => Icon::History,
        ID_SETTINGS_GEAR => Icon::Gear,
        _ => return None,
    })
}
fn draw_icon(dc: Handle, r: RECT, dpi: u32, icon: Icon, color: u32, background: u32) -> bool {
    use windows::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HDC, SetDIBitsToDevice,
    };
    // Use real cached subpixel rasterization, not aliased one-pixel GDI strokes.
    // The bitmap is blended against this button's solid visual-state background.
    let side = layout::scale(dpi, 20)
        .min((r.right - r.left - 4).max(0))
        .min((r.bottom - r.top - 4).max(0))
        .min(96);
    if side < 6 {
        return false;
    }
    let cx = r.left + (r.right - r.left - side) / 2;
    let cy = r.top + (r.bottom - r.top - side) / 2;
    let pixels = visual::glyph_bitmap(icon, side as u32, color, background);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side,
            biHeight: -side,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    // Same-size top-down solid BGRA DIB: no resampling, no alpha window,
    // no per repaint brush/pen allocation. Native failure keeps caption fallback.
    unsafe {
        SetDIBitsToDevice(
            HDC(dc),
            cx,
            cy,
            side as u32,
            side as u32,
            0,
            0,
            0,
            side as u32,
            pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
        ) == side
    }
}

impl State {
    pub(super) fn invalidate_address_shell(&self) {
        let r = bounds(self.geometry().address_shell);
        if drawable(&r) {
            unsafe {
                InvalidateRect(self.hwnd.get(), &r, 1);
            }
        }
    }
    pub(super) fn paint_chrome(&self, dc: Handle) {
        let client = rect(self.hwnd.get());
        unsafe {
            FillRect(dc, &client, self.bg.get());
        }
        if self.full.get() {
            return;
        }
        let saved = unsafe { SaveDC(dc) };
        if saved == 0 {
            return;
        }
        let palette = self.palette.get();
        let geometry = self.geometry();
        let toolbar = bounds(geometry.toolbar);
        fill_color(dc, &toolbar, palette.toolbar().colorref());
        for sep in layout::tool_separators(geometry, self.dpi.get()) {
            fill_color(dc, &bounds(sep), palette.divider().colorref());
        }
        let view = bounds(geometry.viewport);
        let seam = self.scale(1).max(1);
        fill_color(
            dc,
            &RECT {
                left: 0,
                top: view.top - seam,
                right: client.right,
                bottom: view.top,
            },
            palette.divider().colorref(),
        );
        if self.panel.get() != Panel::None {
            let frame = layout::panel_frame(geometry.viewport, client.right, self.dpi.get());
            fill_color(dc, &bounds(frame.divider), palette.divider().colorref());
            fill_color(
                dc,
                &RECT {
                    left: view.right,
                    top: view.top,
                    right: (view.right + seam).min(client.right),
                    bottom: view.bottom,
                },
                palette.divider().colorref(),
            );
        }
        let shell = bounds(geometry.address_shell);
        let focused = unsafe { GetFocus() } == self.h(ID_EDIT);
        rounded(
            dc,
            &shell,
            self.scale(16),
            Some(palette.control().colorref()),
            if focused {
                palette.accent().colorref()
            } else {
                palette.divider().colorref()
            },
        );
        unsafe {
            RestoreDC(dc, saved);
        }
    }
    fn paint_feedback(&self, item: &DrawItem) {
        let saved = unsafe { SaveDC(item.dc) };
        if saved == 0 {
            unsafe {
                FillRect(item.dc, &item.rect, self.bg.get());
            };
            return;
        }
        let p = self.palette.get();
        // Entire actual child surface is opaque. GDI transparent text mode
        // leaves this solid fill intact; no window alpha or layered UI.
        fill_color(item.dc, &item.rect, p.control().colorref());
        rounded(
            item.dc,
            &item.rect,
            self.scale(8),
            Some(p.control().colorref()),
            p.divider().colorref(),
        );
        let mut r = inset(item.rect, self.scale(12));
        if drawable(&r) {
            let stripe = self.scale(2).max(1);
            let edge = self
                .scale(6)
                .min((item.rect.right - item.rect.left).max(0) / 4);
            fill_color(
                item.dc,
                &RECT {
                    left: item.rect.left + edge,
                    top: r.top,
                    right: item.rect.left + edge + stripe,
                    bottom: r.bottom,
                },
                p.accent().colorref(),
            );
            unsafe {
                SelectObject(item.dc, self.font());
                SetBkMode(item.dc, 1);
                SetTextColor(item.dc, p.text().colorref());
                let mut text = wide(&get_text(item.hwnd));
                DrawTextW(
                    item.dc,
                    text.as_mut_ptr(),
                    -1,
                    &mut r,
                    0x10 | 0x800 | 0x8000,
                );
            }
        }
        unsafe {
            RestoreDC(item.dc, saved);
        }
    }
    pub(super) fn paint_button(&self, item: &DrawItem) {
        let id = item.id as usize;
        if id == ID_STATUS {
            self.paint_feedback(item);
            return;
        }
        // Copy UI metadata before GDI/Win32 calls; native callbacks may re-enter.
        let (selected, display, tab_role) = {
            let controls = self.controls.borrow();
            controls.get(&id).map_or((false, None, None), |c| {
                (
                    c.selected,
                    c.display.clone(),
                    match c.action.as_ref() {
                        Some(Command::SelectTab(_)) => Some(Role::TabTitle),
                        Some(Command::CloseTab(_)) => Some(Role::TabClose),
                        _ => None,
                    },
                )
            })
        };
        let role = tab_role
            .or_else(|| settings::button_role(id))
            .unwrap_or_else(|| match id {
                ID_NEW | ID_TAB_PREV | ID_TAB_NEXT => Role::TabTool,
                ID_WINDOW_MIN | ID_WINDOW_MAX => Role::Caption,
                ID_WINDOW_CLOSE => Role::CaptionClose,
                ID_PANEL_CLOSE | ID_PANEL_UP | ID_PANEL_DOWN => Role::PanelIcon,
                ID_HISTORY_RECORD
                | ID_HISTORY_CLEAR
                | ID_BOOKMARK_PAGE_PREV
                | ID_BOOKMARK_PAGE_NEXT => Role::PanelAction,
                _ if id >= FIRST_DYNAMIC => {
                    if self
                        .panel_rows
                        .borrow()
                        .iter()
                        .any(|r| r.controls.first() == Some(&item.hwnd))
                    {
                        Role::PanelLabel
                    } else {
                        Role::PanelAction
                    }
                }
                _ => Role::Toolbar,
            });
        let palette = self.palette.get();
        let style = button_style(
            role,
            Flags {
                selected,
                hovered: self.hover.get() == item.hwnd,
                pressed: item.state & ODS_SELECTED != 0,
                focused: item.state & ODS_FOCUS != 0,
                disabled: item.state & ODS_DISABLED != 0,
            },
            &palette,
        );
        let saved = unsafe { SaveDC(item.dc) };
        if saved == 0 {
            unsafe {
                FillRect(item.dc, &item.rect, self.bg.get());
            }
            return;
        }
        fill_color(item.dc, &item.rect, style.base);
        if let Some(color) = style.fill {
            if style.flat {
                fill_color(item.dc, &item.rect, color);
            } else {
                let surface = inset(item.rect, self.scale(1));
                rounded(item.dc, &surface, self.scale(8), Some(color), color);
            }
        }
        if style.indicator {
            let mut line = item.rect;
            if role == Role::PanelCategory {
                let pad = self.scale(8).min((line.right - line.left).max(0) / 4);
                line.left += pad;
                line.right -= pad;
                line.bottom -= self.scale(3).min((line.bottom - line.top).max(0) / 3);
            }
            line.top = (line.bottom - self.scale(2).max(1)).max(line.top);
            fill_color(item.dc, &line, palette.accent().colorref());
        }
        let icon_background = style.fill.unwrap_or(style.base);
        let maximized = id == ID_WINDOW_MAX && unsafe { IsZoomed(self.hwnd.get()) } != 0;
        let drawn = icon_for(id, role, maximized).is_some_and(|icon| {
            draw_icon(
                item.dc,
                item.rect,
                self.dpi.get(),
                icon,
                style.text,
                icon_background,
            )
        });
        if !drawn {
            unsafe {
                SetBkMode(item.dc, 1);
                SetTextColor(item.dc, style.text);
                SelectObject(item.dc, self.font_for_control(id));
                let mut text = wide(&display.unwrap_or_else(|| get_text(item.hwnd)));
                let mut r = item.rect;
                let pad = if style.left {
                    self.scale(12)
                } else {
                    self.scale(6)
                };
                let pad = pad.min((r.right - r.left).max(0) / 3);
                r.left += pad;
                r.right -= pad;
                r.left = r.left.min(r.right);
                DrawTextW(
                    item.dc,
                    text.as_mut_ptr(),
                    -1,
                    &mut r,
                    (if style.left { 0 } else { 1 }) | 4 | 0x20 | 0x800 | 0x8000,
                );
            }
        }
        if style.outline {
            rounded(
                item.dc,
                &inset(item.rect, self.scale(2)),
                self.scale(6),
                None,
                style.outline_color,
            );
        }
        unsafe {
            RestoreDC(item.dc, saved);
        }
    }
}
