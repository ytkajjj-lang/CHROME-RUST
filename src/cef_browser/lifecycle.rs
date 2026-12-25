//! Browser creation/close lifecycle and beforeunload callbacks on the UI thread.
use super::navigation::emit_popup;
use super::state::{
    BeforeUnloadPrompt, BrowserEvent, TabKey, remove_ui_state, send_event, ui_state,
};
use super::view::View;
use cef::*;
use windows::Win32::Foundation::HWND;

wrap_life_span_handler! {
    pub(super) struct TabLife { key: TabKey }
    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let key = self.key;
            let Some(browser) = browser else {
                if let Some(state) = remove_ui_state(key) {
                    state.send(BrowserEvent::CreateFailed { id: key.id, generation: key.generation, message: "CEF не вернул объект вкладки.".into() });
                }
                return;
            };
            let Some(state) = ui_state(key) else {
                if let Some(host) = browser.host() { host.close_browser(1); }
                return;
            };
            // OnAfterCreated guarantees a valid Browser; retain the
            // actual CEF id even if an unexpected null host is returned.
            let host = browser.host();
            let child = host.as_ref().map(|host| HWND(host.window_handle().0.cast())).unwrap_or_default();
            let browser_id = browser.identifier();
            *state.browser.borrow_mut() = Some(browser.clone());
            let view = View::from_created(state.browser.clone(), state.commit.clone(), state.homes.clone(), browser_id, state.container, child);
            let delivered = state.send(BrowserEvent::Created { id: key.id, generation: key.generation, view });
            if host.is_none() {
                state.send(BrowserEvent::ProcessFailed { id: key.id, generation: key.generation, message: "CEF не вернул окно вкладки.".into() });
                state.send(BrowserEvent::ReadyToClose { id: key.id, generation: key.generation, browser_id });
            } else if !delivered {
                // App shut down before creation; ensure browser exits via
                // the dedicated container even with no event recipient.
                if let Some(host) = host { host.close_browser(1); }
            }
        }
        fn do_close(&self, browser: Option<&mut Browser>) -> i32 {
            let key = self.key;
            let Some(browser) = browser else { return 1; };
            let event = BrowserEvent::ReadyToClose { id: key.id, generation: key.generation, browser_id: browser.identifier() };
            if !send_event(key,event) {
                // During teardown when the root no longer exists, destroy
                // only the tab container (not the root or another window).
                // All ordinary closes use the root event path below.
                if let Some(state) = ui_state(key) {
                    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(state.container) };
                }
            }
            // Default Alloy DoClose(false) sends WM_CLOSE to TOP-LEVEL
            // parent, potentially closing the entire browser. The root
            // instead tears down this tab's own child only after this event.
            1
        }
        fn on_before_close(&self, browser: Option<&mut Browser>) {
            let key = self.key;
            let Some(state) = remove_ui_state(key) else { return; };
            let browser_id = browser.as_ref().map(|b| b.identifier())
                .or_else(|| state.browser.borrow().as_ref().map(|b| b.identifier())).unwrap_or(-1);
            // A reset or close invalidates any queued beforeunload prompt.
            let dialog = state.pending_dialog.borrow_mut().take();
            if let Some(dialog) = dialog { dialog.cancel(); }
            // Release our actual CEF Browser ref before exiting callback.
            state.browser.borrow_mut().take();
            state.send(BrowserEvent::BeforeClose { id: key.id, generation: key.generation, browser_id });
        }
        fn on_before_popup(
            &self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            _popup_id: i32, target_url: Option<&CefString>, _target_frame_name: Option<&CefString>,
            target_disposition: WindowOpenDisposition, user_gesture: i32,
            _popup_features: Option<&PopupFeatures>, _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>, _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>, _no_javascript_access: Option<&mut i32>,
        ) -> i32 {
            emit_popup(self.key, target_url, user_gesture, target_disposition);
            // No unmanaged native popups or unrequested shell launches.
            1
        }
    }
}

wrap_jsdialog_handler! {
    pub(super) struct TabDialog { key: TabKey }
    impl JsdialogHandler {
        fn on_before_unload_dialog(&self, browser: Option<&mut Browser>, _message_text: Option<&CefString>, _is_reload: i32,
            callback: Option<&mut JsdialogCallback>) -> i32 {
            let (Some(browser), Some(callback), Some(state)) = (browser,callback,ui_state(self.key)) else { return 0; };
            let prompt = BeforeUnloadPrompt::new(callback.clone());
            let previous = state.pending_dialog.borrow_mut().replace(prompt.clone());
            if let Some(previous) = previous { previous.cancel(); }
            if state.send(BrowserEvent::BeforeUnload {
                id: self.key.id, generation: self.key.generation, browser_id: browser.identifier(),
                callback: prompt.clone(),
            }) {
                1
            } else {
                prompt.cancel();
                state.pending_dialog.borrow_mut().take();
                // No root UI: delegate to Chromium's default.
                0
            }
        }
        fn on_reset_dialog_state(&self, _browser: Option<&mut Browser>) {
            if let Some(state) = ui_state(self.key) {
                let pending = state.pending_dialog.borrow_mut().take();
                if let Some(prompt) = pending { prompt.cancel(); }
            }
        }
        fn on_dialog_closed(&self, _browser: Option<&mut Browser>) {
            if let Some(state) = ui_state(self.key) {
                let pending = state.pending_dialog.borrow_mut().take();
                if let Some(prompt) = pending { prompt.cancel(); }
            }
        }
    }
}
