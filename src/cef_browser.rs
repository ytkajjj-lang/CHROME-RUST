//! Native windowed CEF adapter. All browser objects and UI state stay on the
//! browser process UI thread. IO callbacks own only thread-safe rule data.
use crate::app_types::{Command, CommandQueue, WAKE};
use crate::blocker::Blocker;
use crate::downloads::DownloadManager;
use cef::*;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::{Arc, RwLock};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, IsWindow, PostMessageW, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOZORDER,
    SetWindowPos, ShowWindow,
};

pub enum BrowserEvent {
    Created {
        id: u64,
        generation: u64,
        view: View,
    },
    CreateFailed {
        id: u64,
        generation: u64,
        message: String,
    },
    ReadyToClose {
        id: u64,
        generation: u64,
        browser_id: i32,
    },
    BeforeClose {
        id: u64,
        generation: u64,
        browser_id: i32,
    },
    BeforeUnload {
        id: u64,
        generation: u64,
        browser_id: i32,
        callback: BeforeUnloadPrompt,
    },
    Source {
        id: u64,
        generation: u64,
        url: String,
    },
    Title {
        id: u64,
        generation: u64,
        title: String,
    },
    NavState {
        id: u64,
        generation: u64,
        back: bool,
        forward: bool,
    },
    NavigationCompleted {
        id: u64,
        generation: u64,
        success: bool,
        message: String,
    },
    Audio {
        id: u64,
        generation: u64,
        audible: bool,
    },
    Fullscreen {
        id: u64,
        generation: u64,
        full: bool,
    },
    Popup {
        id: u64,
        generation: u64,
        url: String,
    },
    ProcessFailed {
        id: u64,
        generation: u64,
        message: String,
    },
}
pub type EventQueue = Rc<RefCell<VecDeque<BrowserEvent>>>;

