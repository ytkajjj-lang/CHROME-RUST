//! Win32 host chrome. All handlers enqueue commands; they never call WebView2.
#![allow(clippy::too_many_arguments)]

use crate::app_types::{Command, CommandQueue, DownloadView, Panel, TabView, WAKE};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    ffi::c_void,
    mem, ptr,
};
use windows::{
    Win32::Foundation::{HWND, RECT},
    core::{Error, Result},
};

// The bindings here use the Win32 ABI directly. Keeping the handles and RECT in the
// public windows crate types allows the host to pass them directly to WebView2.
type Handle = *mut c_void;
type Proc = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;
const NULL: Handle = ptr::null_mut();
const WM_CREATE: u32 = 1;
const WM_DESTROY: u32 = 2;
const WM_SIZE: u32 = 5;
const WM_CLOSE: u32 = 0x10;
const WM_ERASEBKGND: u32 = 0x14;
const WM_GETMINMAXINFO: u32 = 0x24;
const WM_DRAWITEM: u32 = 0x2b;
const WM_SETFONT: u32 = 0x30;
const WM_NCCREATE: u32 = 0x81;
const WM_NCDESTROY: u32 = 0x82;
const WM_KEYDOWN: u32 = 0x100;
const WM_KEYUP: u32 = 0x101;
const WM_CHAR: u32 = 0x102;
const WM_SYSKEYDOWN: u32 = 0x104;
const WM_MOUSEWHEEL: u32 = 0x20a;
const WM_COMMAND: u32 = 0x111;
const WM_CTLCOLOREDIT: u32 = 0x133;
const WM_CTLCOLORSTATIC: u32 = 0x138;
const WM_DPICHANGED: u32 = 0x02e0;
const EM_SETSEL: u32 = 0xb1;
const GWLP_USERDATA: i32 = -21;
const GWLP_WNDPROC: i32 = -4;
const GWL_STYLE: i32 = -16;
const WS_VISIBLE: u32 = 0x10000000;
const WS_CHILD: u32 = 0x40000000;
const WS_TABSTOP: u32 = 0x00010000;
const WS_OVERLAPPEDWINDOW: u32 = 0x00cf0000;
const WS_CLIPCHILDREN: u32 = 0x02000000;
const WS_CLIPSIBLINGS: u32 = 0x04000000;
const WS_BORDER: u32 = 0x00800000;
const WS_POPUP: u32 = 0x80000000;
const BS_OWNERDRAW: u32 = 0x0b;
const ES_AUTOHSCROLL: u32 = 0x80;
const SWP_NOZORDER: u32 = 4;
const SWP_NOACTIVATE: u32 = 0x10;
const SWP_FRAMECHANGED: u32 = 0x20;
const SW_HIDE: i32 = 0;
const SW_SHOWNOACTIVATE: i32 = 4;
const SW_SHOW: i32 = 5;
const SW_RESTORE: i32 = 9;
const ODS_SELECTED: u32 = 1;
const ODS_DISABLED: u32 = 4;
const ODS_FOCUS: u32 = 0x10;
const EN_CHANGE: usize = 0x300;
const ID_EDIT: usize = 10;
const ID_STATUS: usize = 11;
const ID_BACK: usize = 12;
const ID_FORWARD: usize = 13;
const ID_REFRESH: usize = 14;
const ID_NEW: usize = 15;
const ID_CLOSE: usize = 16;
const ID_MARK: usize = 17;
const ID_BOOKMARKS: usize = 18;
const ID_DOWNLOADS: usize = 19;
const ID_ADBLOCK: usize = 20;
const ID_UNLOAD: usize = 21;
const ID_FULL: usize = 22;
const ID_PANEL_CLOSE: usize = 23;
const ID_PANEL_HEADER: usize = 24;
const ID_EXCEPTION: usize = 25;
const FIRST_DYNAMIC: usize = 100;
const TAB_CONTAINER_CLASS: &str = "ChromeRustTabContainer";
const BACKGROUND: u32 = 0x00221f1d;
const CONTROL: u32 = 0x00312d29;
const ACTIVE: u32 = 0x00514339;
const TEXT: u32 = 0x00f6f3ef;
const MUTED: u32 = 0x00898581;
const ACCENT: u32 = 0x00b1a476;

