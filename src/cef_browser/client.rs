//! CEF client composition; handlers hold IDs or thread-safe rule data, not UI Rc state.
use super::input::TabInput;
use super::lifecycle::{TabDialog, TabLife};
use super::navigation::{TabDisplay, TabLoad, TabRequest};
use super::state::{TabKey, ui_state};
use crate::blocker::Blocker;
use cef::*;
use std::sync::{Arc, RwLock};

wrap_client! {
    pub(super) struct TabClient {
        key: TabKey,
        blocker: Blocker,
        page: Arc<RwLock<String>>,
    }
    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> { Some(TabLife::new(self.key)) }
        fn display_handler(&self) -> Option<DisplayHandler> { Some(TabDisplay::new(self.key, self.page.clone())) }
        fn load_handler(&self) -> Option<LoadHandler> { Some(TabLoad::new(self.key)) }
        fn input_handler(&self) -> Option<InputHandler> { Some(TabInput::new(self.key)) }
        fn jsdialog_handler(&self) -> Option<JsdialogHandler> { Some(TabDialog::new(self.key)) }
        fn request_handler(&self) -> Option<RequestHandler> {
            Some(TabRequest::new(self.key, self.blocker.clone(), self.page.clone()))
        }
        fn download_handler(&self) -> Option<DownloadHandler> {
            ui_state(self.key).map(|state| state.downloads.handler(self.key.id))
        }
    }
}
