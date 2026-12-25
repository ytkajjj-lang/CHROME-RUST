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
            WM_SIZE => {
                if let Some(state) = get_state(GetParent(hwnd)) {
                    state.resize_engine_child(hwnd);
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_NCDESTROY => {
                if let Some(state) = get_state(GetParent(hwnd)) {
                    state.forget_placement(hwnd);
                    state.engine_children.borrow_mut().remove(&hwnd);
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
                    && state.shortcut(w, l)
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
        // A solid, passive feedback surface must never steal a click or focus.
        // HTTRANSPARENT is input hit testing, not visual window transparency.
        if hwnd == state.h(ID_STATUS) && msg == WM_NCHITTEST {
            return -1;
        }
        let is_edit = hwnd == state.h(ID_EDIT);
        let is_text_edit = is_edit || state.settings_is_edit(hwnd);
        if is_edit && (msg == WM_SETFOCUS || msg == WM_KILLFOCUS) {
            state.invalidate_address_shell();
        }
        match msg {
            WM_MOUSEMOVE => state.hover_control(hwnd),
            WM_MOUSELEAVE => state.clear_hover(hwnd),
            WM_NCDESTROY => {
                state.forget_placement(hwnd);
                state.clear_hover(hwnd);
            }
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
            if state.shortcut(w, l) {
                return 0;
            }
            if (w == 0x21 || w == 0x22)
                && state.panel.get() != Panel::None
                && state.panel_control(hwnd)
            {
                state.panel_page(w == 0x22);
                return 0;
            }
            if w == 9 && GetKeyState(0x11) >= 0 && GetKeyState(0x12) >= 0 {
                state.move_focus(GetKeyState(0x10) < 0);
                return 0;
            }
            if is_edit && w == 13 {
                if l & (1 << 30) == 0 {
                    state.address_dirty.set(false);
                    state.emit(Command::Navigate(get_text(hwnd)));
                }
                return 0;
            }
            let button = !is_text_edit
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
            if is_text_edit && w == 0x41 && state.modifiers() == (true, false, false) {
                SendMessageW(hwnd, EM_SETSEL, 0, -1);
                return 0;
            }
        }
        if msg == WM_CHAR
            && (w == 9
                || w == 13
                || (is_text_edit
                    && ((w == 1 && state.modifiers() == (true, false, false))
                        || state.shortcut_char(w))))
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
            WM_NCCALCSIZE if l != 0 && !state.full.get() && IsIconic(hwnd) == 0 => {
                // RECT is the first member for both NCCALCSIZE forms. In a
                // restored window the top edge must be entirely client-owned:
                // retaining even a narrow nonclient top can resurrect the
                // stock caption. Keep the system style (menu, snap, resize)
                // and calculate only the remaining border from native DPI metrics.
                let proposed = *(l as *const RECT);
                if IsZoomed(hwnd) == 0 {
                    let dpi = match GetDpiForWindow(hwnd) {
                        0 => state.dpi.get(),
                        actual => actual,
                    };
                    let padding = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi).max(0);
                    let client = layout::restored_client_area(
                        layout::BoxPx {
                            x: proposed.left,
                            y: proposed.top,
                            w: proposed.right.saturating_sub(proposed.left),
                            h: proposed.bottom.saturating_sub(proposed.top),
                        },
                        GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi).saturating_add(padding),
                        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi).saturating_add(padding),
                    );
                    *(l as *mut RECT) = RECT {
                        left: client.x,
                        top: client.y,
                        right: client.x.saturating_add(client.w),
                        bottom: client.y.saturating_add(client.h),
                    };
                } else {
                    // A maximized window's native outer frame may extend
                    // beyond the work area. Respect that geometry/taskbar.
                    DefWindowProcW(hwnd, msg, w, l);
                    let client = &mut *(l as *mut RECT);
                    let border = (proposed.bottom - client.bottom).max(0);
                    let mut info = MonitorInfo {
                        size: mem::size_of::<MonitorInfo>() as u32,
                        monitor: RECT::default(),
                        work: RECT::default(),
                        flags: 0,
                    };
                    let work_top = (GetMonitorInfoW(MonitorFromRect(&proposed, 2), &mut info) != 0)
                        .then_some(info.work.top);
                    client.top =
                        layout::maximized_caption_top(proposed.top, client.top, border, work_top);
                }
                // Repaint, not a stale native caption pixel copy.
                0
            }
            WM_NCHITTEST if !state.full.get() => {
                let mut p = Point {
                    x: (l as i16) as i32,
                    y: ((l >> 16) as i16) as i32,
                };
                let screen = p;
                let client = rect(hwnd);
                let converted = ScreenToClient(hwnd, &mut p) != 0;
                if converted && p.x >= 0 && p.y >= 0 && p.x < client.right && p.y < client.bottom {
                    if IsZoomed(hwnd) == 0
                        && let Some(edge) = layout::top_resize_edge(
                            client.right,
                            client.bottom,
                            state.dpi.get(),
                            p.x,
                            p.y,
                        )
                    {
                        return resize_hit(edge);
                    }
                    // Win32 can re-enter during a native tab relayout. Never
                    // turn an unavailable interactive geometry into a drag.
                    let Ok(tabs) = state.tabs.try_borrow() else {
                        return HTCLIENT;
                    };
                    let active = tabs
                        .iter()
                        .position(|t| Some(t.id) == state.active.get())
                        .unwrap_or(0);
                    if layout::caption_drag_point(
                        client.right,
                        client.bottom,
                        state.dpi.get(),
                        tabs.len(),
                        active,
                        p.x,
                        p.y,
                    ) {
                        HTCAPTION
                    } else {
                        HTCLIENT
                    }
                } else {
                    // Genuine nonclient frame: prefer the native edge/corner
                    // result. If it still identifies a removed caption region,
                    // classify only a point INSIDE the actual outer HWND and
                    // OUTSIDE the real client. Maximized windows never resize.
                    let native = DefWindowProcW(hwnd, msg, w, l);
                    if (10..=17).contains(&native) || !converted || IsZoomed(hwnd) != 0 {
                        return native;
                    }
                    let mut outer = RECT::default();
                    if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(
                        HWND(hwnd),
                        &mut outer,
                    )
                    .is_ok()
                        && screen.x >= outer.left
                        && screen.x < outer.right
                        && screen.y >= outer.top
                        && screen.y < outer.bottom
                        && let Some(edge) = layout::resize_edge(
                            client.right,
                            client.bottom,
                            p.x,
                            p.y,
                            state.scale(12),
                        )
                    {
                        resize_hit(edge)
                    } else {
                        native
                    }
                }
            }
            WM_SYSCOMMAND if w & 0xfff0 == SETTINGS_MENU_COMMAND => {
                state.emit(Command::ToggleSettings);
                0
            }
            WM_SYSCOMMAND if w & 0xfff0 == FULLSCREEN_MENU_COMMAND => {
                state.emit(Command::ToggleFullscreen);
                0
            }
            WM_SYSCOMMAND if w & 0xfff0 == GPU_MENU_COMMAND => {
                state.emit(Command::ShowGpuStatus);
                0
            }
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
            // Win32 sends WM_SIZE with a tiny/icon client while minimized.
            // Do not turn that into a real Chromium viewport resize: Chromium
            // can reflow the document and irreversibly lose its scroll anchor.
            WM_SIZE if w == SIZE_MINIMIZED => {
                // The OS may rearrange descendant HWNDs during the state
                // transition. Forget geometry without moving anything now;
                // restore will force the real known client layout again.
                state.invalidate_placements();
                0
            }
            WM_SIZE => {
                state.relayout();
                state.emit(Command::Resize);
                0
            }
            WM_DPICHANGED => {
                state.invalidate_placements();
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
                        SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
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
                state.expire_status_hint();
                state.emit(Command::Tick);
                0
            } // WM_TIMER
            WM_KEYDOWN | WM_SYSKEYDOWN if state.shortcut(w, l) => 0,
            WM_KEYDOWN if w == 9 && GetKeyState(0x11) >= 0 && GetKeyState(0x12) >= 0 => {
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
                } else if (id == ID_BOOKMARK_PAGE_PREV || id == ID_BOOKMARK_PAGE_NEXT)
                    && code == 0
                    && state.panel.get() == Panel::Bookmarks
                {
                    state.change_bookmark_page(id == ID_BOOKMARK_PAGE_NEXT);
                } else if (id == ID_PANEL_UP || id == ID_PANEL_DOWN) && code == 0 {
                    state.scroll_panel(id == ID_PANEL_DOWN);
                } else if id == ID_PANEL_CLOSE && code == 0 {
                    state.emit(match state.panel.get() {
                        Panel::Bookmarks => Command::ToggleBookmarks,
                        Panel::History => Command::ToggleHistory,
                        Panel::Settings => Command::ToggleSettings,
                        _ => Command::ToggleDownloads,
                    });
                } else if code == 0
                    && !state.full.get()
                    && matches!(id, ID_WINDOW_MIN | ID_WINDOW_MAX | ID_WINDOW_CLOSE)
                    && !state.h(id).is_null()
                    && l as Handle == state.h(id)
                {
                    let command = match id {
                        ID_WINDOW_MIN => SC_MINIMIZE,
                        ID_WINDOW_MAX if IsZoomed(hwnd) != 0 => SC_RESTORE,
                        ID_WINDOW_MAX => SC_MAXIMIZE,
                        _ => SC_CLOSE,
                    };
                    // Ordinary system transition; SC_CLOSE still enters the
                    // existing WM_CLOSE/app consent and clean shutdown path.
                    PostMessageW(hwnd, WM_SYSCOMMAND, command, 0);
                } else if code == 0 && state.settings_category_click(id) {
                    // A native section switch changes layout only.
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
                state.paint_chrome(w as Handle);
                1
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                let dc = w as Handle;
                let palette = state.palette.get();
                let child = l as Handle;
                let subdued = msg == WM_CTLCOLORSTATIC && state.settings_secondary_static(child);
                SetTextColor(
                    dc,
                    if subdued {
                        palette.secondary().colorref()
                    } else {
                        palette.text().colorref()
                    },
                );
                SetBkColor(
                    dc,
                    if msg == WM_CTLCOLOREDIT {
                        palette.control().colorref()
                    } else {
                        palette.background().colorref()
                    },
                );
                if msg == WM_CTLCOLOREDIT {
                    state.button_bg.get() as isize
                } else {
                    state.bg.get() as isize
                }
            }
            WM_DRAWITEM if l != 0 => {
                state.paint_button(&*(l as *const DrawItem));
                1
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

fn resize_hit(edge: layout::ResizeEdge) -> isize {
    use layout::ResizeEdge::*;
    match edge {
        Left => 10,
        Right => 11,
        Top => 12,
        TopLeft => 13,
        TopRight => 14,
        Bottom => 15,
        BottomLeft => 16,
        BottomRight => 17,
    }
}
