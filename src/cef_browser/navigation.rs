//! Address and popup policy, display/load events, and IO-thread resource filtering.
//! IO handlers own only Arc/RwLock rule/origin data.
use super::state::{BrowserEvent, TabKey, send_event, ui_state};
use crate::blocker::Blocker;
use cef::*;
use std::sync::{Arc, RwLock};

pub(super) fn allowed_address(raw: &str) -> bool {
    !raw.chars().any(|c| c.is_control()) && crate::navigation::is_allowed_navigation_url(raw)
}
fn allowed_engine_navigation(raw: &str) -> bool {
    crate::navigation::is_allowed_engine_navigation_url(raw)
}
fn history_url(raw: &str) -> Option<String> {
    if !allowed_address(raw) {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| raw.to_owned())
}
fn popup_url(url: Option<&CefString>) -> Option<String> {
    let url = url?.to_string();
    if allowed_address(&url)
        && url::Url::parse(&url).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
    {
        Some(url)
    } else {
        None
    }
}
pub(super) fn emit_popup(
    key: TabKey,
    target: Option<&CefString>,
    gesture: i32,
    disposition: WindowOpenDisposition,
) {
    let background = match disposition {
        WindowOpenDisposition::NEW_BACKGROUND_TAB => true,
        WindowOpenDisposition::NEW_FOREGROUND_TAB
        | WindowOpenDisposition::NEW_WINDOW
        | WindowOpenDisposition::NEW_POPUP => false,
        _ => return,
    };
    if gesture != 0
        && let Some(url) = popup_url(target)
    {
        send_event(
            key,
            BrowserEvent::Popup {
                id: key.id,
                generation: key.generation,
                url,
                background,
            },
        );
    }
}

wrap_display_handler! {
    pub(super) struct TabDisplay { key: TabKey, page: Arc<RwLock<Option<String>>> }
    impl DisplayHandler {
        fn on_address_change(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, url: Option<&CefString>) {
            if !frame.is_some_and(|frame| frame.is_main() != 0) { return; }
            let Some(url) = url else { return; };
            let actual_url = url.to_string();
            let Some(state)=ui_state(self.key) else {return;};
            let url=state.homes.borrow().model_url(&actual_url).to_owned();
            state.commit.borrow_mut().address_changed(&url);
            if let Ok(mut page) = self.page.write() { *page = crate::navigation::host_of(&url); }
            send_event(self.key, BrowserEvent::Source { id: self.key.id, generation: self.key.generation, url });
        }
        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            let title = title.map(CefString::to_string).unwrap_or_default();
            send_event(self.key, BrowserEvent::Title { id: self.key.id, generation: self.key.generation, title });
        }
        fn on_fullscreen_mode_change(&self, _browser: Option<&mut Browser>, fullscreen: i32) {
            send_event(self.key, BrowserEvent::Fullscreen { id: self.key.id, generation: self.key.generation, full: fullscreen != 0 });
        }
    }
}
wrap_load_handler! {
    pub(super) struct TabLoad { key: TabKey }
    impl LoadHandler {
        fn on_loading_state_change(&self, browser: Option<&mut Browser>, is_loading: i32, back: i32, forward: i32) {
            send_event(self.key, BrowserEvent::NavState { id: self.key.id, generation: self.key.generation, back: back != 0, forward: forward != 0 });
            // CEF guarantees the final loading-state callback follows all
            // OnLoadError / OnLoadEnd calls, including errors after commit.
            if is_loading == 0
                && let Some(state) = ui_state(self.key) {
                    let result = state.load_outcome.borrow().clone().unwrap_or(Ok(()));
                    let (success, message) = match result {
                        Ok(()) => (true, String::new()),
                        Err(message) => (false, message),
                    };
                    state.send(BrowserEvent::NavigationCompleted { id: self.key.id, generation: self.key.generation, success, message });
                    let browser_id = browser.as_ref().map(|b| b.identifier());
                    let same_browser = browser_id.is_some() && state.browser.borrow().as_ref()
                        .is_some_and(|b| Some(b.identifier()) == browser_id);
                    let actual = browser.as_ref().filter(|_| same_browser)
                        .and_then(|b| b.main_frame())
                        .filter(|f| f.is_main() != 0 && f.is_valid() != 0)
                        .and_then(|f| history_url(&CefString::from(&f.url()).to_string()));
                    let committed = state.commit.borrow_mut().finish(actual.as_deref(), success);
                    if let (Some(browser_id), Some(url)) = (browser_id, committed) {
                        // CEF title notifications are not reliably tied to a
                        // particular main-frame document. Don't attach a previous
                        // page's title (or untrusted pending-page metadata).
                        state.send(BrowserEvent::Committed { id: self.key.id, generation: self.key.generation,
                            browser_id, url, title: String::new(), committed_at: std::time::Instant::now() });
                    }
                }
        }
        fn on_load_end(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, http_status_code: i32) {
            let Some(frame) = frame.filter(|frame| frame.is_main() != 0) else { return; };
            if let Some(state) = ui_state(self.key) {
                state.commit.borrow_mut().loaded(history_url(&CefString::from(&frame.url()).to_string()), http_status_code);
                let mut outcome = state.load_outcome.borrow_mut();
                if outcome.is_none() || outcome.as_ref().is_some_and(|result| result.as_ref().is_err_and(|e| e.is_empty())) { *outcome = Some(Ok(())); }
            }
        }
        fn on_load_error(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>,
            error_code: Errorcode, error_text: Option<&CefString>, _failed_url: Option<&CefString>) {
            if !frame.is_some_and(|frame| frame.is_main() != 0) { return; }
            // ERR_ABORTED also means a download / user navigated away. Do not
            // report a network error or replace a more precise blocked URL.
            if let Some(state) = ui_state(self.key) {
                state.commit.borrow_mut().fail();
                if sys::cef_errorcode_t::from(error_code) == sys::cef_errorcode_t::ERR_ABORTED {
                    let mut outcome = state.load_outcome.borrow_mut();
                    if outcome.is_none() { *outcome = Some(Err(String::new())); }
                } else {
                    let text = error_text.map(CefString::to_string).unwrap_or_default();
                    let message = format!("Ошибка загрузки CEF ({error_code:?}): {text}");
                    *state.load_outcome.borrow_mut() = Some(Err(message.clone()));
                    state.send(BrowserEvent::NavigationCompleted { id: self.key.id, generation: self.key.generation, success: false, message });
                }
            }
        }
    }
}

