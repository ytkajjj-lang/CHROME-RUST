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
            let Some(command) = crate::app_types::keymap::command(event.windows_key_code as usize,ctrl,shift,alt,false,true) else { return 0; };
            if !repeat
                && let Some(state) = ui_state(self.key) { state.command(command); }
            1
        }
    }
}

wrap_focus_handler! {
    pub(super) struct TabFocus { key: TabKey }
    impl FocusHandler {
        fn on_take_focus(&self, _browser: Option<&mut Browser>, next: i32) {
            if let Some(state)=ui_state(self.key) { state.send(super::state::BrowserEvent::FocusBoundary {id:self.key.id,generation:self.key.generation,reverse:next==0}); }
        }
    }
}
