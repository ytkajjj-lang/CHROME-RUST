//! Explicit user-invoked, read-only GPU preference diagnostic. The preference
//! permits hardware acceleration after startup; it does not report the active
//! GPU, compositing backend or decoder of any video.
use cef::*;

const HARDWARE_ACCELERATION: &str = "hardware_acceleration_mode.enabled";

/// Read only the single Chromium-wide hardware acceleration preference.
/// Use on the initialized browser UI thread. Absent, invalid or unexpected
/// values are unknown, not "disabled". No profile files, page contents,
/// media URLs, DevTools endpoints or other preferences are accessed.
pub fn hardware_acceleration_pref() -> Option<bool> {
    if currently_on(ThreadId::UI) == 0 {
        return None;
    }
    let manager = preference_manager_get_global()?;
    let name = CefString::from(HARDWARE_ACCELERATION);
    let value = manager.preference(Some(&name))?;
    if value.is_valid() == 0 || value.get_type() != ValueType::BOOL {
        return None;
    }
    Some(value.bool() != 0)
}
