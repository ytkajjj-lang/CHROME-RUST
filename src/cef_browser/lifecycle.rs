//! Browser creation/close lifecycle and beforeunload callbacks on the UI thread.
use super::navigation::emit_popup;
use super::state::{
    BeforeUnloadPrompt, BrowserEvent, TabKey, remove_ui_state, send_event, ui_state,
};
use super::view::View;
use crate::lifecycle::OwnedInspectors;
use cef::*;
use std::cell::RefCell;
use windows::Win32::Foundation::HWND;

// Dedicated inspector lifecycle: Chrome-style DevTools must never inherit
// TabClient and mutate a renderer tab's BrowserSlot/container. CEF owns the
// actual inspector window; retain its Browser until its own final callback.
thread_local! {
    static INSPECTORS: RefCell<OwnedInspectors<Browser, TabKey>> = RefCell::new(OwnedInspectors::default());
}

/// Execute standard Chrome-style closes from the ordinary UI pump, never
/// re-entrantly during CEF OnAfterCreated or while a registry borrow is held.
pub(crate) fn pump_inspector_closes() {
    let candidates = INSPECTORS.with(|inspectors| inspectors.borrow().pending_closes());
    for (opener, id, browser) in candidates {
        // A popup can be reported before its native host finishes attaching.
        // Pinned CEF 8900448 ChromeBrowserDelegate::CreateDevToolsBrowser
        // requires a Chrome-style platform delegate and CreateBrowserHostForPopup
        // requires is_popup(), before delivering inspector client callbacks.
        // Validate the exact auxiliary Chrome browser and don't consume its
        // pending request if the host is not yet available. Another callback
        // may have closed this ID since the snapshot.
        if browser.is_valid() == 0 || browser.identifier() != id || browser.is_popup() == 0 {
            continue;
        }
        let Some(host) = browser.host() else {
            continue;
        };
        if host.runtime_style() != RuntimeStyle::CHROME
            || !host
                .browser()
                .is_some_and(|b| b.is_valid() != 0 && b.identifier() == id)
        {
            continue;
        }
        let dispatch =
            INSPECTORS.with(|inspectors| inspectors.borrow_mut().mark_close_requested(opener, id));
        if dispatch {
            // Owner DoClose was already accepted, the owner was destroyed,
            // or app shutdown was already accepted. The *auxiliary inspector*
            // must close, even if its own transient UI would cancel a normal
            // beforeunload. The inspected page's close consent is unchanged.
            // CEF performs its own orderly close and sends OnBeforeClose;
            // no OS process termination or early reference release.
            host.close_browser(1);
        }
    }
}
pub(crate) fn begin_inspector_shutdown() {
    INSPECTORS.with(|inspectors| inspectors.borrow_mut().begin_shutdown());
}
pub(crate) fn inspectors_drained() -> bool {
    INSPECTORS.with(|inspectors| inspectors.borrow().drained())
}
pub(super) fn inspector_associated(opener: i32) -> bool {
    INSPECTORS.with(|inspectors| inspectors.borrow().has_live_for(opener))
}
fn notify_tab_ready(key: TabKey, browser_id: i32) {
    if !send_event(
        key,
        BrowserEvent::ReadyToClose {
            id: key.id,
            generation: key.generation,
            browser_id,
        },
    ) && let Some(state) = ui_state(key)
    {
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(state.container) };
    }
}

wrap_client! {
    pub(super) struct InspectorClient { opener: i32 }
    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> { Some(InspectorLife::new(self.opener)) }
        fn permission_handler(&self) -> Option<PermissionHandler> { Some(crate::permissions::deny_prompts()) }
    }
}
wrap_life_span_handler! {
    struct InspectorLife { opener: i32 }
    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else { return; };
            let id = browser.identifier();
            INSPECTORS.with(|inspectors| { inspectors.borrow_mut().register(self.opener, id, browser.clone()); });
        }
        fn on_before_close(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else { return; };
            let deferred = INSPECTORS.with(|inspectors| inspectors.borrow_mut().before_close(self.opener, browser.identifier()));
            if let Some(key) = deferred { notify_tab_ready(key, self.opener); }
        }
        fn on_before_popup(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            _popup_id: i32, _target_url: Option<&CefString>, _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition, _user_gesture: i32,
            _popup_features: Option<&PopupFeatures>, _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>, _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>, _no_javascript_access: Option<&mut i32>,
        ) -> i32 { 1 } // No unmanaged auxiliary popups from the inspector.
    }
}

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
            let browser_id = browser.identifier();
            let deferred = INSPECTORS.with(|inspectors| inspectors.borrow_mut().defer_owner(browser_id, key));
            // Accepted tab close: temporarily retain this exact native
            // container. The UI pump closes inspectors, and their last
            // OnBeforeClose releases the deferred owner close.
            if !deferred { notify_tab_ready(key, browser_id); }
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
            // Fallback for an externally destroyed opener. An auxiliary
            // browser may still need CEF UI pumps after this tab is gone.
            INSPECTORS.with(|inspectors| inspectors.borrow_mut().owner_closed(browser_id));
            // A reset or close invalidates any queued beforeunload prompt.
            let dialog = state.pending_dialog.borrow_mut().take();
            if let Some(dialog) = dialog { dialog.cancel(); }
            // Release our actual CEF Browser ref before exiting callback.
            state.browser.borrow_mut().take();
            state.send(BrowserEvent::BeforeClose { id: key.id, generation: key.generation, browser_id });
        }
        fn on_before_dev_tools_popup(&self, browser: Option<&mut Browser>, _window_info: Option<&mut WindowInfo>,
            client: Option<&mut Option<Client>>, _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>, use_default_window: Option<&mut i32>) {
            // The upstream Chrome delegate may default to the source client
            // when DevTools is opened from its context menu. Never let a
            // Chrome-style inspector enter ordinary Alloy tab callbacks.
            if let (Some(browser), Some(client)) = (browser, client) {
                *client = Some(InspectorClient::new(browser.identifier()));
            }
            if let Some(default) = use_default_window { *default = 1; }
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
