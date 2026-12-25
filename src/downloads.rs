//! Native CEF download events, progress, and explicit UI commands.
#[cfg(any(windows, test))]
mod common {
    use std::{
        ffi::OsStr,
        io,
        path::{Path, PathBuf},
        time::Instant,
    };

    // CEF may release its ref-counted handler anywhere. Keep actual Rust Rc state in
    // a thread-local registry and pass only globally unique scalar IDs to CEF.
    pub struct LocalRegistry<T> {
        entries: std::collections::BTreeMap<u64, std::rc::Weak<T>>,
    }
    impl<T> LocalRegistry<T> {
        pub const fn new() -> Self {
            Self {
                entries: std::collections::BTreeMap::new(),
            }
        }
        pub fn register(&mut self, value: &std::rc::Rc<T>) -> u64 {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT_KEY: AtomicU64 = AtomicU64::new(1);
            let mut key = NEXT_KEY.load(Ordering::Relaxed);
            loop {
                let next = key.checked_add(1).expect("local registry keys exhausted");
                match NEXT_KEY.compare_exchange_weak(
                    key,
                    next,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => break,
                    Err(actual) => key = actual,
                }
            }
            self.entries.retain(|_, value| value.strong_count() > 0);
            self.entries.insert(key, std::rc::Rc::downgrade(value));
            key
        }
        pub fn get(&self, key: u64) -> Option<std::rc::Rc<T>> {
            self.entries.get(&key)?.upgrade()
        }
        #[cfg(test)]
        pub fn len(&self) -> usize {
            self.entries.len()
        }
    }

    #[derive(Debug, Default)]
    pub struct Speed {
        last: Option<(Instant, u64)>,
        pub bytes_per_second: f64,
    }
    impl Speed {
        pub fn sample(&mut self, now: Instant, bytes: u64, running: bool) {
            if !running {
                self.last = None;
                self.bytes_per_second = 0.0;
                return;
            }
            if let Some((then, previous)) = self.last {
                let elapsed = now.saturating_duration_since(then).as_secs_f64();
                if elapsed < 0.1 {
                    return;
                }
                if bytes >= previous {
                    let rate = (bytes - previous) as f64 / elapsed;
                    self.bytes_per_second +=
                        (rate - self.bytes_per_second) * (1.0 - (-elapsed / 2.0).exp());
                } else {
                    self.bytes_per_second = 0.0;
                }
            }
            self.last = Some((now, bytes));
        }
        pub fn eta(&self, received: u64, total: Option<u64>) -> Option<u64> {
            if self.bytes_per_second < 1.0 {
                return None;
            }
            Some((total?.saturating_sub(received) as f64 / self.bytes_per_second).ceil() as u64)
        }
    }

    pub fn safe_filename(name: &OsStr) -> bool {
        let Some(name) = name.to_str() else {
            return false;
        };
        if name.is_empty()
            || name.ends_with([' ', '.'])
            || name.starts_with(' ')
            || name.chars().any(|c| {
                c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            })
            || name.encode_utf16().count() > 255
        {
            return false;
        }
        let stem = name
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        if matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) {
            return false;
        }
        if let Some(tail) = stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            && matches!(
                tail,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        {
            return false;
        }
        true
    }
    pub fn choose_unique(
        directory: &Path,
        filename: &OsStr,
        reserved: &[PathBuf],
    ) -> io::Result<PathBuf> {
        if !directory.is_absolute() || !safe_filename(filename) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Некорректный путь загрузки",
            ));
        }
        let file = Path::new(filename);
        let stem = file
            .file_stem()
            .and_then(OsStr::to_str)
            .unwrap_or("download");
        let ext = file.extension().and_then(OsStr::to_str);
        for n in 0..10_000 {
            let candidate = if n == 0 {
                directory.join(filename)
            } else {
                let suffix = format!(" ({n})");
                let ext_len = ext.map_or(0, |s| s.encode_utf16().count() + 1);
                let limit = 255usize.saturating_sub(suffix.encode_utf16().count() + ext_len);
                let mut units = 0;
                let shortened: String = stem
                    .chars()
                    .take_while(|c| {
                        units += c.len_utf16();
                        units <= limit
                    })
                    .collect();
                let name = match ext {
                    Some(e) => format!("{shortened}{suffix}.{e}"),
                    None => format!("{shortened}{suffix}"),
                };
                if !safe_filename(OsStr::new(&name)) {
                    continue;
                }
                directory.join(name)
            };
            let key = candidate.to_string_lossy().to_lowercase();
            if reserved
                .iter()
                .any(|p| p.to_string_lossy().to_lowercase() == key)
            {
                continue;
            }
            match std::fs::symlink_metadata(&candidate) {
                Ok(_) => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(candidate),
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Не найдено свободное имя загрузки",
        ))
    }

    // An atomically-created, previously nonexistent directory keeps downloads apart.
    // CEF controls the actual file opening; we never overwrite an existing target.
    pub fn reserve(directory: &Path, id: u64, name: &OsStr) -> std::io::Result<PathBuf> {
        if !directory.is_absolute() || !safe_filename(name) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Некорректный путь загрузки",
            ));
        }
        std::fs::create_dir_all(directory)?;
        for attempt in 0..1000u32 {
            let own = directory.join(format!("chrome-{}-{id}-{attempt}", std::process::id()));
            match std::fs::create_dir(&own) {
                Ok(()) => return choose_unique(&own, name, &[]),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "Не найдена свободная папка загрузки",
        ))
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum State {
        Running,
        Paused,
        Interrupted,
        Complete,
        Cancelled,
        Failed,
    }
    impl State {
        pub fn active(self) -> bool {
            matches!(self, Self::Running | Self::Paused)
        }
        #[cfg(windows)]
        pub fn label(self) -> &'static str {
            match self {
                Self::Running => "Загружается",
                Self::Paused => "Пауза",
                Self::Interrupted => "Прервана",
                Self::Complete => "Готово",
                Self::Cancelled => "Отменена",
                Self::Failed => "Ошибка загрузки",
            }
        }
    }
}

