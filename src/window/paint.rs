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
fn icon_for(id: usize, role: Role) -> Option<Icon> {
    if role == Role::TabClose {
        return Some(Icon::Close);
    }
    Some(match id {
        ID_BACK => Icon::Back,
        ID_FORWARD => Icon::Forward,
        ID_REFRESH => Icon::Refresh,
        ID_NEW => Icon::Plus,
        ID_CLOSE | ID_PANEL_CLOSE => Icon::Close,
        ID_MARK => Icon::Star,
        ID_BOOKMARKS => Icon::Bookmarks,
        ID_DOWNLOADS => Icon::Downloads,
        ID_FULL => Icon::Fullscreen,
        ID_TAB_PREV | ID_BOOKMARK_PAGE_PREV => Icon::Previous,
        ID_TAB_NEXT | ID_BOOKMARK_PAGE_NEXT => Icon::Next,
        ID_PANEL_UP => Icon::Up,
        ID_PANEL_DOWN => Icon::Down,
        ID_HISTORY => Icon::History,
        ID_SETTINGS_GEAR => Icon::Gear,
        ID_ADBLOCK => Icon::Shield,
        ID_EXCEPTION => Icon::Exception,
        ID_UNLOAD => Icon::Sleep,
        _ => return None,
    })
}
fn draw_icon(dc: Handle, r: RECT, dpi: u32, icon: Icon, color: u32) -> bool {
    let side = layout::scale(dpi, 18)
        .min((r.right - r.left - 2).max(0))
        .min((r.bottom - r.top - 2).max(0));
    if side < 6 {
        return false;
    }
    let cx = r.left + (r.right - r.left - side) / 2;
    let cy = r.top + (r.bottom - r.top - side) / 2;
    unsafe {
        let pen = CreatePen(0, layout::scale(dpi, 1).max(1), color);
        if pen.is_null() {
            return false;
        }
        let old = SelectObject(dc, pen);
        if old.is_null() || old as isize == -1 {
            DeleteObject(pen);
            return false;
        }
        // Normalized paths have at most 32 points, so no heap allocation per stroke.
        for stroke in visual::icon_strokes(icon) {
            let mut points = [Point::default(); 32];
            if stroke.len() > points.len() {
                continue;
            }
            for (p, &(x, y)) in points.iter_mut().zip(stroke.iter()) {
                p.x = cx + (x * side + 8) / 16;
                p.y = cy + (y * side + 8) / 16;
            }
            Polyline(dc, points.as_ptr(), stroke.len() as i32);
        }
        SelectObject(dc, old);
        DeleteObject(pen);
        true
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
            FillRect(dc, &client, self.bg);
        }
        if self.full.get() {
            return;
        }
        let saved = unsafe { SaveDC(dc) };
        if saved == 0 {
            return;
        }
        let geometry = self.geometry();
        let toolbar = bounds(geometry.toolbar);
        fill_color(dc, &toolbar, visual::TOOLBAR);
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
            visual::DIVIDER,
        );
        fill_color(
            dc,
            &RECT {
                left: 0,
                top: view.bottom,
                right: client.right,
                bottom: (view.bottom + seam).min(client.bottom),
            },
            visual::DIVIDER,
        );
        if self.panel.get() != Panel::None {
            fill_color(
                dc,
                &RECT {
                    left: view.right,
                    top: view.top,
                    right: (view.right + seam).min(client.right),
                    bottom: view.bottom,
                },
                visual::DIVIDER,
            );
        }
        let shell = bounds(geometry.address_shell);
        let focused = unsafe { GetFocus() } == self.h(ID_EDIT);
        rounded(
            dc,
            &shell,
            self.scale(13),
            Some(CONTROL),
            if focused {
                visual::ACCENT
            } else {
                visual::DIVIDER
            },
        );
        unsafe {
            RestoreDC(dc, saved);
        }
    }
    pub(super) fn paint_button(&self, item: &DrawItem) {
        let id = item.id as usize;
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
        let role = tab_role.unwrap_or_else(|| match id {
            ID_NEW | ID_TAB_PREV | ID_TAB_NEXT => Role::TabTool,
            ID_PANEL_CLOSE
            | ID_PANEL_UP
            | ID_PANEL_DOWN
            | ID_HISTORY_RECORD
            | ID_HISTORY_CLEAR
            | ID_BOOKMARK_PAGE_PREV
            | ID_BOOKMARK_PAGE_NEXT => Role::PanelAction,
            ID_SETTINGS_CHECK | ID_SETTINGS_AUTO | ID_SETTINGS_RELEASE | ID_SETTINGS_GPU => {
                Role::PanelLabel
            }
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
        let style = button_style(
            role,
            Flags {
                selected,
                hovered: self.hover.get() == item.hwnd,
                pressed: item.state & ODS_SELECTED != 0,
                focused: item.state & ODS_FOCUS != 0,
                disabled: item.state & ODS_DISABLED != 0,
            },
        );
        let saved = unsafe { SaveDC(item.dc) };
        if saved == 0 {
            unsafe {
                FillRect(item.dc, &item.rect, self.bg);
            }
            return;
        }
        fill_color(item.dc, &item.rect, style.base);
        if let Some(color) = style.fill {
            if style.flat {
                fill_color(item.dc, &item.rect, color);
            } else {
                let surface = inset(item.rect, self.scale(1));
                rounded(item.dc, &surface, self.scale(7), Some(color), color);
            }
        }
        if style.indicator {
            let mut line = item.rect;
            line.top = (line.bottom - self.scale(2).max(1)).max(line.top);
            fill_color(item.dc, &line, visual::ACCENT);
        }
        let drawn = icon_for(id, role)
            .is_some_and(|icon| draw_icon(item.dc, item.rect, self.dpi.get(), icon, style.text));
        if !drawn {
            let audible = role == Role::TabTitle
                && self
                    .tabs
                    .borrow()
                    .iter()
                    .any(|t| t.hwnd == item.hwnd && t.audible);
            let audio_indent = if audible {
                let mut region = item.rect;
                region.left += self.scale(5);
                region.right = (region.left + self.scale(18)).min(region.right);
                if draw_icon(item.dc, region, self.dpi.get(), Icon::Audio, visual::ACCENT) {
                    self.scale(20)
                } else {
                    0
                }
            } else {
                0
            };
            unsafe {
                SetBkMode(item.dc, 1);
                SetTextColor(item.dc, style.text);
                SelectObject(item.dc, self.font());
                let mut text = wide(&display.unwrap_or_else(|| get_text(item.hwnd)));
                let mut r = item.rect;
                let pad = if style.left {
                    self.scale(9)
                } else {
                    self.scale(3)
                };
                let pad = pad.min((r.right - r.left).max(0) / 3);
                r.left += pad + audio_indent;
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
                visual::ACCENT,
            );
        }
        unsafe {
            RestoreDC(item.dc, saved);
        }
    }
}