wrap_request_handler! {
    pub(super) struct TabRequest { key: TabKey, blocker: Blocker, page: Arc<RwLock<Option<String>>> }
    impl RequestHandler {
        fn on_before_browse(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>,
            request: Option<&mut Request>, _user_gesture: i32, _is_redirect: i32) -> i32 {
            let Some(request) = request else { return 1; };
            let uri = CefString::from(&request.url()).to_string();
            let allowed = allowed_engine_navigation(&uri);
            if frame.is_some_and(|frame| frame.is_main() != 0)
                && let Some(state) = ui_state(self.key) {
                    state.commit.borrow_mut().begin(allowed);
                    if allowed {
                        *state.load_outcome.borrow_mut() = None;
                    } else {
                        let message = "Переход по этой схеме заблокирован.".to_string();
                        *state.load_outcome.borrow_mut() = Some(Err(message.clone()));
                        state.send(BrowserEvent::NavigationCompleted { id: self.key.id, generation: self.key.generation,
                            success: false, message });
                    }
                }
            i32::from(!allowed)
        }
        fn on_open_urlfrom_tab(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            target_url: Option<&CefString>, disposition: WindowOpenDisposition, user_gesture: i32) -> i32 {
            if disposition == WindowOpenDisposition::CURRENT_TAB {
                return i32::from(!target_url.is_some_and(|url| allowed_engine_navigation(&url.to_string())));
            }
            if matches!(disposition, WindowOpenDisposition::NEW_FOREGROUND_TAB |
                WindowOpenDisposition::NEW_BACKGROUND_TAB | WindowOpenDisposition::NEW_WINDOW | WindowOpenDisposition::NEW_POPUP) {
                emit_popup(self.key, target_url, user_gesture, disposition);
                return 1;
            }
            // Default save-to-disk remains CEF download handler; unknown
            // dispositions (including OS launch) do not open new windows.
            i32::from(disposition != WindowOpenDisposition::SAVE_TO_DISK
                || !target_url.is_some_and(|url| crate::navigation::is_allowed_download_url(&url.to_string())))
        }
        fn on_render_process_terminated(&self, _browser: Option<&mut Browser>, status: TerminationStatus,
            error_code: i32, error_string: Option<&CefString>) {
            if let Some(state) = ui_state(self.key) { state.commit.borrow_mut().fail(); }
            let text = error_string.map(CefString::to_string).unwrap_or_default();
            send_event(self.key, BrowserEvent::ProcessFailed { id: self.key.id, generation: self.key.generation,
                message: format!("Процесс рендеринга CEF остановлен ({status:?}, {error_code}): {text}") });
        }
        fn resource_request_handler(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            request: Option<&mut Request>, is_navigation: i32, is_download: i32,
            _initiator: Option<&CefString>, disable_default_handling: Option<&mut i32>) -> Option<ResourceRequestHandler> {
            // IO thread. Never access UI state. Retain the handler for every
            // callback-observed request, even with adblock disabled, so a
            // redirected target is checked again. CEF 158 FollowRedirect calls
            // Restart specifically to re-enter the request interception path.
            if request.is_none() && let Some(disable) = disable_default_handling { *disable = 1; }
            let block_candidate = is_navigation == 0 && is_download == 0
                && request.is_some_and(|request| matches!(request.resource_type(),
                    ResourceType::IMAGE | ResourceType::SCRIPT | ResourceType::XHR | ResourceType::PING));
            Some(TabResource::new(self.blocker.clone(), self.page.clone(), block_candidate,
                is_navigation != 0, is_download != 0))
        }
    }
}