/// At most one deferred beforeunload callback. CEF may invalidate a pending
/// dialog before the queued native UI prompt is processed.
#[derive(Clone)]
pub struct BeforeUnloadPrompt(Rc<RefCell<Option<JsdialogCallback>>>);
impl BeforeUnloadPrompt {
    pub fn is_pending(&self) -> bool {
        self.0.borrow().is_some()
    }
    pub fn cont(&self, success: i32, user_input: Option<&CefString>) {
        let callback = self.0.borrow_mut().take();
        if let Some(callback) = callback {
            callback.cont(success, user_input);
        }
    }
    fn cancel(&self) {
        self.0.borrow_mut().take();
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
struct TabKey {
    id: u64,
    generation: u64,
    container: usize,
}

type BrowserSlot = Rc<RefCell<Option<Browser>>>;
type LoadOutcome = Rc<RefCell<Option<Result<(), String>>>>;

#[derive(Clone)]
struct UiState {
    root: HWND,
    container: HWND,
    events: Weak<RefCell<VecDeque<BrowserEvent>>>,
    commands: Weak<RefCell<VecDeque<Command>>>,
    browser: BrowserSlot,
    load_outcome: LoadOutcome,
    pending_dialog: Rc<RefCell<Option<BeforeUnloadPrompt>>>,
    downloads: DownloadManager,
}

// CEF may AddRef/Release handler objects on arbitrary threads. No handler
// contains a Rust Rc/RefCell or a pointer to UI state; it owns only TabKey
// and optionally thread-safe rule state. The browser-thread callbacks
// retrieve a cloned UI state from TLS and drop the TLS borrow before using it.
thread_local! {
    static TABS: RefCell<HashMap<TabKey, UiState>> = RefCell::new(HashMap::new());
}

fn ui_state(key: TabKey) -> Option<UiState> {
    if currently_on(ThreadId::UI) == 0 {
        return None;
    }
    TABS.with(|tabs| tabs.borrow().get(&key).cloned())
}
fn send_event(key: TabKey, event: BrowserEvent) -> bool {
    ui_state(key).is_some_and(|state| state.send(event))
}
impl UiState {
    fn send(&self, event: BrowserEvent) -> bool {
        if let Some(queue) = self.events.upgrade() {
            queue.borrow_mut().push_back(event);
            let _ = unsafe { PostMessageW(Some(self.root), WAKE, WPARAM(0), LPARAM(0)) };
            true
        } else {
            false
        }
    }
    fn command(&self, command: Command) {
        if let Some(queue) = self.commands.upgrade() {
            queue.borrow_mut().push_back(command);
            let _ = unsafe { PostMessageW(Some(self.root), WAKE, WPARAM(0), LPARAM(0)) };
        }
    }
}

pub struct View {
    browser: BrowserSlot,
    browser_id: i32,
    container: HWND,
    child: HWND,
}
impl View {
    fn live(&self) -> Result<Browser, String> {
        let browser = self.browser.borrow().as_ref().cloned();
        browser
            .filter(|b| b.is_valid() != 0)
            .ok_or_else(|| "Вкладка уже закрыта.".to_string())
    }
    pub fn browser_id(&self) -> i32 {
        self.browser_id
    }
    pub fn current_url(&self) -> Option<String> {
        let frame = self.live().ok()?.main_frame()?;
        let url = CefString::from(&frame.url()).to_string();
        (!url.is_empty()).then_some(url)
    }
    pub fn navigate(&self, url: &str) -> Result<(), String> {
        if !allowed_address(url) {
            return Err("Схема адреса не разрешена.".to_string());
        }
        let browser = self.live()?;
        let frame = browser
            .main_frame()
            .ok_or_else(|| "Страница ещё не готова.".to_string())?;
        frame.load_url(Some(&CefString::from(url)));
        Ok(())
    }
    pub fn go_back(&self) -> Result<(), String> {
        let browser = self.live()?;
        if browser.can_go_back() != 0 {
            browser.go_back();
        }
        Ok(())
    }
    pub fn go_forward(&self) -> Result<(), String> {
        let browser = self.live()?;
        if browser.can_go_forward() != 0 {
            browser.go_forward();
        }
        Ok(())
    }
    pub fn reload(&self) -> Result<(), String> {
        self.live()?.reload();
        Ok(())
    }
    pub fn focus(&self) -> Result<(), String> {
        let host = self
            .live()?
            .host()
            .ok_or_else(|| "Окно вкладки закрыто.".to_string())?;
        host.set_focus(1);
        Ok(())
    }
    pub fn set_visible(&self, visible: bool) -> Result<(), String> {
        self.live()?;
        // CEF WasHidden is OSR-only; native child visibility is managed by
        // Win32. Never mute, suspend or unload a hidden tab automatically.
        unsafe {
            let _ = ShowWindow(self.container, if visible { SW_SHOWNA } else { SW_HIDE });
        }
        Ok(())
    }
    pub fn resize(&self, rect: RECT) -> Result<(), String> {
        self.live()?;
        let width = (rect.right - rect.left).max(0);
        let height = (rect.bottom - rect.top).max(0);
        unsafe {
            SetWindowPos(
                self.child,
                None,
                rect.left,
                rect.top,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        }
        .map_err(|e| e.to_string())
    }
    pub fn notify_parent_position_changed(&self) -> Result<(), String> {
        let host = self
            .live()?
            .host()
            .ok_or_else(|| "Окно вкладки закрыто.".to_string())?;
        host.notify_move_or_resize_started();
        Ok(())
    }
    pub fn exit_fullscreen(&self) -> Result<(), String> {
        let host = self
            .live()?
            .host()
            .ok_or_else(|| "Окно вкладки закрыто.".to_string())?;
        if host.is_fullscreen() != 0 {
            host.exit_fullscreen(1);
        }
        Ok(())
    }
    pub fn close(&self, force: bool) {
        if let Ok(browser) = self.live()
            && let Some(host) = browser.host()
        {
            host.close_browser(i32::from(force));
        }
        // ReadyToClose -> root destroys dedicated tab container ->
        // OnBeforeClose empties BrowserSlot. Do not destroy window here.
    }
    /// Finish an orphan's DoClose only on the exact native container owned
    /// by this CEF browser. The ordinary/current tab path uses Window's
    /// container registry instead. Do not call before ReadyToClose.
    pub fn finish_close(&self) -> Result<(), String> {
        {
            let browser = self.live()?;
            let host = browser
                .host()
                .ok_or_else(|| "Окно вкладки закрыто.".to_string())?;
            if host.is_ready_to_be_closed() == 0 {
                return Err("CEF ещё не завершил запрос закрытия.".to_string());
            }
        }
        // Check the actual live child relation before destroying; guards
        // against stale HWND reuse after a tab has already been torn down.
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, GetParent};
            if !IsWindow(Some(self.container)).as_bool()
                || !IsWindow(Some(self.child)).as_bool()
                || GetParent(self.child).ok() != Some(self.container)
            {
                return Err("Контейнер вкладки уже закрыт или изменён.".to_string());
            }
            DestroyWindow(self.container).map_err(|e| e.to_string())
        }
    }
    pub fn is_audible(&self) -> Option<bool> {
        // CEF's audio capture handler would redirect audio playback; it is
        // not an audible-status probe. Unknown is conservative, not silence.
        None
    }
}

// This method must run on CEF's already-initialized browser UI thread. The
// native host created by the shell is initially hidden for its generation.
#[allow(clippy::too_many_arguments)]
pub fn create_view(
    hwnd: HWND,
    rect: RECT,
    id: u64,
    generation: u64,
    initial_url: &str,
    events: EventQueue,
    commands: CommandQueue,
    downloads: DownloadManager,
    blocker: Blocker,
) -> Result<(), String> {
    if currently_on(ThreadId::UI) == 0 {
        return Err("CEF UI ещё не готов.".to_string());
    }
    if !allowed_address(initial_url) {
        return Err("Некорректный начальный адрес.".to_string());
    }
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return Err("Контейнер вкладки не найден.".to_string());
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if root.0.is_null() {
        return Err("Главное окно не найдено.".to_string());
    }
    let key = TabKey {
        id,
        generation,
        container: hwnd.0 as usize,
    };
    let state = UiState {
        root,
        container: hwnd,
        events: Rc::downgrade(&events),
        commands: Rc::downgrade(&commands),
        browser: Rc::new(RefCell::new(None)),
        load_outcome: Rc::new(RefCell::new(None)),
        pending_dialog: Rc::new(RefCell::new(None)),
        downloads,
    };
    let added = TABS.with(|tabs| {
        let mut tabs = tabs.borrow_mut();
        if let std::collections::hash_map::Entry::Vacant(entry) = tabs.entry(key) {
            entry.insert(state);
            true
        } else {
            false
        }
    });
    if !added {
        return Err("Повторное создание вкладки.".to_string());
    }
    let page = Arc::new(RwLock::new(initial_url.to_string()));
    let mut client = TabClient::new(key, blocker, page);
    let bounds = Rect {
        x: rect.left,
        y: rect.top,
        width: (rect.right - rect.left).max(1),
        height: (rect.bottom - rect.top).max(1),
    };
    let window = WindowInfo {
        runtime_style: RuntimeStyle::ALLOY,
        ..Default::default()
    }
    .set_as_child(sys::HWND(hwnd.0.cast()), &bounds);
    let accepted = browser_host_create_browser(
        Some(&window),
        Some(&mut client),
        Some(&CefString::from(initial_url)),
        Some(&BrowserSettings::default()),
        None,
        None,
    );
    if accepted == 0 {
        TABS.with(|tabs| {
            tabs.borrow_mut().remove(&key);
        });
        return Err("CEF отказался создать вкладку.".to_string());
    }
    Ok(())
}

fn allowed_address(raw: &str) -> bool {
    !raw.chars().any(|c| c.is_control()) && crate::navigation::is_allowed_navigation_url(raw)
}
fn allowed_engine_navigation(raw: &str) -> bool {
    // In-page blob/data and PDF viewer internals are engine resources, not
    // external OS schemes. The address bar itself keeps the stricter policy.
    if allowed_address(raw) {
        return true;
    }
    if raw.chars().any(|c| c.is_control()) {
        return false;
    }
    url::Url::parse(raw).is_ok_and(|url| {
        matches!(
            url.scheme(),
            "blob" | "data" | "chrome-error" | "chrome-extension"
        ) || (url.scheme() == "about" && matches!(url.path(), "blank" | "srcdoc"))
    })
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
fn emit_popup(key: TabKey, target: Option<&CefString>, gesture: i32) {
    if gesture != 0
        && let Some(url) = popup_url(target)
    {
        send_event(
            key,
            BrowserEvent::Popup {
                id: key.id,
                generation: key.generation,
                url,
            },
        );
    }
}
wrap_client! {
    struct TabClient {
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

wrap_life_span_handler! {
    struct TabLife { key: TabKey }
    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let key = self.key;
            let Some(browser) = browser else {
                if let Some(state) = TABS.with(|tabs| tabs.borrow_mut().remove(&key)) {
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
            let view = View { browser: state.browser.clone(), browser_id, container: state.container, child };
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
            let Some(state) = TABS.with(|tabs| tabs.borrow_mut().remove(&key)) else { return; };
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
            _target_disposition: WindowOpenDisposition, user_gesture: i32,
            _popup_features: Option<&PopupFeatures>, _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>, _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>, _no_javascript_access: Option<&mut i32>,
        ) -> i32 {
            emit_popup(self.key, target_url, user_gesture);
            // No unmanaged native popups or unrequested shell launches.
            1
        }
    }
}

wrap_display_handler! {
    struct TabDisplay { key: TabKey, page: Arc<RwLock<String>> }
    impl DisplayHandler {
        fn on_address_change(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, url: Option<&CefString>) {
            if !frame.is_some_and(|frame| frame.is_main() != 0) { return; }
            let Some(url) = url else { return; };
            let url = url.to_string();
            if let Ok(mut page) = self.page.write() { *page = url.clone(); }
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
    struct TabLoad { key: TabKey }
    impl LoadHandler {
        fn on_loading_state_change(&self, _browser: Option<&mut Browser>, is_loading: i32, back: i32, forward: i32) {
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
                }
        }
        fn on_load_end(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, _http_status_code: i32) {
            if !frame.is_some_and(|frame| frame.is_main() != 0) { return; }
            if let Some(state) = ui_state(self.key) {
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

wrap_jsdialog_handler! {
    struct TabDialog { key: TabKey }
    impl JsdialogHandler {
        fn on_before_unload_dialog(&self, browser: Option<&mut Browser>, _message_text: Option<&CefString>, _is_reload: i32,
            callback: Option<&mut JsdialogCallback>) -> i32 {
            let (Some(browser), Some(callback), Some(state)) = (browser,callback,ui_state(self.key)) else { return 0; };
            let prompt = BeforeUnloadPrompt(Rc::new(RefCell::new(Some(callback.clone()))));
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

wrap_request_handler! {
    struct TabRequest { key: TabKey, blocker: Blocker, page: Arc<RwLock<String>> }
    impl RequestHandler {
        fn on_before_browse(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>,
            request: Option<&mut Request>, _user_gesture: i32, _is_redirect: i32) -> i32 {
            let Some(request) = request else { return 1; };
            let uri = CefString::from(&request.url()).to_string();
            let allowed = allowed_engine_navigation(&uri);
            if frame.is_some_and(|frame| frame.is_main() != 0)
                && let Some(state) = ui_state(self.key) {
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
            if disposition == WindowOpenDisposition::CURRENT_TAB { return 0; }
            if matches!(disposition, WindowOpenDisposition::NEW_FOREGROUND_TAB |
                WindowOpenDisposition::NEW_BACKGROUND_TAB | WindowOpenDisposition::NEW_WINDOW | WindowOpenDisposition::NEW_POPUP) {
                emit_popup(self.key, target_url, user_gesture);
                return 1;
            }
            // Default save-to-disk remains CEF download handler; unknown
            // dispositions (including OS launch) do not open new windows.
            i32::from(disposition != WindowOpenDisposition::SAVE_TO_DISK)
        }
        fn on_render_process_terminated(&self, _browser: Option<&mut Browser>, status: TerminationStatus,
            error_code: i32, error_string: Option<&CefString>) {
            let text = error_string.map(CefString::to_string).unwrap_or_default();
            send_event(self.key, BrowserEvent::ProcessFailed { id: self.key.id, generation: self.key.generation,
                message: format!("Процесс рендеринга CEF остановлен ({status:?}, {error_code}): {text}") });
        }
        fn resource_request_handler(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            request: Option<&mut Request>, is_navigation: i32, is_download: i32,
            _initiator: Option<&CefString>, _disable_default_handling: Option<&mut i32>) -> Option<ResourceRequestHandler> {
            // IO thread. Never read or write UI TLS, HWND, CEF tab object, or
            // the Rc command queue from here. Avoid allocating handler for
            // normal HTTP resources when the blocker is disabled.
            let request = request?;
            let uri = CefString::from(&request.url()).to_string();
            // CEF produces a canonical URL. A quick scheme-prefix test
            // avoids IDNA/path parsing for every ordinary subresource with
            // blocking disabled; unusual URLs fall into the deny-handler path.
            let network = uri.starts_with("https://") || uri.starts_with("http://");
            let block_candidate = network && is_navigation == 0 && is_download == 0
                && self.blocker.is_enabled() && matches!(request.resource_type(),
                    ResourceType::IMAGE | ResourceType::SCRIPT | ResourceType::XHR | ResourceType::PING);
            if network && !block_candidate && is_navigation == 0 { return None; }
            Some(TabResource::new(self.blocker.clone(), self.page.clone(), block_candidate))
        }
    }
}

wrap_resource_request_handler! {
    struct TabResource { blocker: Blocker, page: Arc<RwLock<String>>, block_candidate: bool }
    impl ResourceRequestHandler {
        fn on_before_resource_load(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            request: Option<&mut Request>, _callback: Option<&mut Callback>) -> ReturnValue {
            if self.block_candidate && self.blocker.is_enabled()
                && let (Some(request), Ok(page)) = (request, self.page.read()) {
                    let request_url = CefString::from(&request.url()).to_string();
                    // User-configured third-party domain block only; never
                    // intercept documents, media, downloads or certificates.
                    if self.blocker.should_block(&request_url, &page) {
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

wrap_input_handler! {
    struct TabInput { key: TabKey }
    impl InputHandler {
        fn on_pre_keyboard_event(&self, _browser: Option<&mut Browser>, event: Option<&KeyboardInputEvent>,
            _context: Option<&InputEventContext>, _is_keyboard_shortcut: Option<&mut i32>) -> i32 {
            let Some(event) = event else { return 0; };
            if event.type_ != KeyEventType::RAWKEYDOWN && event.type_ != KeyEventType::KEYDOWN { return 0; }
            let flags = event.modifiers;
            let ctrl = flags & (sys::cef_event_flags_t::CEF_EVENTFLAG_CONTROL_DOWN.0 as u32) != 0;
            let shift = flags & (sys::cef_event_flags_t::CEF_EVENTFLAG_SHIFT_DOWN.0 as u32) != 0;
            let alt = flags & (sys::cef_event_flags_t::CEF_EVENTFLAG_ALT_DOWN.0 as u32) != 0;
            let repeat = flags & (sys::cef_event_flags_t::CEF_EVENTFLAG_IS_REPEAT.0 as u32) != 0;
            let Some(command) = shortcut(event.windows_key_code, ctrl, shift, alt) else { return 0; };
            if !repeat
                && let Some(state) = ui_state(self.key) { state.command(command); }
            1
        }
    }
}

fn shortcut(key: i32, ctrl: bool, shift: bool, alt: bool) -> Option<Command> {
    match (key, ctrl, shift, alt) {
        (0x54, true, false, false) => Some(Command::NewTab),
        (0x54, true, true, false) => Some(Command::ReopenTab),
        (0x57, true, false, false) => Some(Command::CloseActive),
        (0x4c, true, false, false) | (0x75, false, false, false) => Some(Command::FocusAddress),
        (0x09, true, false, false) => Some(Command::NextTab),
        (0x09, true, true, false) => Some(Command::PreviousTab),
        (0x52, true, false, false) | (0x74, false, false, false) => Some(Command::Reload),
        (0x25, false, false, true) => Some(Command::Back),
        (0x27, false, false, true) => Some(Command::Forward),
        (0x4a, true, false, false) => Some(Command::ToggleDownloads),
        (0x44, true, false, false) => Some(Command::ToggleBookmark),
        (0x42, true, false, false) => Some(Command::ToggleBookmarks),
        (0x7a, false, false, false) => Some(Command::ToggleFullscreen),
        _ => None,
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
    fn shortcut_modifiers_are_exact() {
        assert!(matches!(
            shortcut(0x54, true, false, false),
            Some(Command::NewTab)
        ));
        assert!(matches!(
            shortcut(0x54, true, true, false),
            Some(Command::ReopenTab)
        ));
        assert!(shortcut(0x54, true, false, true).is_none());
        assert!(shortcut(0x54, false, false, false).is_none());
    }
}