#[repr(C)]
struct WndClass {
    style: u32,
    proc: Option<Proc>,
    cls_extra: i32,
    wnd_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    brush: Handle,
    menu: *const u16,
    name: *const u16,
}
#[repr(C)]
struct CreateStruct {
    param: Handle,
    instance: Handle,
    menu: Handle,
    parent: Handle,
    cy: i32,
    cx: i32,
    y: i32,
    x: i32,
    style: i32,
    name: *const u16,
    class: *const u16,
    exstyle: u32,
}
#[repr(C)]
struct DrawItem {
    kind: u32,
    id: u32,
    item: u32,
    action: u32,
    state: u32,
    hwnd: Handle,
    dc: Handle,
    rect: RECT,
    data: usize,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: i32,
    y: i32,
}
#[repr(C)]
struct MinMax {
    reserved: Point,
    max_size: Point,
    max_pos: Point,
    min_track: Point,
    max_track: Point,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Placement {
    length: u32,
    flags: u32,
    show: u32,
    min: Point,
    max: Point,
    normal: RECT,
}
#[repr(C)]
struct MonitorInfo {
    size: u32,
    monitor: RECT,
    work: RECT,
    flags: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
}
#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: Handle,
    ) -> Handle;
    fn DefWindowProcW(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
    fn CallWindowProcW(proc: Option<Proc>, hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
    fn SetWindowLongPtrW(hwnd: Handle, index: i32, val: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: Handle, index: i32) -> isize;
    fn GetParent(hwnd: Handle) -> Handle;
    fn IsWindow(hwnd: Handle) -> i32;
    fn IsWindowEnabled(hwnd: Handle) -> i32;
    fn DestroyWindow(hwnd: Handle) -> i32;
    fn ShowWindow(hwnd: Handle, how: i32) -> i32;
    fn UpdateWindow(hwnd: Handle) -> i32;
    fn GetClientRect(hwnd: Handle, rect: *mut RECT) -> i32;
    fn MoveWindow(hwnd: Handle, x: i32, y: i32, w: i32, h: i32, repaint: i32) -> i32;
    fn SetWindowTextW(hwnd: Handle, text: *const u16) -> i32;
    fn GetWindowTextLengthW(hwnd: Handle) -> i32;
    fn GetWindowTextW(hwnd: Handle, text: *mut u16, max: i32) -> i32;
    fn PostMessageW(hwnd: Handle, msg: u32, w: usize, l: isize) -> i32;
    fn SendMessageW(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
    fn PostQuitMessage(code: i32);
    fn SetFocus(hwnd: Handle) -> Handle;
    fn GetFocus() -> Handle;
    fn GetKeyState(key: i32) -> i16;
    fn LoadCursorW(inst: Handle, cursor: *const u16) -> Handle;
    fn FillRect(dc: Handle, rect: *const RECT, brush: Handle) -> i32;
    fn DrawFocusRect(dc: Handle, rect: *const RECT) -> i32;
    fn DrawTextW(dc: Handle, text: *mut u16, len: i32, rect: *mut RECT, flags: u32) -> i32;
    fn InvalidateRect(hwnd: Handle, rect: *const RECT, erase: i32) -> i32;
    fn EnableWindow(hwnd: Handle, enabled: i32) -> i32;
    fn SetTimer(hwnd: Handle, id: usize, ms: u32, cb: Handle) -> usize;
    fn KillTimer(hwnd: Handle, id: usize) -> i32;
    fn GetDpiForWindow(hwnd: Handle) -> u32;
    fn GetWindowPlacement(hwnd: Handle, placement: *mut Placement) -> i32;
    fn SetWindowPlacement(hwnd: Handle, placement: *const Placement) -> i32;
    fn SetWindowPos(hwnd: Handle, after: Handle, x: i32, y: i32, w: i32, h: i32, flags: u32)
    -> i32;
    fn MonitorFromWindow(hwnd: Handle, flags: u32) -> Handle;
    fn GetMonitorInfoW(mon: Handle, info: *mut MonitorInfo) -> i32;
}
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(hwnd: Handle, attribute: u32, value: *const c_void, size: u32) -> i32;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateSolidBrush(color: u32) -> Handle;
    fn DeleteObject(object: Handle) -> i32;
    fn GetStockObject(index: i32) -> Handle;
    fn SelectObject(dc: Handle, obj: Handle) -> Handle;
    fn SetTextColor(dc: Handle, color: u32) -> u32;
    fn SetBkColor(dc: Handle, color: u32) -> u32;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16()
        .map(|u| if u == 0 { 0xfffd } else { u })
        .chain(Some(0))
        .collect()
}
fn set_text(hwnd: Handle, s: &str) {
    if !hwnd.is_null() {
        unsafe {
            SetWindowTextW(hwnd, wide(s).as_ptr());
        }
    }
}
fn get_text(hwnd: Handle) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd).clamp(0, 65535);
        let mut text = vec![0; len as usize + 1];
        let actual = GetWindowTextW(hwnd, text.as_mut_ptr(), len + 1).max(0) as usize;
        String::from_utf16_lossy(&text[..actual])
    }
}
fn rect(hwnd: Handle) -> RECT {
    let mut r = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut r);
    }
    r
}
fn font() -> Handle {
    unsafe { GetStockObject(17) }
}