#[cfg(windows)]
mod native {
    use super::common::{LocalRegistry, Speed, State, reserve, safe_filename};
    use crate::app_types::DownloadView;
    use cef::*;
    use std::{cell::RefCell, ffi::OsStr, path::PathBuf, rc::Rc as Shared, time::Instant};

    const MAX_COMPLETED: usize = 200;

    struct Item {
        id: u64,
        tab: u64,
        cef_id: u32,
        selected: Option<PathBuf>,
        actual: Option<PathBuf>,
        label: String,
        callback: Option<DownloadItemCallback>,
        state: State,
        received: u64,
        total: Option<u64>,
        speed: Speed,
    }
    impl Item {
        fn view(&self) -> DownloadView {
            let mut detail = format!("{} · {}", self.state.label(), size(self.received));
            if let Some(total) = self.total {
                detail.push_str(&format!(" / {}", size(total)));
            }
            if self.state == State::Running {
                detail.push_str(&format!(
                    " · {}/с",
                    size(self.speed.bytes_per_second.max(0.0) as u64)
                ));
                if let Some(seconds) = self.speed.eta(self.received, self.total) {
                    detail.push_str(&format!(
                        " · {:02}:{:02}:{:02}",
                        seconds / 3600,
                        seconds / 60 % 60,
                        seconds % 60
                    ));
                }
            }
            let ready = self.actual.is_some() && self.callback.is_some();
            let can_resume = ready && matches!(self.state, State::Paused | State::Interrupted);
            if self.state == State::Interrupted && can_resume {
                detail.push_str(" · можно попробовать продолжить");
            }
            DownloadView {
                id: self.id,
                label: self.label.clone(),
                detail,
                path: if self.state == State::Complete {
                    self.actual.as_ref()
                } else if self.state.active() {
                    self.actual.as_ref().or(self.selected.as_ref())
                } else {
                    None
                }
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
                active: self.state.active(),
                can_pause: ready && self.state == State::Running,
                can_resume,
                can_cancel: self.callback.is_some() && self.state.active(),
            }
        }
    }

    fn size(bytes: u64) -> String {
        if bytes < 1024 {
            return format!("{bytes} Б");
        }
        let units = ["КиБ", "МиБ", "ГиБ", "ТиБ"];
        let mut value = bytes as f64 / 1024.0;
        let mut i = 0;
        while value >= 1024.0 && i < units.len() - 1 {
            i += 1;
            value /= 1024.0;
        }
        format!("{value:.1} {}", units[i])
    }

    struct Inner {
        next_id: u64,
        directory: Option<PathBuf>,
        items: Vec<Item>,
    }

    thread_local! {
        static MANAGERS: RefCell<LocalRegistry<RefCell<Inner>>> =
            const { RefCell::new(LocalRegistry::new()) };
    }

    /// The app uses a single CEF UI event loop. Never transfer this Rc across threads.
    #[derive(Clone)]
    pub struct DownloadManager(Shared<RefCell<Inner>>, u64);

