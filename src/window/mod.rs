//! Native Win32 chrome; handlers enqueue host commands and never call CEF.
#![allow(clippy::too_many_arguments)]

use crate::app_types::{Command, CommandQueue, DownloadView, Panel, TabView, WAKE};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    ffi::c_void,
    mem, ptr,
    rc::Rc,
    time::Instant,
};
use windows::{
    Win32::Foundation::{HWND, RECT},
    core::{Error, Result},
};

mod chrome;
mod controls;
mod ffi;
mod keyboard;
mod layout;
mod messages;
mod paint;
mod panels;
mod settings;
mod tabs;
mod theme;

use crate::app_types::keymap as shortcuts;
use crate::{
    model::ThemePalette,
    presentation::{self as visual, brand, feedback, history},
};
use ffi::*;
use messages::{child_proc, container_proc, window_proc};

const ID_WINDOW_MIN: usize = 7;
const ID_WINDOW_MAX: usize = 8;
const ID_WINDOW_CLOSE: usize = 9;
const ID_EDIT: usize = 10;
const ID_STATUS: usize = 11;
const ID_BACK: usize = 12;
const ID_FORWARD: usize = 13;
const ID_REFRESH: usize = 14;
const ID_NEW: usize = 15;
const ID_MARK: usize = 17;
const ID_BOOKMARKS: usize = 18;
const ID_DOWNLOADS: usize = 19;
const ID_ADBLOCK: usize = 20;
const ID_UNLOAD: usize = 21;
const ID_FULL: usize = 22;
const ID_PANEL_CLOSE: usize = 23;
const ID_PANEL_HEADER: usize = 24;
const ID_EXCEPTION: usize = 25;
const ID_TAB_PREV: usize = 26;
const ID_TAB_NEXT: usize = 27;
const ID_PANEL_UP: usize = 28;
const ID_PANEL_DOWN: usize = 29;
const ID_HISTORY: usize = 30;
const ID_HISTORY_RECORD: usize = 31;
const ID_HISTORY_CLEAR: usize = 32;
const ID_HISTORY_INFO: usize = 33;
const GPU_MENU_COMMAND: usize = 0x1f00;
const SETTINGS_MENU_COMMAND: usize = 0x1f10;
const FULLSCREEN_MENU_COMMAND: usize = 0x1f20;
const ID_SETTINGS_CHECK: usize = 34;
const ID_SETTINGS_AUTO: usize = 35;
const ID_SETTINGS_RELEASE: usize = 36;
const ID_SETTINGS_GPU: usize = 37;
const ID_SETTINGS_STATUS: usize = 38;
const ID_SETTINGS_BALANCED: usize = 39;
const ID_SETTINGS_UPDATES: usize = 40;
const ID_SETTINGS_GEAR: usize = 41;
const ID_SETTINGS_GAMING: usize = 44;
const ID_SETTINGS_LOW_MEMORY: usize = 42;
const ID_SETTINGS_RESOURCES: usize = 43;
const ID_BOOKMARK_PAGE_PREV: usize = 45;
const ID_BOOKMARK_PAGE_NEXT: usize = 46;
const ID_BOOKMARK_PAGE_INFO: usize = 47;
const FIRST_DYNAMIC: usize = 100;
const TAB_CONTAINER_CLASS: &str = "ChromeRustTabContainer";
struct Control {
    hwnd: Handle,
    action: Option<Command>,
    selected: bool,
    display: Option<String>,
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
    stable_url: Option<String>,
    download_view: Option<Rc<DownloadView>>,
}
struct State {
    hwnd: Cell<Handle>,
    instance: Handle,
    queue: CommandQueue,
    controls: RefCell<BTreeMap<usize, Control>>,
    tabs: RefCell<Vec<TabControl>>,
    containers: RefCell<BTreeMap<u64, Handle>>,
    engine_children: RefCell<BTreeMap<Handle, Handle>>,
    active: Cell<Option<u64>>,
    placements: RefCell<BTreeMap<Handle, layout::ChildPlacement>>,
    placement_epoch: Cell<u64>,
    painted_layout: Cell<Option<(layout::ChromeLayout, u32)>>,
    panel_rows: RefCell<Vec<PanelRow>>,
    panel: Cell<Panel>,
    panel_offset: Cell<usize>,
    settings_section: Cell<settings::SettingsSection>,
    bookmark_page: Cell<usize>,
    bookmark_entries: RefCell<Vec<(String, String)>>,
    full: Cell<bool>,
    saved: Cell<Option<Placement>>,
    next_id: Cell<usize>,
    address_dirty: Cell<bool>,
    setting_address: Cell<bool>,
    dpi: Cell<u32>,
    font: Cell<Handle>,
    heading_font: Cell<Handle>,
    settings_text_measures: RefCell<BTreeMap<usize, settings::TextMeasurement>>,
    icon_small: Cell<Handle>,
    icon_large: Cell<Handle>,
    hover: Cell<Handle>,
    status: RefCell<feedback::Status>,
    palette: Cell<ThemePalette>,
    bg: Cell<Handle>,
    button_bg: Cell<Handle>,
}
impl State {
    fn emit(&self, command: Command) {
        let mut queue = self.queue.borrow_mut();
        // Resize carries no historical dimensions; only adjacent resizes can
        // be merged. Never reorder a tab switch, close or other command.
        if matches!(command, Command::Resize) && matches!(queue.back(), Some(Command::Resize)) {
            return;
        }
        queue.push_back(command);
        drop(queue);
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
        layout::scale(self.dpi.get(), px)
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
            let palette = ThemePalette::default();
            let mut state = Box::new(State {
                hwnd: Cell::new(NULL),
                instance,
                queue,
                controls: RefCell::new(BTreeMap::new()),
                tabs: RefCell::new(Vec::new()),
                containers: RefCell::new(BTreeMap::new()),
                engine_children: RefCell::new(BTreeMap::new()),
                active: Cell::new(None),
                placements: RefCell::new(BTreeMap::new()),
                placement_epoch: Cell::new(0),
                painted_layout: Cell::new(None),
                panel_rows: RefCell::new(Vec::new()),
                panel: Cell::new(Panel::None),
                panel_offset: Cell::new(0),
                settings_section: Cell::new(settings::SettingsSection::default()),
                bookmark_page: Cell::new(0),
                bookmark_entries: RefCell::new(Vec::new()),
                full: Cell::new(false),
                saved: Cell::new(None),
                next_id: Cell::new(FIRST_DYNAMIC),
                address_dirty: Cell::new(false),
                setting_address: Cell::new(false),
                dpi: Cell::new(96),
                font: Cell::new(NULL),
                heading_font: Cell::new(NULL),
                settings_text_measures: RefCell::new(BTreeMap::new()),
                icon_small: Cell::new(NULL),
                icon_large: Cell::new(NULL),
                hover: Cell::new(NULL),
                status: RefCell::new(feedback::Status::default()),
                palette: Cell::new(palette),
                bg: Cell::new(CreateSolidBrush(palette.background().colorref())),
                button_bg: Cell::new(CreateSolidBrush(palette.control().colorref())),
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
            result.state.update_dpi(GetDpiForWindow(window));
            let mut monitor = MonitorInfo {
                size: mem::size_of::<MonitorInfo>() as u32,
                monitor: RECT::default(),
                work: RECT::default(),
                flags: 0,
            };
            // Make WM_NCCALCSIZE run before first show, even when centering
            // does not change size. Otherwise User32 may retain its standard
            // nonclient frame from CreateWindowEx on some Windows versions.
            let positioned = if GetMonitorInfoW(MonitorFromWindow(window, 2), &mut monitor) != 0 {
                let aw = monitor.work.right - monitor.work.left;
                let ah = monitor.work.bottom - monitor.work.top;
                let width = result
                    .state
                    .scale(1120)
                    .min((aw - result.state.scale(20)).max(1));
                let height = result
                    .state
                    .scale(760)
                    .min((ah - result.state.scale(20)).max(1));
                SetWindowPos(
                    window,
                    NULL,
                    monitor.work.left + (aw - width) / 2,
                    monitor.work.top + (ah - height) / 2,
                    width,
                    height,
                    SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            } else {
                SetWindowPos(
                    window,
                    NULL,
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE,
                )
            };
            if positioned == 0 {
                return Err(Error::from_thread());
            }
            result.state.init()?;
            let menu = GetSystemMenu(window, 0);
            if !menu.is_null() {
                InsertMenuW(
                    menu,
                    0xf060,
                    0,
                    GPU_MENU_COMMAND,
                    wide("Графика и видео…\tCtrl+Shift+G").as_ptr(),
                );
                InsertMenuW(
                    menu,
                    0xf060,
                    0,
                    SETTINGS_MENU_COMMAND,
                    wide("Настройки…\tCtrl+,").as_ptr(),
                );
                InsertMenuW(
                    menu,
                    0xf060,
                    0,
                    FULLSCREEN_MENU_COMMAND,
                    wide("Полноэкранный режим\tF11").as_ptr(),
                );
            }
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

    pub fn can_layout_surface(&self) -> bool {
        layout::surface_layout_allowed(
            unsafe { IsIconic(self.state.hwnd.get()) != 0 },
            self.state.geometry().viewport,
        )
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
                // Restore from maximized while the custom nonclient handler
                // still owns the frame; don't briefly resurrect the caption
                // by skipping it before the popup style is actually applied.
                ShowWindow(hwnd, SW_RESTORE);
                s.full.set(true);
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
                    SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE,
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
            for h in [self.state.icon_small.get(), self.state.icon_large.get()] {
                if !h.is_null() {
                    DestroyIcon(h);
                }
            }
            for h in [
                self.state.bg.get(),
                self.state.button_bg.get(),
                self.state.font.get(),
                self.state.heading_font.get(),
            ] {
                if !h.is_null() {
                    DeleteObject(h);
                }
            }
        }
    }
}
