//! Explicit, bounded local Media inspector snapshot. No remote debugger,
//! arbitrary method strings/parameters, raw result logging or page mutation.
use super::state::{BrowserSlot, TabKey, ui_state};
use crate::diagnostics::MediaSnapshot;
use cef::*;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;

const HOLD: Duration = Duration::from_secs(2);

struct Capture {
    snapshot: MediaSnapshot,
    deadline: Instant,
    enable_id: Option<i32>,
    acknowledged: Option<bool>,
    early_results: Vec<(i32, bool)>,
    detached: bool,
    stopped: bool,
}
impl Capture {
    fn set_enable_id(&mut self, id: i32) {
        self.enable_id = Some(id);
        self.acknowledged = self
            .early_results
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, ok)| *ok);
        self.early_results.clear();
    }
    fn result(&mut self, id: i32, success: bool) {
        if self.enable_id == Some(id) {
            self.acknowledged = Some(success);
        } else if self.enable_id.is_none() && self.early_results.len() < 4 {
            // ExecuteDevToolsMethod(0) assigns the ID; tolerate a result during
            // that call without accepting unrelated or later method results.
            self.early_results.push((id, success));
        }
    }
}

/// The observer carries only thread-safe data and an opaque tab key. CEF may
/// AddRef/Release on other threads, but observer callbacks occur on UI thread.
fn is_source(key: TabKey, browser_id: i32, token: u64, browser: Option<&mut Browser>) -> bool {
    if currently_on(ThreadId::UI) == 0
        || !browser.is_some_and(|b| {
            b.is_valid() != 0 && b.identifier() == browser_id && b.is_loading() == 0
        })
    {
        return false;
    }
    let Some(state) = ui_state(key) else {
        return false;
    };
    let current = state.commit.try_borrow().ok().and_then(|c| c.media_token()) == Some(token);
    // Visibility is a second guard against stale packets during a tab switch.
    current && unsafe { IsWindowVisible(state.container).as_bool() }
}
wrap_dev_tools_message_observer! {
    struct MediaObserver { key: TabKey, browser_id: i32, token: u64, capture: Arc<Mutex<Capture>> }
    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(&self, browser: Option<&mut Browser>, id:i32, success:i32, _result:Option<&[u8]>) {
            if !is_source(self.key,self.browser_id,self.token,browser) {return;}
            if let Ok(mut c)=self.capture.lock() && !c.stopped && Instant::now()<c.deadline {
                c.result(id,success!=0);
            }
        }
        fn on_dev_tools_event(&self, browser:Option<&mut Browser>, method:Option<&CefString>, params:Option<&[u8]>) {
            let (Some(method),Some(params))=(method,params) else {return;};
            // No other protocol events are parsed, even if a different CEF
            // observer or a real DevTools window is active.
            let method=method.to_string();
            if !matches!(method.as_str(),"Media.playerPropertiesChanged"|"Media.playerEventsAdded"|"Media.playerCreated"|"Media.playersCreated") || !is_source(self.key,self.browser_id,self.token,browser) {return;}
            if let Ok(mut c)=self.capture.lock() && !c.stopped && Instant::now()<c.deadline {
                c.snapshot.accept(&method,params);
            }
        }
        fn on_dev_tools_agent_detached(&self, browser:Option<&mut Browser>) {
            // Detachment invalidates the response; no raw reason or data kept.
            if browser.is_some_and(|b|b.identifier()==self.browser_id) && let Ok(mut c)=self.capture.lock() {
                c.detached=true;
            }
        }
    }
}

/// Retain the registration, not a second strong browser reference. The tab's
/// BrowserSlot is emptied by its own OnBeforeClose. The ordinary UI pump drops
/// the request after at most HOLD, earlier on navigation/tab change/shutdown.
pub(crate) struct MediaProbe {
    slot: BrowserSlot,
    browser_id: i32,
    token: u64,
    capture: Arc<Mutex<Capture>>,
    registration: Option<Registration>,
    deadline: Instant,
    submitted: bool,
}
impl MediaProbe {
    pub(super) fn start(
        slot: BrowserSlot,
        key: TabKey,
        browser_id: i32,
        token: u64,
    ) -> Result<Self, String> {
        if currently_on(ThreadId::UI) == 0 {
            return Err("CEF UI ещё не готов.".into());
        }
        let browser = slot
            .borrow()
            .as_ref()
            .cloned()
            .filter(|b| b.is_valid() != 0 && b.identifier() == browser_id)
            .ok_or("Вкладка уже закрыта.")?;
        let host = browser
            .host()
            .filter(|h| h.is_ready_to_be_closed() == 0)
            .ok_or("Вкладка уже закрывается.")?;
        if host.has_dev_tools() != 0 {
            return Err("У текущей вкладки уже открыт DevTools. Используйте его раздел Media или закройте его и повторите снимок.".into());
        }
        let deadline = Instant::now() + HOLD;
        let capture = Arc::new(Mutex::new(Capture {
            snapshot: MediaSnapshot::default(),
            deadline,
            enable_id: None,
            acknowledged: None,
            early_results: Vec::new(),
            detached: false,
            stopped: false,
        }));
        let mut observer = MediaObserver::new(key, browser_id, token, capture.clone());
        let registration = host
            .add_dev_tools_message_observer(Some(&mut observer))
            .ok_or("CEF не зарегистрировал локальное наблюдение Media.")?;
        let mut probe = Self {
            slot,
            browser_id,
            token,
            capture,
            registration: Some(registration),
            deadline,
            submitted: false,
        };
        // These are the only two literal DevTools methods used by this feature.
        // Both belong to event subscription, not input, requests, DOM or script.
        let id = host.execute_dev_tools_method(0, Some(&CefString::from("Media.enable")), None);
        if id <= 0 {
            return Err("CEF не принял локальное наблюдение Media.".into());
        }
        probe.submitted = true;
        if let Ok(mut c) = probe.capture.lock() {
            c.set_enable_id(id);
        }
        Ok(probe)
    }
    pub(crate) fn matches(&self, browser_id: i32, token: u64) -> bool {
        self.browser_id == browser_id && self.token == token
    }
    pub(crate) fn complete(&self, now: Instant) -> bool {
        now >= self.deadline
    }
    pub(crate) fn report(&self) -> String {
        let Ok(c) = self.capture.lock() else {
            return "CEF Media: снимок недоступен. Текущий декодер неизвестен.".into();
        };
        if c.detached || c.acknowledged != Some(true) {
            return "CEF Media: CEF не подтвердил локальную подписку/снимок. Текущий декодер неизвестен.".into();
        }
        c.snapshot.report()
    }
}
impl Drop for MediaProbe {
    fn drop(&mut self) {
        if let Ok(mut c) = self.capture.lock() {
            c.stopped = true;
        }
        // Disable just our Media subscription before releasing the observer.
        // Never send a close command or operate on a replacement tab/browser.
        if self.submitted && currently_on(ThreadId::UI) != 0 {
            let browser = self.slot.borrow().as_ref().cloned();
            if let Some(browser) =
                browser.filter(|b| b.is_valid() != 0 && b.identifier() == self.browser_id)
                && let Some(host) = browser.host()
                && host.is_ready_to_be_closed() == 0
            {
                host.execute_dev_tools_method(0, Some(&CefString::from("Media.disable")), None);
            }
        }
        self.registration.take();
    }
}
