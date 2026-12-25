// Only Win32 uses the ABI-repaired, generated i686 wrapper.
#[cfg(all(windows, target_arch = "x86"))]
extern crate cef_i686 as cef;

pub mod app_types;
pub mod blocker;
pub mod downloads;
pub mod lifecycle;
pub mod model;
pub mod navigation;
pub mod presentation;
pub mod resource_policy;
pub mod update;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod cef_browser;
#[cfg(windows)]
pub mod window;

// Pure host shortcut policy is compiled alongside app commands on every target.