struct Control {
    hwnd: Handle,
    action: Option<Command>,
    selected: bool,
}
struct TabControl {
    id: u64,
    title: String,
    hwnd: Handle,
    close: Handle,
}
struct PanelRow {
    key: (u64, u8),
    controls: Vec<Handle>,
}
struct State {
    hwnd: Cell<Handle>,
    instance: Handle,
    queue: CommandQueue,
    controls: RefCell<BTreeMap<usize, Control>>,
    tabs: RefCell<Vec<TabControl>>,
    containers: RefCell<BTreeMap<u64, Handle>>,
    active: Cell<Option<u64>>,
    panel_rows: RefCell<Vec<PanelRow>>,
    panel: Cell<Panel>,
    panel_offset: Cell<usize>,
    full: Cell<bool>,
    saved: Cell<Option<Placement>>,
    next_id: Cell<usize>,
    address_dirty: Cell<bool>,
    setting_address: Cell<bool>,
    dpi: Cell<u32>,
    bg: Handle,
    button_bg: Handle,
    active_bg: Handle,
}
impl State {
    fn emit(&self, command: Command) {
        self.queue.borrow_mut().push_back(command);
        let hwnd = self.hwnd.get();
        if !hwnd.is_null() {
            unsafe {
                PostMessageW(hwnd, WAKE, 0, 0);
            }
        }
    }
    fn h(&self, id: usize) -> Handle {
        self.controls.borrow().get(&id).map_or(NULL, |c| c.hwnd)
    }
    fn scale(&self, px: i32) -> i32 {
        ((px as i64 * self.dpi.get() as i64 + 48) / 96) as i32
    }
    fn create(
        &self,
        id: usize,
        class: &str,
        title: &str,
        style: u32,
        action: Option<Command>,
    ) -> Result<Handle> {
        let h = unsafe {
            CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(title).as_ptr(),
                WS_CHILD | WS_CLIPSIBLINGS | style,
                0,
                0,
                1,
                1,
                self.hwnd.get(),
                id as Handle,
                self.instance,
                NULL,
            )
        };
        if h.is_null() {
            return Err(Error::from_thread());
        }
        unsafe {
            SendMessageW(h, WM_SETFONT, font() as usize, 1);
            // The original procedure is per control, not per class. Store it before
            // installing the subclass so even destruction can forward native messages.
            let old = GetWindowLongPtrW(h, GWLP_WNDPROC);
            SetWindowLongPtrW(h, GWLP_USERDATA, old);
            SetWindowLongPtrW(h, GWLP_WNDPROC, child_proc as *const () as isize);
        }
        self.controls.borrow_mut().insert(
            id,
            Control {
                hwnd: h,
                action,
                selected: false,
            },
        );
        Ok(h)
    }
    fn button(&self, id: usize, text: &str, action: Command) -> Result<Handle> {
        self.create(id, "BUTTON", text, WS_TABSTOP | BS_OWNERDRAW, Some(action))
    }
    fn dynamic(&self, text: &str, action: Command) -> Result<Handle> {
        let id = self.next_id.get();
        // WM_COMMAND IDs fit in 16 bits. Reuse an ID only after its control is removed.
        let id = (FIRST_DYNAMIC..=65534)
            .cycle()
            .skip(id.saturating_sub(FIRST_DYNAMIC) % (65535 - FIRST_DYNAMIC))
            .take(65535 - FIRST_DYNAMIC)
            .find(|id| !self.controls.borrow().contains_key(id))
            .ok_or_else(Error::from_thread)?;
        self.next_id.set(id + 1);
        self.button(id, text, action)
    }
    fn remove(&self, h: Handle) {
        unsafe {
            DestroyWindow(h);
        }
        self.controls.borrow_mut().retain(|_, c| c.hwnd != h);
    }
    fn select_control(&self, h: Handle, selected: bool) {
        if let Some(c) = self
            .controls
            .borrow_mut()
            .values_mut()
            .find(|c| c.hwnd == h)
        {
            c.selected = selected;
        }
        unsafe {
            InvalidateRect(h, ptr::null(), 0);
        }
    }
    fn place(&self, h: Handle, x: i32, y: i32, width: i32, height: i32, visible: bool) {
        if h.is_null() {
            return;
        }
        unsafe {
            if visible && width > 0 && height > 0 {
                MoveWindow(h, x, y, width, height, 1);
                ShowWindow(h, SW_SHOW);
            } else {
                ShowWindow(h, SW_HIDE);
            }
        }
    }
    fn viewport(&self) -> RECT {
        let r = rect(self.hwnd.get());
        if self.full.get() {
            return r;
        }
        let panel_width = if self.panel.get() != Panel::None {
            self.scale(350).min((r.right / 2).max(0))
        } else {
            0
        };
        RECT {
            left: 0,
            top: self.scale(75).min(r.bottom),
            right: (r.right - panel_width).max(0),
            bottom: (r.bottom - self.scale(25)).max(self.scale(75).min(r.bottom)),
        }
    }
    fn relayout(&self) {
        let r = rect(self.hwnd.get());
        let s = |n| self.scale(n);
        let full = self.full.get();
        let w = r.right.max(0);
        let h = r.bottom.max(0);
        let mut x = s(6);
        let tab_h = s(31);
        let tab_y = s(3);
        let tabs: Vec<_> = self
            .tabs
            .borrow()
            .iter()
            .map(|t| (t.id, t.hwnd, t.close))
            .collect();
        let available = (w - s(42)).max(0);
        let cap = ((available / s(92).max(1)) as usize)
            .max(1)
            .min(tabs.len().max(1));
        let active_idx = tabs
            .iter()
            .position(|t| Some(t.0) == self.active.get())
            .unwrap_or(0);
        let start = active_idx
            .saturating_sub(cap.saturating_sub(1))
            .min(tabs.len().saturating_sub(cap));
        let tab_w = (available / cap as i32).min(s(230));
        for (i, &(_, tab, close)) in tabs.iter().enumerate() {
            let visible = !full && (start..start + cap).contains(&i);
            self.place(tab, x, tab_y, (tab_w - s(25)).max(1), tab_h, visible);
            self.place(close, x + tab_w - s(25), tab_y, s(20), tab_h, visible);
            if visible {
                x += tab_w;
            }
        }
        // New-tab button stays visible even when the visible tab window is full.
        self.place(self.h(ID_NEW), x, tab_y, s(29), tab_h, !full);
        let y = s(39);
        let bh = s(30);
        let bw = s(31);
        let mut x = s(6);
        for id in [ID_BACK, ID_FORWARD, ID_REFRESH] {
            self.place(self.h(id), x, y, bw, bh, !full);
            x += bw + s(3);
        }
        let right = [
            ID_MARK,
            ID_BOOKMARKS,
            ID_DOWNLOADS,
            ID_ADBLOCK,
            ID_EXCEPTION,
            ID_UNLOAD,
            ID_FULL,
            ID_CLOSE,
        ];
        let right_gap = (bw + s(3)) * right.len() as i32;
        let edit_w = (w - x - right_gap - s(5)).max(1);
        self.place(self.h(ID_EDIT), x, y + s(3), edit_w, s(24), !full);
        x += edit_w + s(3);
        for id in right {
            self.place(self.h(id), x, y, bw, bh, !full);
            x += bw + s(3);
        }
        self.place(
            self.h(ID_STATUS),
            s(7),
            (h - s(21)).max(0),
            (w - s(14)).max(0),
            s(18),
            !full,
        );
        let view = self.viewport();
        let panel_on = !full && self.panel.get() != Panel::None;
        let panel_w = w - view.right;
        self.place(
            self.h(ID_PANEL_HEADER),
            view.right + s(8),
            view.top + s(5),
            (panel_w - s(45)).max(0),
            s(28),
            panel_on,
        );
        self.place(
            self.h(ID_PANEL_CLOSE),
            w - s(35),
            view.top + s(5),
            s(28),
            s(25),
            panel_on,
        );
        let rows: Vec<_> = self
            .panel_rows
            .borrow()
            .iter()
            .map(|r| r.controls.clone())
            .collect();
        let mut y = view.top + s(40);
        for (index, controls) in rows.into_iter().enumerate() {
            let line = s(27);
            let needed = if controls.len() > 1 {
                line * 2 + s(3)
            } else {
                line + s(3)
            };
            let skipped = index < self.panel_offset.get();
            let visible = panel_on && !skipped && y + needed < view.bottom;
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
                let bw = (panel_w - s(14)) / (controls.len() as i32 - 1);
                let mut x = view.right + s(7);
                for &c in &controls[1..] {
                    self.place(c, x, y + line, bw - s(2), line, visible);
                    x += bw;
                }
            }
            if !skipped {
                y += needed;
            }
        }
        unsafe {
            InvalidateRect(self.hwnd.get(), ptr::null(), 1);
        }
    }
    fn init(&self) -> Result<()> {
        self.create(
            ID_EDIT,
            "EDIT",
            "",
            WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
            None,
        )?;
        self.create(ID_STATUS, "STATIC", "Готово", 0, None)?;
        self.create(ID_PANEL_HEADER, "STATIC", "", 0, None)?;
        for (id, text, command) in [
            (ID_BACK, "←", Command::Back),
            (ID_FORWARD, "→", Command::Forward),
            (ID_REFRESH, "↻", Command::Reload),
            (ID_NEW, "+", Command::NewTab),
            (ID_CLOSE, "×", Command::CloseActive),
            (ID_MARK, "☆", Command::ToggleBookmark),
            (ID_BOOKMARKS, "☰", Command::ToggleBookmarks),
            (ID_DOWNLOADS, "↓", Command::ToggleDownloads),
            (ID_ADBLOCK, "AD", Command::ToggleAdBlock),
            (ID_EXCEPTION, "EX", Command::ToggleSiteException),
            (ID_UNLOAD, "Zz", Command::UnloadActive),
            (ID_FULL, "□", Command::ToggleFullscreen),
            (ID_PANEL_CLOSE, "×", Command::ToggleDownloads),
        ] {
            self.button(id, text, command)?;
        }
        self.relayout();
        Ok(())
    }
    fn shortcut(&self, key: usize) -> bool {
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
            (0x44, true, _, false) => Command::ToggleBookmark,
            (0x42, true, _, false) => Command::ToggleBookmarks,
            (0x7a, false, _, false) => Command::ToggleFullscreen,
            (0x1b, false, _, false) if self.full.get() => Command::ExitFullscreen,
            _ => return false,
        };
        self.emit(cmd);
        true
    }
    fn scroll_panel(&self, down: bool) {
        let limit = self.panel_rows.borrow().len().saturating_sub(1);
        let old = self.panel_offset.get();
        self.panel_offset.set(if down {
            old.saturating_add(1).min(limit)
        } else {
            old.saturating_sub(1)
        });
        self.relayout();
    }
    fn move_focus(&self, reverse: bool) {
        // The entire chrome uses ordinary Win32 controls; Tab cycles visible, enabled controls.
        let current = unsafe { GetFocus() };
        let handles: Vec<_> = self
            .controls
            .borrow()
            .iter()
            .filter(|(id, _)| **id != ID_STATUS && **id != ID_PANEL_HEADER)
            .map(|(_, c)| c.hwnd)
            .filter(|&h| unsafe {
                IsWindowEnabled(h) != 0
                    && (GetWindowLongPtrW(h, GWL_STYLE) as u32 & (WS_VISIBLE | WS_TABSTOP))
                        == (WS_VISIBLE | WS_TABSTOP)
            })
            .collect();
        if handles.is_empty() {
            return;
        }
        let idx = handles.iter().position(|&h| h == current).unwrap_or(0);
        let i = if reverse {
            (idx + handles.len() - 1) % handles.len()
        } else {
            (idx + 1) % handles.len()
        };
        unsafe {
            SetFocus(handles[i]);
        }
    }
}

