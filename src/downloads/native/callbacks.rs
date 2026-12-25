//! Native CEF download callbacks. All state belongs to the UI-thread manager.
use super::*;

impl DownloadManager {
    pub fn handler(&self, tab_id: u64) -> DownloadHandler {
        DownloadEvents::new(self.1, tab_id)
    }
    pub fn on_before_download(
        &self,
        tab_id: u64,
        item: &DownloadItem,
        suggested_name: Option<&CefString>,
        callback: &BeforeDownloadCallback,
    ) -> bool {
        if item.is_valid() == 0 {
            return true;
        }
        // Defense in depth for the browser's own download callback: an
        // external/file scheme cannot become an OS download even if another
        // engine callback was not observed. Ordinary HTTP(S), valid data/blob
        // saves remain supported and no file is automatically executed.
        if !crate::navigation::is_allowed_download_url(&CefString::from(&item.url()).to_string())
            || !self.can_accept(tab_id)
        {
            return true;
        }
        let cef_id = item.id();
        let name = suggested_name
            .map(ToString::to_string)
            .unwrap_or_else(|| CefString::from(&item.suggested_file_name()).to_string());
        let (id, directory) = {
            let mut inner = self.0.borrow_mut();
            if inner
                .items
                .iter()
                .any(|i| i.tab == tab_id && i.cef_id == cef_id)
            {
                return true;
            }
            let id = inner.next_id;
            let Some(next) = id.checked_add(1) else {
                return true;
            };
            inner.next_id = next;
            (id, inner.directory.clone())
        };
        let selected = directory
            .as_ref()
            .and_then(|d| reserve(d, id, OsStr::new(&name)).ok())
            .filter(|p| p.to_str().is_some());
        let state = if selected.is_some() {
            State::Running
        } else {
            State::Failed
        };
        let path_for_cef = selected
            .as_ref()
            .and_then(|p| p.to_str())
            .map(CefString::from);
        let mut inner = self.0.borrow_mut();
        inner.items.push(Item {
            id,
            tab: tab_id,
            cef_id,
            selected,
            actual: None,
            presentation: Presentation::new(
                id,
                if safe_filename(OsStr::new(&name)) {
                    name
                } else {
                    "Недопустимое имя файла".to_owned()
                },
            ),
            callback: None,
            state,
            received: 0,
            total: None,
            speed: Speed::default(),
            pending: None,
            unconfirmed: false,
            cleanup: CleanupRetry::default(),
        });
        inner.gate.changed(true);
        drop(inner);
        // Returning true without continuing cancels an invalid or unsavable download.
        if let Some(path) = path_for_cef {
            callback.cont(Some(&path), 0);
        }
        true
    }
    pub fn on_download_updated(
        &self,
        tab_id: u64,
        item: &DownloadItem,
        callback: Option<&DownloadItemCallback>,
    ) {
        if item.is_valid() == 0 {
            return;
        }
        let cef_id = item.id();
        // Ignore pre-OnBeforeDownload and rejected/evicted rows before touching path or
        // allocating a second CEF callback reference. Never retain the DownloadItem.
        let (need_path, need_callback) = {
            let inner = self.0.borrow();
            let Some(row) = inner
                .items
                .iter()
                .find(|i| i.tab == tab_id && i.cef_id == cef_id)
            else {
                return;
            };
            if row.selected.is_none() {
                return;
            }
            (row.actual.is_none(), row.callback.is_none())
        };
        // Snapshot fields before mutating app state.
        let state = if item.is_complete() != 0 {
            State::Complete
        } else if item.is_canceled() != 0 {
            State::Cancelled
        } else if item.is_interrupted() != 0 {
            State::Interrupted
        } else if item.is_paused() != 0 {
            State::Paused
        } else if item.is_in_progress() != 0 {
            State::Running
        } else {
            State::Failed
        };
        let received = item.received_bytes().max(0) as u64;
        let total = u64::try_from(item.total_bytes()).ok();
        // CEF callbacks address a manager + item ID; after the first valid reference,
        // reuse it in progress updates. Always fetch final path on completion.
        let actual = if need_path || state == State::Complete {
            let full_path = CefString::from(&item.full_path()).to_string();
            if full_path.is_empty() {
                None
            } else {
                Some(PathBuf::from(full_path))
            }
        } else {
            None
        };
        let callback = if need_callback
            && matches!(state, State::Running | State::Paused | State::Interrupted)
        {
            callback.cloned()
        } else {
            None
        };
        let old = {
            let mut inner = self.0.borrow_mut();
            let Some(row) = inner
                .items
                .iter_mut()
                .find(|i| i.tab == tab_id && i.cef_id == cef_id)
            else {
                // CEF may send updates before OnBeforeDownload. Do not retain the download item's reference.
                return;
            };
            if row.selected.is_none() {
                return;
            }
            let before_active = row.active();
            let before_state = row.state;
            // Refuse to expose a completed file elsewhere (e.g. CEF's fallback temp path).
            let actual = actual.filter(|path| {
                path.is_absolute()
                    && row
                        .selected
                        .as_ref()
                        .is_some_and(|p| p.parent() == path.parent())
            });
            if state == State::Complete || actual.is_some() {
                row.actual = actual;
            }
            row.received = received;
            row.total = total;
            row.state = if state == State::Complete && row.actual.is_none() {
                State::Failed
            } else {
                state
            };
            if state != State::Running {
                let _ = row.speed.sample(Instant::now(), received, false);
            }
            if row.pending.is_some_and(|p| p.confirmed(row.state)) {
                row.pending = None;
                row.unconfirmed = false;
            } else if row.state != before_state && row.pending.is_none() {
                // A late native state transition supersedes an expired-command notice.
                row.unconfirmed = false;
            }
            let previous_callback =
                if matches!(state, State::Running | State::Paused | State::Interrupted) {
                    if callback.is_some() {
                        std::mem::replace(&mut row.callback, callback)
                    } else {
                        None
                    }
                } else {
                    row.callback.take()
                };
            let membership_changed = before_active != row.active();
            inner.gate.changed(membership_changed);
            previous_callback
        };
        drop(old);
    }
}

wrap_download_handler! {
    // Scalars only: CEF can AddRef/Release this wrapper off the UI thread.
    struct DownloadEvents { manager_key: u64, tab_id: u64 }
    impl DownloadHandler {
        fn can_download(&self, _browser: Option<&mut Browser>, url: Option<&CefString>, _method: Option<&CefString>) -> i32 {
            i32::from(url.is_some_and(|url|crate::navigation::is_allowed_download_url(&url.to_string()))
                && DownloadManager::from_key(self.manager_key).is_some_and(|manager|manager.can_accept(self.tab_id)))
        }
        fn on_before_download(&self, _browser: Option<&mut Browser>, item: Option<&mut DownloadItem>, name: Option<&CefString>, callback: Option<&mut BeforeDownloadCallback>) -> i32 {
            if let (Some(manager), Some(item), Some(callback)) = (DownloadManager::from_key(self.manager_key), item, callback) {
                manager.on_before_download(self.tab_id, item, name, callback) as i32
            } else { 1 }
        }
        fn on_download_updated(&self, _browser: Option<&mut Browser>, item: Option<&mut DownloadItem>, callback: Option<&mut DownloadItemCallback>) {
            if let (Some(manager), Some(item)) = (DownloadManager::from_key(self.manager_key), item) {
                manager.on_download_updated(self.tab_id, item, callback.as_deref());
            }
        }
    }
}
