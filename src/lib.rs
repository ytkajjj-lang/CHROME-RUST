// Only Win32 uses the ABI-repaired, generated i686 wrapper.
#[cfg(all(windows, target_arch = "x86"))]
extern crate cef_i686 as cef;

pub mod app_types;
pub mod blocker;
pub mod downloads;
pub mod lifecycle;
pub mod model;
pub mod navigation;
pub mod resource_policy;
pub mod update;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod cef_browser;
#[cfg(windows)]
pub mod window;

#[cfg(all(test, not(windows)))]
#[path = "cef_browser/commit.rs"]
mod cef_commit_tests;

// Exercise the exact compiled vector/style/history/branding logic on the
// portable test runner; Win32 drawing itself is verified with native CI.
#[cfg(all(test, not(windows)))]
#[path = "window/brand.rs"]
mod window_brand_tests;
#[cfg(all(test, not(windows)))]
#[path = "window/history.rs"]
mod window_history_tests;
#[cfg(all(test, not(windows)))]
#[allow(dead_code)]
#[path = "window/visual.rs"]
mod window_visual_tests;

#[cfg(all(test, not(windows)))]
#[allow(dead_code)]
#[path = "window/feedback.rs"]
mod window_feedback_tests;
#[cfg(all(test, not(windows)))]
#[allow(dead_code)]
#[path = "window/shortcuts.rs"]
mod window_shortcut_tests;
