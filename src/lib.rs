// Only Win32 uses the ABI-repaired, generated i686 wrapper.
#[cfg(all(windows, target_arch = "x86"))]
extern crate cef_i686 as cef;

pub mod app_types;
pub mod blocker;
mod diagnostics;
pub mod downloads;
pub mod lifecycle;
pub mod model;
pub mod navigation;
pub mod presentation;
#[cfg(any(windows, test))]
mod profile_writer;
pub mod resource_policy;
pub mod update;

#[cfg(any(windows, all(target_os = "linux", feature = "linux-desktop")))]
pub mod permissions;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod cef_browser;
#[cfg(windows)]
pub mod window;

// Pure host shortcut policy is compiled alongside app commands on every target.
