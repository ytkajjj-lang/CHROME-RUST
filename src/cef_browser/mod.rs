//! Native windowed CEF adapter. All browser objects and UI state stay on
//! the browser process UI thread; IO callbacks own thread-safe rule data.
mod client;
mod input;
mod lifecycle;
mod navigation;
mod state;
mod view;

pub use state::{BeforeUnloadPrompt, BrowserEvent, EventQueue};
pub use view::{View, create_view};
