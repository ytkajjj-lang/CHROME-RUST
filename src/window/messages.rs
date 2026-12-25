//! Window procedures; queue commands, paint controls, isolate individual tab closures.
use super::*;

unsafe fn get_state<'a>(hwnd: Handle) -> Option<&'a State> {
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State).as_ref() }
}
// This native child belongs to a single browser tab. It is not a top-level host,
// and an engine close notification must not propagate into the main WM_CLOSE.
pub(super) unsafe extern "system" fn container_proc(
    hwnd: Handle,
    msg: u32,
    w: usize,
    l: isize,
) -> isize {
    unsafe {
        match msg {
            WM_CLOSE => 0,
            WM_ERASEBKGND => {
                // The host's clip-children style excludes Chromium's native widget.
                let brush = GetStockObject(4); // BLACK_BRUSH, owned by Windows
                FillRect(w as Handle, &rect(hwnd), brush);
                1
            }
            WM_NCDESTROY => {
                if let Some(state) = get_state(GetParent(hwnd)) {
                    state
                        .containers
                        .borrow_mut()
                        .retain(|_, value| *value != hwnd);
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                // When no engine widget owns focus yet, chrome shortcuts still work.
                if let Some(state) = get_state(GetParent(hwnd))
                    && state.shortcut(w)
                {
                    return 0;
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}
pub(super) unsafe extern "system" fn child_proc(
    hwnd: Handle,
    msg: u32,
    w: usize,
    l: isize,
) -> isize {
    unsafe {
        let old = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        let orig = if old != 0 {
            Some(mem::transmute::<isize, Proc>(old))
        } else {
            None
        };
        let Some(state) = get_state(GetParent(hwnd)) else {
            return CallWindowProcW(orig, hwnd, msg, w, l);
        };
        let is_edit = hwnd == state.h(ID_EDIT);
        match msg {
            WM_MOUSEMOVE => state.hover_control(hwnd),
            WM_MOUSELEAVE | WM_NCDESTROY => state.clear_hover(hwnd),
            _ => {}
        }
        if msg == WM_MOUSEWHEEL
            && state.panel.get() != Panel::None
            && !state.full.get()
            && state.panel_control(hwnd)
            && ((w >> 16) as i16) != 0
        {
            state.scroll_panel(((w >> 16) as i16) < 0);
            return 0;
        }
        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            if state.shortcut(w) {
                return 0;
            }
            if (w == 0x21 || w == 0x22)
                && state.panel.get() != Panel::None
                && state.panel_control(hwnd)
            {
                state.panel_page(w == 0x22);
                return 0;
            }
            if w == 9 && GetKeyState(0x11) >= 0 {
                state.move_focus(GetKeyState(0x10) < 0);
                return 0;
            }
            if is_edit && w == 13 {
                state.address_dirty.set(false);
                state.emit(Command::Navigate(get_text(hwnd)));
                return 0;
            }
            let button = !is_edit
                && w == 13
                && state
                    .controls
                    .borrow()
                    .values()
                    .any(|c| c.hwnd == hwnd && (c.display.is_some() || c.action.is_some()));
            if button {
                if l & (1 << 30) == 0 {
                    SendMessageW(hwnd, BM_CLICK, 0, 0);
                }
                return 0;
            }
            if is_edit && w == 0x41 && GetKeyState(0x11) < 0 {
                SendMessageW(hwnd, EM_SETSEL, 0, -1);
                return 0;
            }
        }
        if msg == WM_CHAR
            && (w == 9
                || w == 13
                || (is_edit
                    && (w == 1
                        || (GetKeyState(0x11) < 0 && matches!(w, 2 | 4 | 10 | 12 | 18 | 20 | 23)))))
        {
            return 0;
        }
        if msg == WM_KEYUP && (w == 9 || w == 13) {
            return 0;
        }
        CallWindowProcW(orig, hwnd, msg, w, l)
    }
}
pub(super) unsafe extern "system" fn window_proc(
    hwnd: Handle,
    msg: u32,
    w: usize,
    l: isize,
) -> isize {
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(l as *const CreateStruct);
            let p = create.param as *const State;
            if p.is_null() {
                return 0;
            }
            (*p).hwnd.set(hwnd);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, p as isize);
            return 1;
        }
        let Some(state) = get_state(hwnd) else {
            return DefWindowProcW(hwnd, msg, w, l);
        };
        match msg {
            WM_CREATE => 0,
            WM_CLOSE => {
                state.emit(Command::CloseWindow);
                0
            }
            WM_DESTROY => {
                KillTimer(hwnd, 1);
                PostQuitMessage(0);
                0
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                state.hwnd.set(NULL);
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_SIZE => {
                state.relayout();
                state.emit(Command::Resize);
                0
            }
            WM_DPICHANGED => {
                state.update_dpi(w as u32 & 0xffff);
                if !state.full.get() && l != 0 {
                    let r = &*(l as *const RECT);
                    SetWindowPos(
                        hwnd,
                        NULL,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                state.relayout();
                state.emit(Command::Resize);
                0
            }
            WM_GETMINMAXINFO if l != 0 => {
                let mm = &mut *(l as *mut MinMax);
                mm.min_track.x = state.scale(420);
                mm.min_track.y = state.scale(370);
                let mut info = MonitorInfo {
                    size: mem::size_of::<MonitorInfo>() as u32,
                    monitor: RECT::default(),
                    work: RECT::default(),
                    flags: 0,
                };
                if GetMonitorInfoW(MonitorFromWindow(hwnd, 2), &mut info) != 0 {
                    mm.min_track.x = mm.min_track.x.min(info.work.right - info.work.left);
                    mm.min_track.y = mm.min_track.y.min(info.work.bottom - info.work.top);
                }
                0
            }
            0x113 => {
                state.emit(Command::Tick);
                0
            } // WM_TIMER
            WM_KEYDOWN | WM_SYSKEYDOWN if state.shortcut(w) => 0,
            WM_KEYDOWN if w == 9 => {
                state.move_focus(GetKeyState(0x10) < 0);
                0
            }
            WM_MOUSEWHEEL if state.panel.get() != Panel::None && !state.full.get() => {
                let mut point = Point {
                    x: (l as i16) as i32,
                    y: ((l >> 16) as i16) as i32,
                };
                let view = state.viewport();
                if ScreenToClient(hwnd, &mut point) != 0
                    && point.x >= view.right
                    && point.y >= view.top
                    && point.y < view.bottom
                    && ((w >> 16) as i16) != 0
                {
                    state.scroll_panel(((w >> 16) as i16) < 0);
                    0
                } else {
                    DefWindowProcW(hwnd, msg, w, l)
                }
            }
            WM_COMMAND => {
                let id = w & 0xffff;
                let code = (w >> 16) & 0xffff;
                if id == ID_EDIT && code == EN_CHANGE && !state.setting_address.get() {
                    state.address_dirty.set(true);
                } else if (id == ID_PANEL_UP || id == ID_PANEL_DOWN) && code == 0 {
                    state.scroll_panel(id == ID_PANEL_DOWN);
                } else if id == ID_PANEL_CLOSE && code == 0 {
                    state.emit(match state.panel.get() {
                        Panel::Bookmarks => Command::ToggleBookmarks,
                        _ => Command::ToggleDownloads,
                    });
                } else if code == 0 {
                    let action = state
                        .controls
                        .borrow()
                        .get(&id)
                        .and_then(|c| c.action.clone());
                    if let Some(action) = action {
                        state.emit(action);
                    }
                }
                0
            }
            WM_ERASEBKGND => {
                FillRect(w as Handle, &rect(hwnd), state.bg);
                1
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                let dc = w as Handle;
                SetTextColor(dc, TEXT);
                SetBkColor(
                    dc,
                    if msg == WM_CTLCOLOREDIT {
                        CONTROL
                    } else {
                        BACKGROUND
                    },
                );
                if msg == WM_CTLCOLOREDIT {
                    state.button_bg as isize
                } else {
                    state.bg as isize
                }
            }
            WM_DRAWITEM if l != 0 => {
                let item = &*(l as *const DrawItem);
                let (selected, display) = {
                    let controls = state.controls.borrow();
                    controls
                        .get(&(item.id as usize))
                        .map_or((false, None), |c| (c.selected, c.display.clone()))
                };
                let brush = if selected || item.state & ODS_SELECTED != 0 {
                    state.active_bg
                } else {
                    state.button_bg
                };
                FillRect(item.dc, &item.rect, brush);
                SetBkMode(item.dc, 1);
                SetTextColor(
                    item.dc,
                    if item.state & ODS_DISABLED != 0 {
                        MUTED
                    } else if selected {
                        ACCENT
                    } else {
                        TEXT
                    },
                );
                let old = SelectObject(item.dc, state.font());
                let mut text = wide(&display.unwrap_or_else(|| get_text(item.hwnd)));
                let mut r = item.rect;
                r.left += state.scale(3);
                r.right -= state.scale(3);
                DrawTextW(
                    item.dc,
                    text.as_mut_ptr(),
                    -1,
                    &mut r,
                    0x1 | 0x4 | 0x20 | 0x800 | 0x8000,
                ); // CENTER|VCENTER|SINGLELINE|NOPREFIX|END_ELLIPSIS
                SelectObject(item.dc, old);
                if item.state & ODS_FOCUS != 0 {
                    let mut r = item.rect;
                    r.left += 2;
                    r.top += 2;
                    r.right -= 2;
                    r.bottom -= 2;
                    DrawFocusRect(item.dc, &r);
                }
                1
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}
