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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadView {
    pub id: u64,
    pub caption: String,
    // Merely a UI affordance, not permission to open a path. Explicit folder
    // clicks still run the native owned-download boundary validation.
    pub folder_available: bool,
    pub active: bool,
    pub can_pause: bool,
    pub can_resume: bool,
    pub can_cancel: bool,
}
impl DownloadView {
    pub fn control_key(&self) -> (u64, u8) {
        let mask = u8::from(self.can_pause)
            | u8::from(self.can_resume) << 1
            | u8::from(self.can_cancel) << 2
            | u8::from(!self.active && self.folder_available) << 3;
        (self.id, mask)
    }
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
    SelectSearch(crate::navigation::SearchProvider),
    ApplyCustomSearch,
    ThemePreset(bool),
    PreviewTheme,
    ApplyTheme,
    CancelTheme,
    ImportTheme,
    ExportTheme,
    ShowPageSecurity,
    ClearCookies,
    ClearHttpCache,
    OpenDevTools,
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

#[cfg(any(windows, test))]
pub(crate) mod keymap {
    //! Native chrome shortcut policy: exact modifiers and no repeated commands.
    use super::Command;

    pub(crate) fn command(
        key: usize,
        ctrl: bool,
        shift: bool,
        alt: bool,
        fullscreen: bool,
        from_content: bool,
    ) -> Option<Command> {
        match (key, ctrl, shift, alt) {
            (0x54, true, false, false) => Some(Command::NewTab),
            (0x54, true, true, false) => Some(Command::ReopenTab),
            (0x57, true, false, false) => Some(Command::CloseActive),
            (0x4c, true, false, false) => Some(Command::FocusAddress),
            (0x75, false, false, false) => Some(if from_content {
                Command::FocusAddress
            } else {
                Command::FocusContent
            }),
            (0x09, true, false, false) => Some(Command::NextTab),
            (0x09, true, true, false) => Some(Command::PreviousTab),
            (0x52, true, false, false) | (0x74, false, false, false) => Some(Command::Reload),
            (0x25, false, false, true) => Some(Command::Back),
            (0x27, false, false, true) => Some(Command::Forward),
            (0x4a, true, false, false) => Some(Command::ToggleDownloads),
            (0x48, true, false, false) => Some(Command::ToggleHistory),
            (0x47, true, true, false) => Some(Command::ShowGpuStatus),
            (0xbc, true, false, false) => Some(Command::ToggleSettings),
            (0x44, true, false, false) => Some(Command::ToggleBookmark),
            (0x42, true, false, false) => Some(Command::ToggleBookmarks),
            (0x7a, false, false, false) => Some(Command::ToggleFullscreen),
            (0x7b, false, false, false) => Some(Command::OpenDevTools),
            (0x1b, false, false, false) if fullscreen && !from_content => {
                Some(Command::ExitFullscreen)
            }
            _ => None,
        }
    }
    /// A recognized autorepeat is consumed exactly like the first keydown but must
    /// not enqueue another action (particularly close-tab or a consent prompt).
    pub(crate) fn dispatch(
        key: usize,
        ctrl: bool,
        shift: bool,
        alt: bool,
        fullscreen: bool,
        lparam: isize,
    ) -> Option<Option<Command>> {
        let cmd = command(key, ctrl, shift, alt, fullscreen, false)?;
        Some(if lparam & (1 << 30) == 0 {
            Some(cmd)
        } else {
            None
        })
    }
    /// Native Tab traversal leaves chrome for content at either end.
    pub(crate) fn focus_step(len: usize, current: Option<usize>, reverse: bool) -> Option<usize> {
        match (current, reverse) {
            (Some(0), true) => None,
            (Some(i), true) => Some(i - 1),
            (Some(i), false) if i + 1 < len => Some(i + 1),
            (Some(_), false) => None,
            (None, true) => len.checked_sub(1),
            (None, false) if len > 0 => Some(0),
            _ => None,
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn exact_modifiers_and_f6() {
            for key in [0x57, 0x4c, 0x52, 0x4a, 0x48, 0x44, 0x42, 0xbc] {
                assert!(command(key, true, false, false, false, false).is_some());
                assert!(command(key, true, true, false, false, false).is_none());
                assert!(command(key, true, false, true, false, false).is_none());
            }
            assert!(matches!(
                command(0x75, false, false, false, false, false),
                Some(Command::FocusContent)
            ));
            assert!(command(0x75, false, true, false, false, false).is_none());
            assert!(matches!(
                command(0x47, true, true, false, false, false),
                Some(Command::ShowGpuStatus)
            ));
            assert!(command(0x47, true, false, false, false, false).is_none());
            assert!(command(0x1b, false, false, false, false, false).is_none());
            assert!(matches!(
                command(0x1b, false, false, false, true, false),
                Some(Command::ExitFullscreen)
            ));
            assert!(command(0x25, false, true, true, false, false).is_none());
        }
        #[test]
        fn content_and_native_shortcuts_share_exact_commands() {
            assert!(matches!(
                command(0x75, false, false, false, false, true),
                Some(Command::FocusAddress)
            ));
            assert!(matches!(
                command(0x75, false, false, false, false, false),
                Some(Command::FocusContent)
            ));
            assert!(matches!(
                command(0x7b, false, false, false, false, true),
                Some(Command::OpenDevTools)
            ));
            assert!(command(0x7b, true, false, false, false, false).is_none());
            assert!(command(0x1b, false, false, false, true, true).is_none());
        }
        #[test]
        fn repeated_close_and_toggle_are_consumed_not_enqueued() {
            for key in [0x57, 0x54, 0x48, 0xbc, 0x09] {
                assert!(matches!(
                    dispatch(key, true, false, false, false, 1),
                    Some(Some(_))
                ));
                assert!(matches!(
                    dispatch(key, true, false, false, false, 1 << 30),
                    Some(None)
                ));
            }
            assert!(dispatch(0x57, true, true, false, false, 1 << 30).is_none());
        }
        #[test]
        fn native_tab_keeps_order_and_returns_content_at_boundaries() {
            assert_eq!(focus_step(3, None, false), Some(0));
            assert_eq!(focus_step(3, None, true), Some(2));
            assert_eq!(focus_step(3, Some(0), false), Some(1));
            assert_eq!(focus_step(3, Some(2), true), Some(1));
            assert_eq!(focus_step(3, Some(2), false), None);
            assert_eq!(focus_step(3, Some(0), true), None);
            assert_eq!(focus_step(0, None, false), None);
        }
    }
}
