//! Native windowed CEF adapter. All browser objects and UI state stay on
//! the browser process UI thread; IO callbacks own thread-safe rule data.
mod diagnostics;
mod input;
mod lifecycle;
mod media_diagnostics;
mod navigation;
mod state;
mod view;

pub use diagnostics::{
    PrivacyCompletion, clear_profile_cookies, clear_profile_http_cache, hardware_acceleration_pref,
};
pub(crate) use lifecycle::{begin_inspector_shutdown, inspectors_drained, pump_inspector_closes};
pub(crate) use media_diagnostics::MediaProbe;
pub use state::{BeforeUnloadPrompt, BrowserEvent, EventQueue};
pub use view::{View, create_view};

use self::input::{TabFocus, TabInput};
use self::lifecycle::{TabDialog, TabLife};
use self::navigation::{TabDisplay, TabLoad, TabRequest};
use self::state::{TabKey, ui_state};
use crate::blocker::Blocker;
use cef::*;
use std::sync::{Arc, RwLock};

wrap_client! {
    pub(super) struct TabClient {
        key: TabKey,
        blocker: Blocker,
        page: Arc<RwLock<Option<String>>>,
    }
    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> { Some(TabLife::new(self.key)) }
        fn display_handler(&self) -> Option<DisplayHandler> { Some(TabDisplay::new(self.key, self.page.clone())) }
        fn load_handler(&self) -> Option<LoadHandler> { Some(TabLoad::new(self.key)) }
        fn input_handler(&self) -> Option<InputHandler> { Some(TabInput::new(self.key)) }
        fn focus_handler(&self) -> Option<FocusHandler> { Some(TabFocus::new(self.key)) }
        fn permission_handler(&self) -> Option<PermissionHandler> { Some(crate::permissions::deny_prompts()) }
        fn jsdialog_handler(&self) -> Option<JsdialogHandler> { Some(TabDialog::new(self.key)) }
        fn request_handler(&self) -> Option<RequestHandler> {
            Some(TabRequest::new(self.key, self.blocker.clone(), self.page.clone()))
        }
        fn download_handler(&self) -> Option<DownloadHandler> {
            ui_state(self.key).map(|state| state.downloads.handler(self.key.id))
        }
    }
}