wrap_resource_request_handler! {
    struct TabResource { blocker: Blocker, page: Arc<RwLock<Option<String>>>, block_candidate: bool, is_navigation: bool, is_download: bool }
    impl ResourceRequestHandler {
        fn on_before_resource_load(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            request: Option<&mut Request>, _callback: Option<&mut Callback>) -> ReturnValue {
            let Some(request) = request else { return ReturnValue::CANCEL; };
            let request_url = CefString::from(&request.url()).to_string();
            let allowed = if self.is_download {
                crate::navigation::is_allowed_download_url(&request_url)
            } else if self.is_navigation {
                allowed_engine_navigation(&request_url)
            } else {
                crate::navigation::is_allowed_engine_resource_url(&request_url)
            };
            // Independent of the optional ad blocker. Never hand a file or
            // unknown/custom OS protocol to the default resource loader.
            if !allowed { return ReturnValue::CANCEL; }
            if self.block_candidate && self.blocker.is_enabled()
                && (request_url.starts_with("https://") || request_url.starts_with("http://"))
                && let Ok(page) = self.page.read() {
                    // User-configured third-party domain block only; never
                    // intercept documents, media, downloads or certificates.
                    if self.blocker.should_block_host(&request_url, page.as_deref()) {
                        return ReturnValue::CANCEL;
                    }
                }
            ReturnValue::CONTINUE
        }
        fn on_protocol_execution(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            _request: Option<&mut Request>, allow_os_execution: Option<&mut i32>) {
            if let Some(allow) = allow_os_execution { *allow = 0; }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn address_and_internal_schemes_are_distinct() {
        assert!(allowed_address("https://example.com/"));
        assert!(!allowed_address("blob:https://example.com/test"));
        assert!(allowed_engine_navigation("blob:https://example.com/test"));
        assert!(!allowed_engine_navigation("mailto:test@example.com"));
        assert!(!allowed_engine_navigation("ms-settings:display"));
    }
    #[test]
    fn history_uses_only_valid_credential_free_network_urls() {
        assert_eq!(
            history_url("https://example.com/one").as_deref(),
            Some("https://example.com/one")
        );
        for url in [
            "about:blank",
            "blob:https://example.com/test",
            "https://user:password@example.com/",
            "https://user@example.com/",
            "https://:password@example.com/",
            "https://example.com/\n",
            "chrome-error://chromewebdata/",
        ] {
            assert!(history_url(url).is_none(), "{url}");
        }
    }
}
