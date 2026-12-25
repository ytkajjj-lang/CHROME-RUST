//! Windowed browser creation and live native tab operations. Media stays with
//! Chromium: hide the container, never suspend or capture playback.
use super::TabClient;
use super::diagnostics;
use super::lifecycle::{InspectorClient, inspector_associated};
use super::navigation::allowed_address;
use super::state::{BrowserSlot, EventQueue, TabKey, UiState, insert_ui_state, remove_ui_state};
use crate::app_types::CommandQueue;
use crate::blocker::Blocker;
use crate::downloads::DownloadManager;
use crate::lifecycle::CommitProof;
use crate::navigation::home;
use cef::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, RwLock};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetParent, GetWindowRect, IsWindow, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE,
    SWP_NOZORDER, SetWindowPos, ShowWindow,
};

pub struct View {
    browser: BrowserSlot,
    commit: Rc<RefCell<CommitProof>>,
    homes: Rc<RefCell<home::HomeHistory>>,
    browser_id: i32,
    container: HWND,
    child: HWND,
}
impl View {
    pub(super) fn from_created(
        browser: BrowserSlot,
        commit: Rc<RefCell<CommitProof>>,
        homes: Rc<RefCell<home::HomeHistory>>,
        browser_id: i32,
        container: HWND,
        child: HWND,
    ) -> Self {
        Self {
            browser,
            commit,
            homes,
            browser_id,
            container,
            child,
        }
    }
    fn live(&self) -> Result<Browser, String> {
        let browser = self.browser.borrow().as_ref().cloned();
        browser
            .filter(|b| b.is_valid() != 0)
            .ok_or_else(|| "Вкладка уже закрыта.".to_string())
    }
    pub fn browser_id(&self) -> i32 {
        self.browser_id
    }
    pub fn child_hwnd(&self) -> HWND {
        self.child
    }
    pub fn current_url(&self) -> Option<String> {
        let frame = self.live().ok()?.main_frame()?;
        let url = CefString::from(&frame.url()).to_string();
        (!url.is_empty()).then(|| self.homes.borrow().model_url(&url).to_owned())
    }
    pub fn navigate(&self, url: &str, prefs: &crate::model::Preferences) -> Result<(), String> {
        if !allowed_address(url) {
            return Err("Схема адреса не разрешена.".to_string());
        }
        let browser = self.live()?;
        let frame = browser
            .main_frame()
            .ok_or_else(|| "Страница ещё не готова.".to_string())?;
        self.commit.borrow_mut().reset_for_transition();
        let target = self.homes.borrow_mut().engine_url_with(url, prefs);
        frame.load_url(Some(&CefString::from(target.as_str())));
        Ok(())
    }
    pub fn go_back(&self) -> Result<(), String> {
        let browser = self.live()?;
        if browser.can_go_back() != 0 {
            self.commit.borrow_mut().reset_for_transition();
            browser.go_back();
        }
        Ok(())
    }
    pub fn go_forward(&self) -> Result<(), String> {
        let browser = self.live()?;
        if browser.can_go_forward() != 0 {
            self.commit.borrow_mut().reset_for_transition();
            browser.go_forward();
        }
        Ok(())
    }
    pub fn reload(&self) -> Result<(), String> {
        let browser = self.live()?;
        self.commit.borrow_mut().reset_for_transition();
        browser.reload();
        Ok(())
    }
    /// A read-only snapshot of this exact confirmed page, not of edited input.
    /// Unknown is represented by None; do not keep displaying an older result.
    pub fn page_security(&self, expected_url: &str) -> Option<String> {
        if currently_on(ThreadId::UI) == 0 {
            return None;
        }
        let browser = self.live().ok()?;
        if browser.identifier() != self.browser_id {
            return None;
        }
        diagnostics::page_security(&browser, &self.commit, expected_url)
    }
    /// Only an explicit user diagnostic on the exact stable current tab.
    pub(crate) fn start_media_probe(
        &self,
        id: u64,
        generation: u64,
        expected_url: &str,
    ) -> Result<super::MediaProbe, String> {
        let browser = self.live()?;
        if browser.identifier() != self.browser_id {
            return Err("Вкладка уже изменена.".into());
        }
        let token = diagnostics::media_document_token(&browser, &self.commit, expected_url).ok_or(
            "Текущая вкладка ещё меняется; дождитесь стабильного адреса и повторите снимок.",
        )?;
        let key = TabKey {
            id,
            generation,
            container: self.container.0 as usize,
        };
        super::MediaProbe::start(self.browser.clone(), key, self.browser_id, token)
    }
    /// Cheap active-document token check at ordinary UI-pump boundaries.
    pub(crate) fn media_probe_current(&self, probe: &super::MediaProbe) -> bool {
        let token = self.commit.try_borrow().ok().and_then(|p| p.media_token());
        token.is_some_and(|t| probe.matches(self.browser_id, t))
            && self
                .live()
                .is_ok_and(|b| b.identifier() == self.browser_id && b.is_loading() == 0)
    }
    /// Check the exact stable main-frame and visible-entry identities again,
    /// including same-document address changes and full navigations.
    pub(crate) fn media_probe_confirmed(
        &self,
        probe: &super::MediaProbe,
        expected_url: &str,
    ) -> bool {
        self.live()
            .ok()
            .filter(|b| b.identifier() == self.browser_id)
            .and_then(|b| diagnostics::media_document_token(&b, &self.commit, expected_url))
            .is_some_and(|t| probe.matches(self.browser_id, t))
    }
    /// Only call in response to an explicit native user action on the active tab.
    /// CEF owns the separate local inspector window (no remote debugging).
    pub fn open_devtools(&self) -> Result<(), String> {
        if currently_on(ThreadId::UI) == 0 {
            return Err("CEF UI ещё не готов.".to_owned());
        }
        let browser = self.live()?;
        let host = browser
            .host()
            .filter(|h| h.is_ready_to_be_closed() == 0)
            .ok_or_else(|| "Вкладка уже закрывается.".to_owned())?;
        if browser.identifier() != self.browser_id {
            return Err("Вкладка уже изменена.".to_owned());
        }
        // The pinned CEF UI-thread ShowDevTools call creates/focuses a separate
        // Chrome-style browser synchronously. A dedicated client owns its
        // lifecycle (never the tab's Alloy container). No custom URL, launch,
        // script injection, transport endpoint or remote debugging.
        let mut client = InspectorClient::new(self.browser_id);
        host.show_dev_tools(None, Some(&mut client), None, None);
        if host.has_dev_tools() != 0 && inspector_associated(self.browser_id) {
            Ok(())
        } else {
            Err("CEF не подтвердил открытие локального DevTools текущей вкладки.".to_owned())
        }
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
        if unsafe { GetParent(self.child) }.ok() != Some(self.container) {
            return Err("Окно CEF не принадлежит контейнеру вкладки.".to_owned());
        }
        // The native engine can resize its HWND independently (for example on a
        // DPI transition). Cache only successful requests and validate a cached
        // hit against actual native geometry before skipping the operation.
        {
            let mut child = RECT::default();
            let mut container = RECT::default();
            if unsafe { GetWindowRect(self.child, &mut child) }.is_ok()
                && unsafe { GetWindowRect(self.container, &mut container) }.is_ok()
                && child.left - container.left == rect.left
                && child.top - container.top == rect.top
                && child.right - child.left == width
                && child.bottom - child.top == height
            {
                return Ok(());
            }
        }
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
        .map_err(|e| e.to_string())?;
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
    prefs: &crate::model::Preferences,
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
    let homes = Rc::new(RefCell::new(home::HomeHistory::default()));
    let target = homes.borrow_mut().engine_url_with(initial_url, prefs);
    let state = UiState {
        root,
        container: hwnd,
        events: Rc::downgrade(&events),
        commands: Rc::downgrade(&commands),
        browser: Rc::new(RefCell::new(None)),
        load_outcome: Rc::new(RefCell::new(None)),
        commit: Rc::new(RefCell::new(Default::default())),
        homes,
        pending_dialog: Rc::new(RefCell::new(None)),
        downloads,
    };
    let added = insert_ui_state(key, state);
    if !added {
        return Err("Повторное создание вкладки.".to_string());
    }
    let page = Arc::new(RwLock::new(crate::navigation::host_of(initial_url)));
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
        Some(&CefString::from(target.as_str())),
        Some(&BrowserSettings::default()),
        None,
        None,
    );
    if accepted == 0 {
        remove_ui_state(key);
        return Err("CEF отказался создать вкладку.".to_string());
    }
    Ok(())
}