    impl DownloadManager {
        pub fn new(directory: Option<PathBuf>) -> Self {
            let directory = match directory {
                Some(path) if path.is_absolute() => Some(path),
                Some(path) => std::env::current_dir().ok().map(|base| base.join(path)),
                None => std::env::var_os("USERPROFILE")
                    .map(|p| PathBuf::from(p).join("Downloads").join("Chrome-Rust")),
            };
            let state = Shared::new(RefCell::new(Inner {
                next_id: 1,
                directory,
                items: Vec::new(),
            }));
            let key = MANAGERS.with(|registry| registry.borrow_mut().register(&state));
            Self(state, key)
        }
        fn from_key(key: u64) -> Option<Self> {
            MANAGERS
                .try_with(|registry| registry.try_borrow().ok()?.get(key))
                .ok()
                .flatten()
                .map(|state| Self(state, key))
        }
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
                label: if safe_filename(OsStr::new(&name)) {
                    name
                } else {
                    "Недопустимое имя файла".to_owned()
                },
                callback: None,
                state,
                received: 0,
                total: None,
                speed: Speed::default(),
            });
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
            // The object is borrowed only for this callback. Snapshot all fields before mutating app state.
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
            let full_path = CefString::from(&item.full_path()).to_string();
            let actual = if full_path.is_empty() {
                None
            } else {
                Some(PathBuf::from(full_path))
            };
            let callback = callback.cloned();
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
                    row.speed.sample(Instant::now(), received, false);
                }
                if matches!(state, State::Running | State::Paused | State::Interrupted) {
                    if callback.is_some() {
                        std::mem::replace(&mut row.callback, callback)
                    } else {
                        None
                    }
                } else {
                    row.callback.take()
                }
            };
            drop(old);
        }
        pub fn poll(&self) -> Vec<DownloadView> {
            // Evict old terminal history; release callback references outside RefCell borrow.
            let evicted = {
                let mut inner = self.0.borrow_mut();
                let now = Instant::now();
                for item in &mut inner.items {
                    item.speed
                        .sample(now, item.received, item.state == State::Running);
                }
                let mut done = 0;
                let mut removed = Vec::new();
                for index in (0..inner.items.len()).rev() {
                    if !inner.items[index].state.active() {
                        done += 1;
                        if done > MAX_COMPLETED {
                            removed.push(inner.items.remove(index));
                        }
                    }
                }
                removed
            };
            drop(evicted);
            self.0.borrow().items.iter().rev().map(Item::view).collect()
        }
        pub fn has_active(&self) -> bool {
            self.0.borrow().items.iter().any(|i| i.state.active())
        }
        pub fn active_for_tab(&self, tab: u64) -> bool {
            self.0
                .borrow()
                .items
                .iter()
                .any(|i| i.tab == tab && i.state.active())
        }
        fn operation(
            &self,
            id: u64,
            permitted: impl FnOnce(&Item) -> bool,
        ) -> Result<DownloadItemCallback, String> {
            let inner = self.0.borrow();
            let item = inner
                .items
                .iter()
                .find(|i| i.id == id)
                .ok_or_else(|| "Загрузка не найдена".to_owned())?;
            if !permitted(item) {
                return Err("Действие недоступно для загрузки".to_owned());
            }
            item.callback
                .clone()
                .ok_or_else(|| "Загрузка завершена".to_owned())
        }
        pub fn pause(&self, id: u64) -> Result<(), String> {
            self.operation(id, |i| i.state == State::Running && i.actual.is_some())?
                .pause();
            Ok(())
        }
        pub fn resume(&self, id: u64) -> Result<(), String> {
            self.operation(id, |i| {
                matches!(i.state, State::Paused | State::Interrupted) && i.actual.is_some()
            })?
            .resume();
            Ok(())
        }
        pub fn cancel(&self, id: u64) -> Result<(), String> {
            self.operation(id, |i| i.state.active())?.cancel();
            Ok(())
        }
        /// Explicit close only, called after the app has ensured active downloads have finished/cancelled.
        pub fn tab_closed(&self, tab: u64) {
            let callbacks = {
                let mut inner = self.0.borrow_mut();
                inner
                    .items
                    .iter_mut()
                    .filter(|i| i.tab == tab)
                    .filter_map(|i| {
                        if i.state.active() {
                            i.state = State::Failed;
                        }
                        i.callback.take()
                    })
                    .collect::<Vec<_>>()
            };
            drop(callbacks);
        }
        pub fn path(&self, id: u64) -> Option<PathBuf> {
            self.0
                .borrow()
                .items
                .iter()
                .find(|i| i.id == id && i.state == State::Complete)
                .and_then(|i| i.actual.clone())
        }
    }

    wrap_download_handler! {
        // Scalars only: CEF can AddRef/Release this wrapper off the UI thread.
        struct DownloadEvents { manager_key: u64, tab_id: u64 }
        impl DownloadHandler {
            fn can_download(&self, _browser: Option<&mut Browser>, _url: Option<&CefString>, _method: Option<&CefString>) -> i32 { 1 }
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
}
#[cfg(windows)]
pub use native::DownloadManager;
#[cfg(test)]
mod tests {
    use super::common::*;
    use std::{
        ffi::OsStr,
        path::PathBuf,
        time::{Duration, Instant},
    };
    #[test]
    fn speed_resets_on_pause_and_regressing_counter() {
        let start = Instant::now();
        let mut speed = Speed::default();
        speed.sample(start, 0, true);
        speed.sample(start + Duration::from_secs(2), 4096, true);
        assert!(speed.bytes_per_second > 1000.0 && speed.bytes_per_second < 2048.0);
        assert!(speed.eta(4096, Some(8192)).is_some());
        speed.sample(start + Duration::from_secs(3), 4096, false);
        assert_eq!(speed.eta(4096, Some(8192)), None);
        speed.sample(start + Duration::from_secs(30), 4096, true);
        assert_eq!(speed.bytes_per_second, 0.0);
        speed.sample(start + Duration::from_secs(31), 10, true);
        assert_eq!(speed.bytes_per_second, 0.0);
    }
    #[test]
    fn lifecycle_marks_only_running_and_paused_active() {
        for state in [State::Running, State::Paused] {
            assert!(state.active());
        }
        for state in [
            State::Complete,
            State::Cancelled,
            State::Failed,
            State::Interrupted,
        ] {
            assert!(!state.active());
        }
    }
    #[test]
    fn rejects_windows_reserved_and_unsafe_names() {
        for name in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "a:b",
            "nUl.txt",
            "lpt¹.pdf",
            "com9",
            "a.",
            "a ",
            "x\n",
            "a?",
            "AUX .foo",
        ] {
            assert!(!safe_filename(OsStr::new(name)), "{name:?}");
        }
        for name in [
            "hello.txt",
            "имя.zip",
            "test (2).pdf",
            "lpt10.txt",
            ".hidden",
        ] {
            assert!(safe_filename(OsStr::new(name)), "{name:?}");
        }
    }
    #[test]
    fn duplicate_names_are_not_overwritten() {
        let dir =
            std::env::temp_dir().join(format!("chrome-rust-download-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("data.zip"), b"existing").unwrap();
        let reserved = [dir.join("DATA (1).ZIP")];
        let next = choose_unique(&dir, OsStr::new("data.zip"), &reserved).unwrap();
        assert_eq!(next, dir.join("data (2).zip"));
        assert_eq!(std::fs::read(dir.join("data.zip")).unwrap(), b"existing");
        assert!(choose_unique(&PathBuf::from("relative"), OsStr::new("x"), &[]).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn atomic_directories_keep_same_filename_separate() {
        let root =
            std::env::temp_dir().join(format!("chrome-cef-reserve-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let first = reserve(&root, 123, OsStr::new("same.zip")).unwrap();
        std::fs::write(&first, b"preserve").unwrap();
        let second = reserve(&root, 123, OsStr::new("same.zip")).unwrap();
        assert_ne!(first, second);
        assert!(first.parent().unwrap().is_dir());
        assert!(second.parent().unwrap().is_dir());
        assert!(!second.exists());
        assert_eq!(std::fs::read(first).unwrap(), b"preserve");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn registry_is_weak_and_keys_do_not_resolve_on_other_threads() {
        use std::{cell::RefCell, rc::Rc};
        thread_local! {
            static LOCAL: RefCell<LocalRegistry<u32>> = const { RefCell::new(LocalRegistry::new()) };
        }
        let value = Rc::new(7);
        let key = LOCAL.with(|r| r.borrow_mut().register(&value));
        assert_eq!(LOCAL.with(|r| r.borrow().get(key).map(|p| *p)), Some(7));
        assert_eq!(Rc::strong_count(&value), 1);
        std::thread::spawn(move || {
            // Different thread even with another value registered cannot resolve this key.
            let other = Rc::new(99);
            let other_key = LOCAL.with(|r| r.borrow_mut().register(&other));
            assert_ne!(other_key, key);
            assert!(LOCAL.with(|r| r.borrow().get(key).is_none()));
        })
        .join()
        .unwrap();
        drop(value);
        assert!(LOCAL.with(|r| r.borrow().get(key).is_none()));
        let later = Rc::new(8);
        let later_key = LOCAL.with(|r| r.borrow_mut().register(&later));
        assert_ne!(key, later_key);
        assert_eq!(LOCAL.with(|r| r.borrow().len()), 1);
    }
}
