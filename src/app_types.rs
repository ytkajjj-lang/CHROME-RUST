use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
    None,
    Downloads,
    Bookmarks,
    History,
    Settings,
}

#[derive(Clone, Debug)]
pub struct TabView {
    pub id: u64,
    pub title: String,
    pub audible: bool,
}

#[derive(Clone, Debug)]
pub struct DownloadView {
    pub id: u64,
    pub label: String,
    pub detail: String,
    pub path: String,
    pub active: bool,
    pub can_pause: bool,
    pub can_resume: bool,
    pub can_cancel: bool,
}

#[derive(Clone, Debug)]
pub enum Command {
    NewTab,
    CloseTab(u64),
    CloseActive,
    SelectTab(u64),
    NextTab,
    PreviousTab,
    ReopenTab,
    Navigate(String),
    FocusAddress,
    FocusContent,
    Back,
    Forward,
    Reload,
    ToggleDownloads,
    ToggleBookmarks,
    ToggleHistory,
    ToggleHistoryRecording,
    ClearHistory,
    OpenHistory(String),
    ToggleBookmark,
    OpenBookmarkUrl(String),
    ToggleAdBlock,
    ToggleSiteException,
    UnloadActive,
    ToggleFullscreen,
    ShowGpuStatus,
    ToggleSettings,
    CheckUpdates,
    ToggleAutoUpdateCheck,
    OpenUpdateRelease,
    ExitFullscreen,
    PauseDownload(u64),
    ResumeDownload(u64),
    CancelDownload(u64),
    OpenDownloadFolder(u64),
    Resize,
    Tick,
    CloseWindow,
}
pub type CommandQueue = Rc<RefCell<VecDeque<Command>>>;
#[cfg(windows)]
pub const WAKE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 7;
