//! UI-thread storage, event queue and single-use beforeunload replies.
use super::view::View;
use crate::app_types::{Command, WAKE};
use crate::downloads::DownloadManager;
use crate::lifecycle::CommitProof;
use cef::{Browser, CefString, ImplJsdialogCallback, JsdialogCallback, ThreadId, currently_on};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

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
    /// Confirmed successful committed main-frame HTTP(S) navigation.
    Committed {
        id: u64,
        generation: u64,
        browser_id: i32,
        url: String,
        title: String,
        committed_at: std::time::Instant,
    },
    FocusBoundary {
        id: u64,
        generation: u64,
        reverse: bool,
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
        background: bool,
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
    pub(super) fn new(callback: JsdialogCallback) -> Self {
        Self(Rc::new(RefCell::new(Some(callback))))
    }
    pub fn is_pending(&self) -> bool {
        self.0.borrow().is_some()
    }
    pub fn cont(&self, success: i32, user_input: Option<&CefString>) {
        let callback = self.0.borrow_mut().take();
        if let Some(callback) = callback {
            callback.cont(success, user_input);
        }
    }
    pub(super) fn cancel(&self) {
        self.0.borrow_mut().take();
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub(super) struct TabKey {
    pub(super) id: u64,
    pub(super) generation: u64,
    pub(super) container: usize,
}

pub(super) type BrowserSlot = Rc<RefCell<Option<Browser>>>;
pub(super) type LoadOutcome = Rc<RefCell<Option<Result<(), String>>>>;

#[derive(Clone)]
pub(super) struct UiState {
    pub(super) root: HWND,
    pub(super) container: HWND,
    pub(super) events: Weak<RefCell<VecDeque<BrowserEvent>>>,
    pub(super) commands: Weak<RefCell<VecDeque<Command>>>,
    pub(super) browser: BrowserSlot,
    pub(super) load_outcome: LoadOutcome,
    pub(super) commit: Rc<RefCell<CommitProof>>,
    pub(super) homes: Rc<RefCell<crate::navigation::home::HomeHistory>>,
    pub(super) pending_dialog: Rc<RefCell<Option<BeforeUnloadPrompt>>>,
    pub(super) downloads: DownloadManager,
}

// CEF may AddRef/Release handler objects on arbitrary threads. No handler
// contains a Rust Rc/RefCell or a pointer to UI state; it owns only TabKey
// and optionally thread-safe rule state. The browser-thread callbacks
// retrieve a cloned UI state from TLS and drop the TLS borrow before using it.
thread_local! {
    static TABS: RefCell<HashMap<TabKey, UiState>> = RefCell::new(HashMap::new());
}

pub(super) fn insert_ui_state(key: TabKey, state: UiState) -> bool {
    TABS.with(|tabs| {
        let mut tabs = tabs.borrow_mut();
        if let std::collections::hash_map::Entry::Vacant(entry) = tabs.entry(key) {
            entry.insert(state);
            true
        } else {
            false
        }
    })
}

pub(super) fn remove_ui_state(key: TabKey) -> Option<UiState> {
    TABS.with(|tabs| tabs.borrow_mut().remove(&key))
}

pub(super) fn ui_state(key: TabKey) -> Option<UiState> {
    if currently_on(ThreadId::UI) == 0 {
        return None;
    }
    TABS.with(|tabs| tabs.borrow().get(&key).cloned())
}
pub(super) fn send_event(key: TabKey, event: BrowserEvent) -> bool {
    ui_state(key).is_some_and(|state| state.send(event))
}
impl UiState {
    pub(super) fn send(&self, event: BrowserEvent) -> bool {
        if let Some(queue) = self.events.upgrade() {
            queue.borrow_mut().push_back(event);
            let _ = unsafe { PostMessageW(Some(self.root), WAKE, WPARAM(0), LPARAM(0)) };
            true
        } else {
            false
        }
    }
    pub(super) fn command(&self, command: Command) {
        if let Some(queue) = self.commands.upgrade() {
            queue.borrow_mut().push_back(command);
            let _ = unsafe { PostMessageW(Some(self.root), WAKE, WPARAM(0), LPARAM(0)) };
        }
    }
}
