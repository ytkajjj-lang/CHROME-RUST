//! Native windowed CEF adapter. All browser objects and UI state stay on
//! the browser process UI thread; IO callbacks own thread-safe rule data.
mod client;
mod commit;
mod diagnostics;
mod input;
mod lifecycle;
mod navigation;
mod state;
mod view;

pub use diagnostics::hardware_acceleration_pref;
pub use state::{BeforeUnloadPrompt, BrowserEvent, EventQueue};
pub use view::{View, create_view};
