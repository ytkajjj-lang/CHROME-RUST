//! Explicit deny-by-default for website permission requests in both CEF hosts.
//! No device capture, site notification grant, request telemetry, or external UI.
use cef::*;

wrap_permission_handler! {
    struct DeniedPrompts;
    impl PermissionHandler {
        fn on_request_media_access_permission(&self, _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>, _requesting_origin: Option<&CefString>,
            _requested_permissions: u32, callback: Option<&mut MediaAccessCallback>) -> i32 {
            // Cancel rather than granting an empty/partial bitmask; getUserMedia
            // requires the full requested device combination when granted.
            if let Some(callback) = callback {
                callback.cancel();
                1
            } else {
                0 // Alloy's default is also deny; no callback to acknowledge.
            }
        }
        fn on_show_permission_prompt(&self, _browser: Option<&mut Browser>,
            _prompt_id: u64, _requesting_origin: Option<&CefString>,
            _requested_permissions: u32, callback: Option<&mut PermissionPromptCallback>) -> i32 {
            if let Some(callback) = callback {
                callback.cont(PermissionRequestResult::DENY);
                1
            } else {
                0 // Alloy has no automatic grant on an absent callback.
            }
        }
    }
}

/// Shared CEF handler for web content, not a way to grant or bypass permissions.
pub fn deny_prompts() -> PermissionHandler {
    DeniedPrompts::new()
}