unsafe fn get_state<'a>(hwnd: Handle) -> Option<&'a State> {
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State).as_ref() }
}
// This native child belongs to a single browser tab. It is not a top-level host,
// and an engine close notification must not propagate into the main WM_CLOSE.
unsafe extern "system" fn container_proc(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize {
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
unsafe extern "system" fn child_proc(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize {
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
        if msg == WM_MOUSEWHEEL && state.panel.get() != Panel::None && !state.full.get() {
            let on_panel = state
                .panel_rows
                .borrow()
                .iter()
                .any(|r| r.controls.contains(&hwnd));
            if on_panel {
                state.scroll_panel(((w >> 16) as i16) < 0);
                return 0;
            }
        }
        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            if state.shortcut(w) {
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
            if is_edit && w == 0x41 && GetKeyState(0x11) < 0 {
                SendMessageW(hwnd, EM_SETSEL, 0, -1);
                return 0;
            }
        }
        if msg == WM_CHAR && (w == 9 || (is_edit && (w == 13 || w == 1))) {
            return 0;
        }
        if msg == WM_KEYUP && (w == 9 || (is_edit && w == 13)) {
            return 0;
        }
        CallWindowProcW(orig, hwnd, msg, w, l)
    }
}
unsafe extern "system" fn window_proc(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize {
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
                state.dpi.set((w as u32 & 0xffff).max(96));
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
                mm.min_track.x = state.scale(610);
                mm.min_track.y = state.scale(370);
                0
            }
            0x113 => {
                state.emit(Command::Tick);
                0
            } // WM_TIMER
            WM_KEYDOWN | WM_SYSKEYDOWN if state.shortcut(w) => 0,
            WM_MOUSEWHEEL if state.panel.get() != Panel::None && !state.full.get() => {
                state.scroll_panel(((w >> 16) as i16) < 0);
                0
            }
            WM_COMMAND => {
                let id = w & 0xffff;
                let code = (w >> 16) & 0xffff;
                if id == ID_EDIT && code == EN_CHANGE && !state.setting_address.get() {
                    state.address_dirty.set(true);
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
                let selected = state
                    .controls
                    .borrow()
                    .get(&(item.id as usize))
                    .is_some_and(|c| c.selected);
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
                let old = SelectObject(item.dc, font());
                let mut text = wide(&get_text(item.hwnd));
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

pub struct Window {
    state: Box<State>,
}
impl Window {
    pub fn new(queue: CommandQueue) -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let name = wide("ChromeRustHostWindow");
            let class = WndClass {
                style: 3,
                proc: Some(window_proc),
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                icon: NULL,
                cursor: LoadCursorW(NULL, 32512usize as *const u16),
                brush: NULL,
                menu: ptr::null(),
                name: name.as_ptr(),
            };
            if RegisterClassW(&class) == 0 {
                let error = Error::from_thread();
                if error.code().0 != 0x80070582_u32 as i32 {
                    return Err(error);
                }
            }
            let tab_class_name = wide(TAB_CONTAINER_CLASS);
            let tab_class = WndClass {
                proc: Some(container_proc),
                name: tab_class_name.as_ptr(),
                ..class
            };
            if RegisterClassW(&tab_class) == 0 {
                let error = Error::from_thread();
                if error.code().0 != 0x80070582_u32 as i32 {
                    return Err(error);
                }
            }
            let mut state = Box::new(State {
                hwnd: Cell::new(NULL),
                instance,
                queue,
                controls: RefCell::new(BTreeMap::new()),
                tabs: RefCell::new(Vec::new()),
                containers: RefCell::new(BTreeMap::new()),
                active: Cell::new(None),
                panel_rows: RefCell::new(Vec::new()),
                panel: Cell::new(Panel::None),
                panel_offset: Cell::new(0),
                full: Cell::new(false),
                saved: Cell::new(None),
                next_id: Cell::new(FIRST_DYNAMIC),
                address_dirty: Cell::new(false),
                setting_address: Cell::new(false),
                dpi: Cell::new(96),
                bg: CreateSolidBrush(BACKGROUND),
                button_bg: CreateSolidBrush(CONTROL),
                active_bg: CreateSolidBrush(ACTIVE),
            });
            let window = CreateWindowExW(
                0,
                name.as_ptr(),
                wide("Chrome-Rust").as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                i32::MIN,
                i32::MIN,
                1120,
                760,
                NULL,
                NULL,
                instance,
                (&mut *state as *mut State).cast(),
            );
            let result = Self { state };
            if window.is_null() {
                return Err(Error::from_thread());
            }
            let dark = 1i32;
            DwmSetWindowAttribute(
                window,
                20,
                (&dark as *const i32).cast(),
                mem::size_of::<i32>() as u32,
            );
            result.state.dpi.set(GetDpiForWindow(window).max(96));
            result.state.init()?;
            SetTimer(window, 1, 500, NULL);
            Ok(result)
        }
    }
    pub fn hwnd(&self) -> HWND {
        HWND(self.state.hwnd.get())
    }
    pub fn show(&self) {
        unsafe {
            ShowWindow(self.state.hwnd.get(), SW_SHOW);
            UpdateWindow(self.state.hwnd.get());
        }
    }
    pub fn destroy(&self) {
        let h = self.state.hwnd.get();
        if !h.is_null() {
            unsafe {
                if IsWindow(h) != 0 {
                    DestroyWindow(h);
                }
            }
        }
    }
    pub fn viewport(&self) -> RECT {
        self.state.viewport()
    }

    /// Creates a native parent dedicated to one tab. The browser widget is parented
    /// inside it at local (0,0), never directly to the top-level chrome window.
    pub fn create_tab_container(&self, id: u64) -> Result<HWND> {
        if let Some(existing) = self.tab_container(id) {
            return Ok(existing);
        }
        let parent = self.state.hwnd.get();
        let bounds = self.viewport();
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                wide(TAB_CONTAINER_CLASS).as_ptr(),
                wide("").as_ptr(),
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                bounds.left,
                bounds.top,
                (bounds.right - bounds.left).max(0),
                (bounds.bottom - bounds.top).max(0),
                parent,
                NULL,
                self.state.instance,
                NULL,
            )
        };
        if hwnd.is_null() {
            return Err(Error::from_thread());
        }
        self.state.containers.borrow_mut().insert(id, hwnd);
        if self.state.active.get() == Some(id) {
            self.show_tab_container(id, true);
        }
        Ok(HWND(hwnd))
    }

    pub fn tab_container(&self, id: u64) -> Option<HWND> {
        let hwnd = self.state.containers.borrow().get(&id).copied()?;
        if unsafe { IsWindow(hwnd) } != 0 {
            Some(HWND(hwnd))
        } else {
            None
        }
    }

    /// Showing one container always hides all siblings. No focus is taken from
    /// the address editor; the engine's active-browser focus policy runs separately.
    pub fn show_tab_container(&self, id: u64, visible: bool) {
        let Some(hwnd) = self.tab_container(id) else {
            return;
        };
        if visible {
            let siblings: Vec<_> = self
                .state
                .containers
                .borrow()
                .iter()
                .filter(|(other, _)| **other != id)
                .map(|(_, value)| *value)
                .collect();
            // Win32 visibility changes can synchronously re-enter the host.
            for sibling in siblings {
                unsafe {
                    if IsWindow(sibling) != 0 {
                        ShowWindow(sibling, SW_HIDE);
                    }
                }
            }
            self.resize_tab_container(id);
        }
        unsafe {
            ShowWindow(hwnd.0, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    /// Sets the container's physical-pixel client placement. The engine is
    /// responsible for sizing its own child widget to (0,0,width,height).
    pub fn resize_tab_container(&self, id: u64) {
        let Some(hwnd) = self.tab_container(id) else {
            return;
        };
        let r = self.viewport();
        unsafe {
            SetWindowPos(
                hwnd.0,
                NULL,
                r.left,
                r.top,
                (r.right - r.left).max(0),
                (r.bottom - r.top).max(0),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    /// Release only after the CEF adapter has completed the corresponding
    /// browser's close; never call this while it still owns a live widget.
    pub fn destroy_tab_container(&self, id: u64) {
        let hwnd = self.state.containers.borrow_mut().remove(&id);
        // Drop the map borrow before native destruction; WM_NCDESTROY also
        // clears stale entries and must be able to access the map.
        if let Some(hwnd) = hwnd {
            unsafe {
                if IsWindow(hwnd) != 0 && DestroyWindow(hwnd) == 0 && IsWindow(hwnd) != 0 {
                    self.state.containers.borrow_mut().insert(id, hwnd);
                }
            }
        }
    }
    pub fn set_adblock(&self, enabled: bool, excepted: bool) {
        let s = &self.state;
        s.select_control(s.h(ID_ADBLOCK), enabled);
        s.select_control(s.h(ID_EXCEPTION), excepted);
        set_text(s.h(ID_ADBLOCK), if enabled { "AD" } else { "AD×" });
        set_text(s.h(ID_EXCEPTION), if excepted { "EX✓" } else { "EX" });
    }
    pub fn set_nav(&self, back: bool, forward: bool) {
        unsafe {
            EnableWindow(self.state.h(ID_BACK), i32::from(back));
            EnableWindow(self.state.h(ID_FORWARD), i32::from(forward));
        }
    }
    pub fn focus_address(&self) {
        let h = self.state.h(ID_EDIT);
        unsafe {
            SetFocus(h);
            SendMessageW(h, EM_SETSEL, 0, -1);
        }
    }
    pub fn set_address(&self, value: &str) {
        let h = self.state.h(ID_EDIT);
        if self.state.address_dirty.get() && unsafe { GetFocus() } == h {
            return;
        }
        self.force_address(value);
    }
    pub fn force_address(&self, value: &str) {
        let h = self.state.h(ID_EDIT);
        self.state.address_dirty.set(false);
        if get_text(h) == value {
            return;
        }
        self.state.setting_address.set(true);
        set_text(h, value);
        self.state.setting_address.set(false);
        self.state.address_dirty.set(false);
    }
    pub fn set_status(&self, value: &str) {
        let h = self.state.h(ID_STATUS);
        if get_text(h) != value {
            set_text(h, value);
        }
    }
    pub fn set_tabs(&self, tabs: &[TabView], active: Option<u64>) {
        let s = &self.state;
        let changed = s.active.replace(active) != active;
        if changed {
            s.address_dirty.set(false);
        }
        if !changed {
            let old = s.tabs.borrow();
            if old.len() == tabs.len()
                && old.iter().zip(tabs).all(|(t, v)| {
                    t.id == v.id
                        && t.title == format!("{}{}", if v.audible { "♫ " } else { "" }, v.title)
                })
            {
                return;
            }
        }
        let mut previous = mem::take(&mut *s.tabs.borrow_mut());
        let mut new = Vec::new();
        for view in tabs {
            let title = format!("{}{}", if view.audible { "♫ " } else { "" }, view.title);
            let t = if let Some(i) = previous.iter().position(|t| t.id == view.id) {
                let mut old = previous.remove(i);
                if old.title != title {
                    set_text(old.hwnd, &title);
                    old.title = title;
                }
                old
            } else {
                let Ok(hwnd) = s.dynamic(&title, Command::SelectTab(view.id)) else {
                    break;
                };
                let Ok(close) = s.dynamic("×", Command::CloseTab(view.id)) else {
                    s.remove(hwnd);
                    break;
                };
                TabControl {
                    id: view.id,
                    title,
                    hwnd,
                    close,
                }
            };
            s.select_control(t.hwnd, Some(t.id) == active);
            s.select_control(t.close, Some(t.id) == active);
            new.push(t);
        }
        for t in previous {
            s.remove(t.hwnd);
            s.remove(t.close);
        }
        *s.tabs.borrow_mut() = new;
        s.relayout();
    }
    fn clear_panel(&self) {
        let rows = mem::take(&mut *self.state.panel_rows.borrow_mut());
        for row in rows {
            for h in row.controls {
                self.state.remove(h);
            }
        }
    }
    pub fn set_panel(&self, panel: Panel) {
        if self.state.panel.replace(panel) == panel {
            return;
        }
        self.state.panel_offset.set(0);
        self.clear_panel();
        set_text(
            self.state.h(ID_PANEL_HEADER),
            match panel {
                Panel::None => "",
                Panel::Downloads => "Загрузки",
                Panel::Bookmarks => "Закладки",
            },
        );
        self.state.relayout();
    }
    pub fn set_downloads(&self, views: &[DownloadView]) {
        if self.state.panel.get() != Panel::Downloads {
            return;
        }
        let s = &self.state;
        let mask = |v: &DownloadView| {
            u8::from(v.can_pause)
                | u8::from(v.can_resume) << 1
                | u8::from(v.can_cancel) << 2
                | u8::from(!v.active && !v.path.is_empty()) << 3
        };
        let desired: Vec<_> = views
            .iter()
            .map(|v| ((v.id, mask(v)), format!("{} · {}", v.label, v.detail)))
            .collect();
        {
            let rows = s.panel_rows.borrow();
            if rows.len() == desired.len() && rows.iter().zip(&desired).all(|(r, d)| r.key == d.0) {
                let updates: Vec<_> = rows
                    .iter()
                    .zip(&desired)
                    .map(|(r, d)| (r.controls[0], d.1.clone()))
                    .collect();
                drop(rows);
                for (h, t) in updates {
                    if get_text(h) != t {
                        set_text(h, &t);
                    }
                }
                return;
            }
        }
        self.clear_panel();
        let mut rows = Vec::new();
        for (v, (key, title)) in views.iter().zip(desired) {
            let Ok(h) = s.dynamic(&title, Command::OpenDownloadFolder(v.id)) else {
                break;
            };
            let mut controls = vec![h];
            for (enabled, text, cmd) in [
                (v.can_pause, "Пауза", Command::PauseDownload(v.id)),
                (v.can_resume, "Продолжить", Command::ResumeDownload(v.id)),
                (v.can_cancel, "Отмена", Command::CancelDownload(v.id)),
                (
                    !v.active && !v.path.is_empty(),
                    "Папка",
                    Command::OpenDownloadFolder(v.id),
                ),
            ] {
                if enabled && let Ok(h) = s.dynamic(text, cmd) {
                    controls.push(h);
                }
            }
            rows.push(PanelRow { key, controls });
        }
        s.panel_offset
            .set(s.panel_offset.get().min(rows.len().saturating_sub(1)));
        *s.panel_rows.borrow_mut() = rows;
        s.relayout();
    }
    pub fn set_bookmarks(&self, views: &[(String, String)]) {
        if self.state.panel.get() != Panel::Bookmarks {
            return;
        }
        let s = &self.state;
        let desired: Vec<_> = views
            .iter()
            .map(|(title, url)| if title.is_empty() { url } else { title })
            .collect();
        {
            let rows = s.panel_rows.borrow();
            if rows.len() == desired.len()
                && rows
                    .iter()
                    .zip(&desired)
                    .all(|(r, t)| get_text(r.controls[0]) == t.as_str())
            {
                return;
            }
        }
        self.clear_panel();
        let mut rows = Vec::new();
        for (i, title) in desired.iter().enumerate() {
            if let Ok(h) = s.dynamic(title, Command::OpenBookmark(i)) {
                rows.push(PanelRow {
                    key: (i as u64, 0),
                    controls: vec![h],
                });
            }
        }
        s.panel_offset
            .set(s.panel_offset.get().min(rows.len().saturating_sub(1)));
        *s.panel_rows.borrow_mut() = rows;
        s.relayout();
    }
    pub fn set_fullscreen(&self, full: bool) {
        let s = &self.state;
        if s.full.get() == full {
            return;
        }
        let hwnd = s.hwnd.get();
        unsafe {
            if full {
                let mut placement = Placement {
                    length: mem::size_of::<Placement>() as u32,
                    ..Default::default()
                };
                if GetWindowPlacement(hwnd, &mut placement) == 0 {
                    return;
                }
                let mut info = MonitorInfo {
                    size: mem::size_of::<MonitorInfo>() as u32,
                    monitor: RECT::default(),
                    work: RECT::default(),
                    flags: 0,
                };
                if GetMonitorInfoW(MonitorFromWindow(hwnd, 2), &mut info) == 0 {
                    return;
                }
                s.saved.set(Some(placement));
                s.full.set(true);
                ShowWindow(hwnd, SW_RESTORE);
                SetWindowLongPtrW(
                    hwnd,
                    GWL_STYLE,
                    (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN) as isize,
                );
                let r = info.monitor;
                SetWindowPos(
                    hwnd,
                    NULL,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            } else {
                s.full.set(false);
                SetWindowLongPtrW(
                    hwnd,
                    GWL_STYLE,
                    (WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN) as isize,
                );
                if let Some(p) = s.saved.take() {
                    SetWindowPlacement(hwnd, &p);
                }
                SetWindowPos(
                    hwnd,
                    NULL,
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE | 1 | 2,
                );
            }
        }
        s.relayout();
        s.emit(Command::Resize);
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        self.destroy();
        unsafe {
            for h in [self.state.bg, self.state.button_bg, self.state.active_bg] {
                if !h.is_null() {
                    DeleteObject(h);
                }
            }
        }
    }
}
