//! Native prompts only for explicit confirmations and visible errors.
use super::*;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
pub(super) fn ask(hwnd: HWND, text: &str) -> bool {
    let text = wide(text);
    let title = wide("Chrome-Rust");
    // SAFETY: hwnd belongs to this UI thread; both UTF-16 buffers are terminated and live for the call.
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONWARNING,
        ) == IDYES
    }
}
pub(super) fn show_error(hwnd: Option<HWND>, text: &str) {
    let text = wide(text);
    let title = wide("Chrome-Rust");
    // SAFETY: the strings remain live during this synchronous call.
    unsafe {
        MessageBoxW(
            hwnd,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}
