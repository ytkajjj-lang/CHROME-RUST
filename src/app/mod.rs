//! Owns the native app, browser lifecycle, UI, and bounded event queues.
use crate::app_types::{Command, CommandQueue, Panel, TabView};
use crate::blocker::Blocker;
use crate::cef_browser::{BrowserEvent, EventQueue, View, create_view};
use crate::downloads::DownloadManager;
use crate::lifecycle::{CloseAction, Created, Key, Reason, State, Tracker};
use crate::model::Model;
use crate::navigation::{
    BLANK_URL, InputAction, display_url, host_of, is_allowed_navigation_url,
    parse_input_with_provider,
};
use crate::window::Window;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, IDYES, MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_YESNO, MSG,
    MWMO_INPUTAVAILABLE, MessageBoxW, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW,
    QS_ALLINPUT, TranslateMessage, WM_QUIT,
};
use windows::core::PCWSTR;

mod browser;
mod chrome;
mod external;
mod preferences;
mod profile;
mod runtime;

use crate::profile_writer::{Change, Writer};
use preferences::{UpdateController, ask, show_error};
use profile::{Config, lock_profile};
pub use runtime::RunWinMain;

type AppResult<T> = Result<T, Box<dyn Error>>;

struct App {
    window: Window,
    commands: CommandQueue,
    events: EventQueue,
    model: Model,
    writer: Writer,
    dirty: bool,
    last_save: Instant,
    history_since: Instant,
    life: Tracker,
    views: HashMap<i32, View>,
    // URL supplied with the asynchronous CreateBrowser call. If the user
    // navigates while creation is pending, only issue a second navigation when changed.
    creating_urls: HashMap<Key, String>,
    focus_pending: Option<u64>,
    downloads: DownloadManager,
    blocker: Blocker,
    panel: Panel,
    fullscreen: bool,
    updates: UpdateController,
    media_probe: Option<(Key, crate::cef_browser::MediaProbe)>,
    privacy: Option<(
        Receiver<crate::cef_browser::PrivacyCompletion>,
        Instant,
        bool,
    )>,
}

impl App {
    fn new(config: Config) -> AppResult<Self> {
        let commands = Rc::new(RefCell::new(VecDeque::new()));
        let window = Window::new(commands.clone())?;
        let mut model = Model::load(&config.profile);
        if let Some(url) = config.start_url {
            model.active_mut().url = url;
            model.active_mut().title.clear();
        }
        let blocker = Blocker::load(&config.profile);
        blocker.configure(
            model.prefs.ad_block_enabled,
            &model.prefs.ad_block_exceptions,
        );
        let downloads = DownloadManager::new(config.download_dir);
        let writer = Writer::new(config.profile.clone())?;
        let mut app = Self {
            window,
            commands,
            events: Rc::new(RefCell::new(VecDeque::new())),
            model,
            writer,
            dirty: true,
            last_save: Instant::now(),
            history_since: Instant::now(),
            life: Tracker::default(),
            views: HashMap::new(),
            creating_urls: HashMap::new(),
            focus_pending: None,
            downloads,
            blocker,
            panel: Panel::None,
            fullscreen: false,
            updates: UpdateController::default(),
            media_probe: None,
            privacy: None,
        };
        app.window.set_theme(app.model.prefs.theme)?;
        app.refresh_tabs();
        app.refresh_bookmarks();
        app.update_active_chrome(true);
        app.window.show();
        let local_home = app.model.active().url == BLANK_URL;
        app.focus_pending = (!local_home).then(|| app.current_id());
        app.ensure_active();
        if local_home {
            app.window.focus_address();
        }
        if app.model.prefs.check_updates_on_start {
            app.start_update_check(false);
        }
        Ok(app)
    }
}
