//! Native CEF keyboard events → queued browser chrome commands.
use super::state::{TabKey, ui_state};
use crate::app_types::Command;
use cef::*;

wrap_input_handler! {
    pub(super) struct TabInput { key: TabKey }
    impl InputHandler {
        fn on_pre_keyboard_event(&self, _browser: Option<&mut Browser>, event: Option<&KeyboardInputEvent>,
            _context: Option<&InputEventContext>, _is_keyboard_shortcut: Option<&mut i32>) -> i32 {
            let Some(event) = event else { return 0; };
            if event.type_ != KeyEventType::RAWKEYDOWN && event.type_ != KeyEventType::KEYDOWN { return 0; }
            let flags = event.modifiers;
            let ctrl = flags & (sys::cef_event_flags_t::CEF_EVENTFLAG_CONTROL_DOWN.0 as u32) != 0;
            let shift = flags & (sys::cef_event_flags_t::CEF_EVENTFLAG_SHIFT_DOWN.0 as u32) != 0;
            let alt = flags & (sys::cef_event_flags_t::CEF_EVENTFLAG_ALT_DOWN.0 as u32) != 0;
            let repeat = flags & (sys::cef_event_flags_t::CEF_EVENTFLAG_IS_REPEAT.0 as u32) != 0;
            // Escape exits our shell fullscreen from CEF focus, but is not
            // consumed on normal pages (their own Escape behavior still works).
            if event.windows_key_code == 0x1b && !ctrl && !shift && !alt && !repeat
                && let Some(state) = ui_state(self.key) { state.command(Command::ExitFullscreen); }
            let Some(command) = shortcut(event.windows_key_code, ctrl, shift, alt) else { return 0; };
            if !repeat
                && let Some(state) = ui_state(self.key) { state.command(command); }
            1
        }
    }
}

fn shortcut(key: i32, ctrl: bool, shift: bool, alt: bool) -> Option<Command> {
    match (key, ctrl, shift, alt) {
        (0x54, true, false, false) => Some(Command::NewTab),
        (0x54, true, true, false) => Some(Command::ReopenTab),
        (0x57, true, false, false) => Some(Command::CloseActive),
        (0x4c, true, false, false) | (0x75, false, false, false) => Some(Command::FocusAddress),
        (0x09, true, false, false) => Some(Command::NextTab),
        (0x09, true, true, false) => Some(Command::PreviousTab),
        (0x52, true, false, false) | (0x74, false, false, false) => Some(Command::Reload),
        (0x25, false, false, true) => Some(Command::Back),
        (0x27, false, false, true) => Some(Command::Forward),
        (0x4a, true, false, false) => Some(Command::ToggleDownloads),
        (0xbc, true, false, false) => Some(Command::ToggleSettings),
        (0x48, true, false, false) => Some(Command::ToggleHistory),
        (0x47, true, true, false) => Some(Command::ShowGpuStatus),
        (0x44, true, false, false) => Some(Command::ToggleBookmark),
        (0x42, true, false, false) => Some(Command::ToggleBookmarks),
        (0x7a, false, false, false) => Some(Command::ToggleFullscreen),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_modifiers_are_exact() {
        assert!(matches!(
            shortcut(0x54, true, false, false),
            Some(Command::NewTab)
        ));
        assert!(matches!(
            shortcut(0x54, true, true, false),
            Some(Command::ReopenTab)
        ));
        assert!(matches!(
            shortcut(0x48, true, false, false),
            Some(Command::ToggleHistory)
        ));
        assert!(shortcut(0x48, true, true, false).is_none());
        assert!(matches!(
            shortcut(0x47, true, true, false),
            Some(Command::ShowGpuStatus)
        ));
        // Only Ctrl+Shift+G, never a normal page input or Alt combination.
        for ctrl in [false, true] {
            for shift in [false, true] {
                for alt in [false, true] {
                    assert_eq!(
                        matches!(
                            shortcut(0x47, ctrl, shift, alt),
                            Some(Command::ShowGpuStatus)
                        ),
                        ctrl && shift && !alt
                    );
                }
            }
        }
        // In CEF content, Ctrl+L and F6 transfer focus to the host address
        // editor. The native chrome handles F6 back to content separately.
        assert!(matches!(
            shortcut(0x4c, true, false, false),
            Some(Command::FocusAddress)
        ));
        assert!(matches!(
            shortcut(0x75, false, false, false),
            Some(Command::FocusAddress)
        ));
        assert!(shortcut(0x75, true, false, false).is_none());
        assert!(shortcut(0x54, true, false, true).is_none());
        assert!(shortcut(0x54, false, false, false).is_none());
    }
}
