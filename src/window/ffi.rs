//! Win32 ABI declarations and minimal handle/text helpers.
use super::{RECT, c_void, ptr};

// The bindings here use the Win32 ABI directly. Keeping the handles and RECT in the
// public windows crate types allows the host to pass them directly to CEF.
pub(super) type Handle = *mut c_void;
pub(super) type Proc = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;
pub(super) const NULL: Handle = ptr::null_mut();
pub(super) const WM_CREATE: u32 = 1;
pub(super) const WM_DESTROY: u32 = 2;
pub(super) const WM_SIZE: u32 = 5;
pub(super) const SIZE_MINIMIZED: usize = 1;
pub(super) const WM_SETFOCUS: u32 = 7;
pub(super) const WM_KILLFOCUS: u32 = 8;
pub(super) const WM_MOUSEMOVE: u32 = 0x200;
pub(super) const WM_MOUSELEAVE: u32 = 0x2a3;
pub(super) const WM_CLOSE: u32 = 0x10;
pub(super) const WM_ERASEBKGND: u32 = 0x14;
pub(super) const WM_GETMINMAXINFO: u32 = 0x24;
pub(super) const WM_DRAWITEM: u32 = 0x2b;
pub(super) const WM_SETFONT: u32 = 0x30;
pub(super) const WM_SETICON: u32 = 0x80;
pub(super) const WM_NCCREATE: u32 = 0x81;
pub(super) const WM_NCDESTROY: u32 = 0x82;
pub(super) const WM_NCCALCSIZE: u32 = 0x83;
pub(super) const WM_NCHITTEST: u32 = 0x84;
pub(super) const HTCLIENT: isize = 1;
pub(super) const HTCAPTION: isize = 2;
pub(super) const SM_CXSIZEFRAME: i32 = 32;
pub(super) const SM_CYSIZEFRAME: i32 = 33;
pub(super) const SM_CXPADDEDBORDER: i32 = 92;
pub(super) const SC_MINIMIZE: usize = 0xf020;
pub(super) const SC_MAXIMIZE: usize = 0xf030;
pub(super) const SC_CLOSE: usize = 0xf060;
pub(super) const SC_RESTORE: usize = 0xf120;
pub(super) const WM_KEYDOWN: u32 = 0x100;
pub(super) const WM_KEYUP: u32 = 0x101;
pub(super) const WM_CHAR: u32 = 0x102;
pub(super) const WM_SYSKEYDOWN: u32 = 0x104;
pub(super) const WM_MOUSEWHEEL: u32 = 0x20a;
pub(super) const WM_COMMAND: u32 = 0x111;
pub(super) const WM_SYSCOMMAND: u32 = 0x112;
pub(super) const WM_CTLCOLOREDIT: u32 = 0x133;
pub(super) const WM_CTLCOLORSTATIC: u32 = 0x138;
pub(super) const WM_DPICHANGED: u32 = 0x02e0;
pub(super) const EM_SETSEL: u32 = 0xb1;
pub(super) const BM_CLICK: u32 = 0xf5;
pub(super) const EM_SETCUEBANNER: u32 = 0x1501;
pub(super) const GWLP_USERDATA: i32 = -21;
pub(super) const GWLP_WNDPROC: i32 = -4;
pub(super) const GWL_STYLE: i32 = -16;
pub(super) const WS_VISIBLE: u32 = 0x10000000;
pub(super) const WS_CHILD: u32 = 0x40000000;
pub(super) const WS_TABSTOP: u32 = 0x00010000;
pub(super) const WS_OVERLAPPEDWINDOW: u32 = 0x00cf0000;
pub(super) const WS_CLIPCHILDREN: u32 = 0x02000000;
pub(super) const WS_CLIPSIBLINGS: u32 = 0x04000000;
pub(super) const WS_POPUP: u32 = 0x80000000;
pub(super) const BS_OWNERDRAW: u32 = 0x0b;
pub(super) const SS_OWNERDRAW: u32 = 0x0d;
pub(super) const ES_AUTOHSCROLL: u32 = 0x80;
pub(super) const SWP_NOSIZE: u32 = 1;
pub(super) const SWP_NOMOVE: u32 = 2;
pub(super) const SWP_SHOWWINDOW: u32 = 0x40;
pub(super) const SWP_HIDEWINDOW: u32 = 0x80;
pub(super) const SWP_NOZORDER: u32 = 4;
pub(super) const SWP_NOACTIVATE: u32 = 0x10;
pub(super) const SWP_FRAMECHANGED: u32 = 0x20;
pub(super) const SW_SHOW: i32 = 5;
pub(super) const SW_RESTORE: i32 = 9;
pub(super) const ODS_SELECTED: u32 = 1;
pub(super) const ODS_DISABLED: u32 = 4;
pub(super) const ODS_FOCUS: u32 = 0x10;
pub(super) const EN_CHANGE: usize = 0x300;
#[repr(C)]
pub(super) struct WndClass {
    pub(super) style: u32,
    pub(super) proc: Option<Proc>,
    pub(super) cls_extra: i32,
    pub(super) wnd_extra: i32,
    pub(super) instance: Handle,
    pub(super) icon: Handle,
    pub(super) cursor: Handle,
    pub(super) brush: Handle,
    pub(super) menu: *const u16,
    pub(super) name: *const u16,
}
#[repr(C)]
pub(super) struct CreateStruct {
    pub(super) param: Handle,
    pub(super) instance: Handle,
    pub(super) menu: Handle,
    pub(super) parent: Handle,
    pub(super) cy: i32,
    pub(super) cx: i32,
    pub(super) y: i32,
    pub(super) x: i32,
    pub(super) style: i32,
    pub(super) name: *const u16,
    pub(super) class: *const u16,
    pub(super) exstyle: u32,
}
#[repr(C)]
pub(super) struct DrawItem {
    pub(super) kind: u32,
    pub(super) id: u32,
    pub(super) item: u32,
    pub(super) action: u32,
    pub(super) state: u32,
    pub(super) hwnd: Handle,
    pub(super) dc: Handle,
    pub(super) rect: RECT,
    pub(super) data: usize,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct Point {
    pub(super) x: i32,
    pub(super) y: i32,
}
#[repr(C)]
pub(super) struct TrackMouse {
    pub(super) size: u32,
    pub(super) flags: u32,
    pub(super) hwnd: Handle,
    pub(super) hover_time: u32,
}
#[repr(C)]
pub(super) struct MinMax {
    pub(super) reserved: Point,
    pub(super) max_size: Point,
    pub(super) max_pos: Point,
    pub(super) min_track: Point,
    pub(super) max_track: Point,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct Placement {
    pub(super) length: u32,
    pub(super) flags: u32,
    pub(super) show: u32,
    pub(super) min: Point,
    pub(super) max: Point,
    pub(super) normal: RECT,
}
#[repr(C)]
pub(super) struct MonitorInfo {
    pub(super) size: u32,
    pub(super) monitor: RECT,
    pub(super) work: RECT,
    pub(super) flags: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub(super) fn GetModuleHandleW(name: *const u16) -> Handle;
}
#[link(name = "user32")]
unsafe extern "system" {
    pub(super) fn RegisterClassW(class: *const WndClass) -> u16;
    pub(super) fn CreateWindowExW(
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
    pub(super) fn DefWindowProcW(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
    pub(super) fn CallWindowProcW(
        proc: Option<Proc>,
        hwnd: Handle,
        msg: u32,
        w: usize,
        l: isize,
    ) -> isize;
    #[cfg_attr(target_pointer_width = "32", link_name = "SetWindowLongW")]
    pub(super) fn SetWindowLongPtrW(hwnd: Handle, index: i32, val: isize) -> isize;
    #[cfg_attr(target_pointer_width = "32", link_name = "GetWindowLongW")]
    pub(super) fn GetWindowLongPtrW(hwnd: Handle, index: i32) -> isize;
    pub(super) fn GetParent(hwnd: Handle) -> Handle;
    pub(super) fn GetTopWindow(hwnd: Handle) -> Handle;
    pub(super) fn GetSystemMenu(hwnd: Handle, revert: i32) -> Handle;
    pub(super) fn InsertMenuW(
        menu: Handle,
        position: u32,
        flags: u32,
        id: usize,
        label: *const u16,
    ) -> i32;
    pub(super) fn TrackMouseEvent(event: *mut TrackMouse) -> i32;
    pub(super) fn ScreenToClient(hwnd: Handle, point: *mut Point) -> i32;
    pub(super) fn IsWindow(hwnd: Handle) -> i32;
    pub(super) fn IsZoomed(hwnd: Handle) -> i32;
    pub(super) fn IsIconic(hwnd: Handle) -> i32;
    pub(super) fn IsWindowEnabled(hwnd: Handle) -> i32;
    pub(super) fn DestroyWindow(hwnd: Handle) -> i32;
    pub(super) fn ShowWindow(hwnd: Handle, how: i32) -> i32;
    pub(super) fn UpdateWindow(hwnd: Handle) -> i32;
    pub(super) fn GetClientRect(hwnd: Handle, rect: *mut RECT) -> i32;
    pub(super) fn SetWindowTextW(hwnd: Handle, text: *const u16) -> i32;
    pub(super) fn GetWindowTextLengthW(hwnd: Handle) -> i32;
    pub(super) fn GetWindowTextW(hwnd: Handle, text: *mut u16, max: i32) -> i32;
    pub(super) fn PostMessageW(hwnd: Handle, msg: u32, w: usize, l: isize) -> i32;
    pub(super) fn SendMessageW(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
    pub(super) fn PostQuitMessage(code: i32);
    pub(super) fn SetFocus(hwnd: Handle) -> Handle;
    pub(super) fn GetFocus() -> Handle;
    pub(super) fn GetKeyState(key: i32) -> i16;
    pub(super) fn LoadCursorW(inst: Handle, cursor: *const u16) -> Handle;
    pub(super) fn CreateIconFromResourceEx(
        bits: *mut u8,
        size: u32,
        icon: i32,
        version: u32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> Handle;
    pub(super) fn DestroyIcon(icon: Handle) -> i32;
    pub(super) fn FillRect(dc: Handle, rect: *const RECT, brush: Handle) -> i32;
    pub(super) fn DrawTextW(
        dc: Handle,
        text: *mut u16,
        len: i32,
        rect: *mut RECT,
        flags: u32,
    ) -> i32;
    pub(super) fn InvalidateRect(hwnd: Handle, rect: *const RECT, erase: i32) -> i32;
    pub(super) fn EnableWindow(hwnd: Handle, enabled: i32) -> i32;
    pub(super) fn SetTimer(hwnd: Handle, id: usize, ms: u32, cb: Handle) -> usize;
    pub(super) fn KillTimer(hwnd: Handle, id: usize) -> i32;
    pub(super) fn GetDpiForWindow(hwnd: Handle) -> u32;
    pub(super) fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
    pub(super) fn GetWindowPlacement(hwnd: Handle, placement: *mut Placement) -> i32;
    pub(super) fn SetWindowPlacement(hwnd: Handle, placement: *const Placement) -> i32;
    pub(super) fn SetWindowPos(
        hwnd: Handle,
        after: Handle,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        flags: u32,
    ) -> i32;
    pub(super) fn MonitorFromWindow(hwnd: Handle, flags: u32) -> Handle;
    pub(super) fn MonitorFromRect(rect: *const RECT, flags: u32) -> Handle;
    pub(super) fn GetMonitorInfoW(mon: Handle, info: *mut MonitorInfo) -> i32;
}
#[link(name = "dwmapi")]
unsafe extern "system" {
    pub(super) fn DwmSetWindowAttribute(
        hwnd: Handle,
        attribute: u32,
        value: *const c_void,
        size: u32,
    ) -> i32;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    pub(super) fn CreateSolidBrush(color: u32) -> Handle;
    pub(super) fn CreateFontW(
        height: i32,
        width: i32,
        escape: i32,
        orient: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike: u32,
        charset: u32,
        out: u32,
        clip: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> Handle;
    pub(super) fn DeleteObject(object: Handle) -> i32;
    pub(super) fn GetStockObject(index: i32) -> Handle;
    pub(super) fn SelectObject(dc: Handle, obj: Handle) -> Handle;
    pub(super) fn SetTextColor(dc: Handle, color: u32) -> u32;
    pub(super) fn SetBkColor(dc: Handle, color: u32) -> u32;
    pub(super) fn SetBkMode(dc: Handle, mode: i32) -> i32;
    pub(super) fn SaveDC(dc: Handle) -> i32;
    pub(super) fn RestoreDC(dc: Handle, saved: i32) -> i32;
    pub(super) fn SetDCBrushColor(dc: Handle, color: u32) -> u32;
    pub(super) fn SetDCPenColor(dc: Handle, color: u32) -> u32;
    pub(super) fn RoundRect(dc: Handle, l: i32, t: i32, r: i32, b: i32, ew: i32, eh: i32) -> i32;
}

pub(super) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16()
        .map(|u| if u == 0 { 0xfffd } else { u })
        .chain(Some(0))
        .collect()
}
pub(super) fn set_text(hwnd: Handle, s: &str) {
    if !hwnd.is_null() {
        unsafe {
            SetWindowTextW(hwnd, wide(s).as_ptr());
        }
    }
}
pub(super) fn get_text(hwnd: Handle) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd).clamp(0, 65535);
        let mut text = vec![0; len as usize + 1];
        let actual = GetWindowTextW(hwnd, text.as_mut_ptr(), len + 1).max(0) as usize;
        String::from_utf16_lossy(&text[..actual])
    }
}
pub(super) fn rect(hwnd: Handle) -> RECT {
    let mut r = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut r);
    }
    r
}
pub(super) fn font() -> Handle {
    unsafe { GetStockObject(17) }
}
