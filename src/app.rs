use crate::app_types::{Command, CommandQueue, Panel, TabView};
use crate::blocker::Blocker;
use crate::cef_browser::{BrowserEvent, EventQueue, View, create_view};
use crate::downloads::DownloadManager;
use crate::lifecycle::{CloseAction, Created, Key, Reason, State, Tracker};
use crate::model::Model;
use crate::navigation::{
    BLANK_URL, InputAction, display_url, host_of, is_allowed_navigation_url, parse_input,
    site_key_from_host,
};
use crate::window::Window;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::error::Error;
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, IDYES, MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_YESNO, MSG,
    MWMO_INPUTAVAILABLE, MessageBoxW, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW,
    QS_ALLINPUT, TranslateMessage, WM_QUIT,
};
use windows::core::PCWSTR;

type AppResult<T> = Result<T, Box<dyn Error>>;
struct Config {
    profile: PathBuf,
    download_dir: Option<PathBuf>,
    start_url: Option<String>,
}
impl Config {
    fn parse() -> AppResult<Self> {
        let mut profile = None;
        let mut download_dir = None;
        let mut start_url = None;
        let mut args = std::env::args_os().skip(1);
        while let Some(arg) = args.next() {
            let value = args.next().ok_or("Не задано значение параметра запуска")?;
            match arg.to_str() {
                Some("--profile-dir") if profile.is_none() => profile = Some(PathBuf::from(value)),
                Some("--download-dir") if download_dir.is_none() => {
                    download_dir = Some(PathBuf::from(value))
                }
                Some("--start-url") if start_url.is_none() => {
                    let url = value.into_string().map_err(|_| "Некорректный URL")?;
                    if !is_allowed_navigation_url(&url) {
                        return Err("Схема стартового URL не разрешена".into());
                    }
                    start_url = Some(url);
                }
                _ => {
                    return Err(
                        format!("Неизвестный параметр запуска: {}", arg.to_string_lossy()).into(),
                    );
                }
            }
        }
        let profile = match profile {
            Some(p) => p,
            None => {
                PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("Не найден LocalAppData")?)
                    .join("ChromeRust")
            }
        };
        std::fs::create_dir_all(&profile)?;
        let profile = std::path::absolute(profile)?;
        if let Some(dir) = &download_dir {
            std::fs::create_dir_all(dir)?;
        }
        Ok(Self {
            profile,
            download_dir,
            start_url,
        })
    }
}

// This file is exclusively opened by the running browser; after a crash the OS releases
// the handle. Never remove lock files or touch another browser's profile.
fn lock_profile(profile: &Path) -> AppResult<File> {
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .share_mode(0)
        .open(profile.join("chrome-rust.lock"))
        .map_err(|e| format!("Профиль недоступен или уже открыт в другом экземпляре: {e}"))?)
}

struct Writer {
    sender: Option<SyncSender<Model>>,
    reports: Receiver<Result<(), String>>,
    join: Option<JoinHandle<()>>,
}
impl Writer {
    fn new(profile: PathBuf) -> Self {
        let (sender, receiver) = mpsc::sync_channel::<Model>(1);
        let (tx, reports) = mpsc::channel();
        let join = thread::spawn(move || {
            while let Ok(model) = receiver.recv() {
                let _ = tx.send(model.save(&profile).map_err(|e| e.to_string()));
            }
        });
        Self {
            sender: Some(sender),
            reports,
            join: Some(join),
        }
    }
    fn offer(&self, m: &Model) -> bool {
        self.sender
            .as_ref()
            .is_some_and(|s| match s.try_send(m.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
            })
    }
    fn finish(&mut self, model: &Model) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(model.clone());
        }
        if let Some(thread) = self.join.take() {
            let _ = thread.join();
        }
    }
}

struct App {
    window: Window,
    commands: CommandQueue,
    events: EventQueue,
    model: Model,
    writer: Writer,
    dirty: bool,
    last_save: Instant,
    life: Tracker,
    views: HashMap<i32, View>,
    // URL supplied with the asynchronous CreateBrowser call. If the user
    // navigates while creation is pending, only issue a second navigation when changed.
    creating_urls: HashMap<Key, String>,
    audible: HashSet<u64>,
    focus_pending: Option<u64>,
    downloads: DownloadManager,
    blocker: Blocker,
    panel: Panel,
    fullscreen: bool,
}

impl App {
    fn new(config: Config) -> AppResult<Self> {
        let commands = Rc::new(RefCell::new(VecDeque::new()));
        let window = Window::new(commands.clone())?;
        let mut model = Model::load(&config.profile);
        if let Some(url) = config.start_url {
            model.active_mut().url = url;
            model.active_mut().title.clear();
        }
        let blocker = Blocker::load(&config.profile);
        blocker.configure(
            model.prefs.ad_block_enabled,
            &model.prefs.ad_block_exceptions,
        );
        let downloads = DownloadManager::new(config.download_dir);
        let writer = Writer::new(config.profile.clone());
        let mut app = Self {
            window,
            commands,
            events: Rc::new(RefCell::new(VecDeque::new())),
            model,
            writer,
            dirty: true,
            last_save: Instant::now(),
            life: Tracker::default(),
            views: HashMap::new(),
            creating_urls: HashMap::new(),
            audible: HashSet::new(),
            focus_pending: None,
            downloads,
            blocker,
            panel: Panel::None,
            fullscreen: false,
        };
        app.refresh_tabs();
        app.refresh_bookmarks();
        app.update_active_chrome(true);
        app.window.show();
        app.focus_pending = Some(app.current_id());
        app.ensure_active();
        Ok(app)
    }
    fn status(&self, s: &str) {
        self.window.set_status(s);
    }
    fn current_id(&self) -> u64 {
        self.model.active_id()
    }
    fn key(&self, id: u64) -> Option<Key> {
        self.model.tab(id).map(|t| Key {
            tab_id: id,
            generation: t.generation,
        })
    }
    fn current_key(&self) -> Key {
        self.key(self.current_id()).expect("active model invariant")
    }
    fn valid(&self, id: u64, generation: u64) -> bool {
        let key = Key {
            tab_id: id,
            generation,
        };
        self.key(id) == Some(key) && self.life.live_browser(key).is_some()
    }
    fn view(&self, id: u64) -> Option<&View> {
        let cef_id = self.life.live_browser(self.key(id)?)?;
        self.views.get(&cef_id)
    }
    fn active_view(&self) -> Option<&View> {
        self.view(self.current_id())
    }
    fn refresh_tabs(&self) {
        let tabs: Vec<_> = self
            .model
            .tabs
            .iter()
            .map(|t| TabView {
                id: t.id,
                title: if t.title.is_empty() {
                    display_url(&t.url)
                } else {
                    t.title.clone()
                },
                audible: self.audible.contains(&t.id),
            })
            .collect();
        self.window.set_tabs(&tabs, Some(self.current_id()));
    }
    fn refresh_bookmarks(&self) {
        let bookmarks: Vec<_> = self
            .model
            .bookmarks
            .iter()
            .map(|b| (b.title.clone(), b.url.clone()))
            .collect();
        self.window.set_bookmarks(&bookmarks);
    }
    fn update_active_chrome(&self, force: bool) {
        let t = self.model.active();
        let address = display_url(&t.url);
        if force {
            self.window.force_address(&address);
        } else {
            self.window.set_address(&address);
        }
        self.window.set_nav(t.can_go_back, t.can_go_forward);
        let site = host_of(&t.url).map(|h| site_key_from_host(&h));
        let excepted = site.is_some_and(|s| self.model.prefs.ad_block_exceptions.contains(&s));
        self.window
            .set_adblock(self.model.prefs.ad_block_enabled, excepted);
    }
    fn local_rect(&self) -> RECT {
        let r = self.window.viewport();
        RECT {
            left: 0,
            top: 0,
            right: (r.right - r.left).max(1),
            bottom: (r.bottom - r.top).max(1),
        }
    }
    fn ensure_active(&mut self) {
        let id = self.current_id();
        let key = self.current_key();
        if self.life.is_shutting_down() || self.life.state(key).is_some() {
            return;
        }
        let hwnd = match self.window.create_tab_container(id) {
            Ok(h) => h,
            Err(e) => {
                self.status(&format!("Не удалось создать окно вкладки: {e}"));
                return;
            }
        };
        self.window.show_tab_container(id, false);
        if !self.life.begin_create(key) {
            return;
        }
        let initial_url = self.model.active().url.clone();
        self.model.set_loaded(id, true);
        self.creating_urls.insert(key, initial_url.clone());
        self.status("Загрузка…");
        if let Err(e) = create_view(
            hwnd,
            self.local_rect(),
            id,
            key.generation,
            &initial_url,
            self.events.clone(),
            self.commands.clone(),
            self.downloads.clone(),
            self.blocker.clone(),
        ) {
            self.life.creation_failed(key);
            self.creating_urls.remove(&key);
            self.model.set_loaded(id, false);
            self.window.destroy_tab_container(id);
            self.status(&format!(
                "CEF: ошибка создания вкладки: {e}. Нажмите обновить."
            ));
        }
    }
    fn sync_views(&self) {
        let active = self.current_id();
        for t in &self.model.tabs {
            if t.id != active {
                self.window.show_tab_container(t.id, false);
                if let Some(view) = self.view(t.id) {
                    let _ = view.set_visible(false);
                }
            }
        }
        if let Some(view) = self.active_view() {
            self.window.resize_tab_container(active);
            let _ = view.resize(self.local_rect());
            let _ = view.set_visible(true);
            self.window.show_tab_container(active, true);
        }
    }
    fn activate(&mut self, focus: bool) {
        self.set_fullscreen(false);
        self.refresh_tabs();
        self.update_active_chrome(true);
        self.sync_views();
        self.ensure_active();
        let id = self.current_id();
        if focus {
            if let Some(view) = self.active_view() {
                let _ = view.focus();
            } else {
                self.focus_pending = Some(id);
            }
        }
        self.dirty = true;
    }
    fn navigate(&mut self, input: &str) {
        match parse_input(input) {
            InputAction::Navigate(url) | InputAction::Search { url, .. } => self.navigate_url(url),
            InputAction::Reject { message } => self.status(&message),
            InputAction::Ignore => {}
        }
    }
    fn navigate_url(&mut self, url: String) {
        if !is_allowed_navigation_url(&url) {
            self.status("Этот адрес не поддерживается.");
            return;
        }
        self.leave_fullscreen();
        let id = self.current_id();
        self.window.force_address(&display_url(&url));
        self.status("Загрузка…");
        if let Some(view) = self.view(id) {
            // The model keeps the committed URL until CEF emits Source.
            // A rejected beforeunload/navigation never becomes persisted history.
            if let Err(e) = view.navigate(&url) {
                self.status(&format!("Ошибка перехода: {e}"));
                self.update_active_chrome(true);
            } else {
                let _ = view.focus();
            }
        } else {
            let tab = self.model.active_mut();
            tab.url = url;
            tab.title.clear();
            self.dirty = true;
            self.refresh_tabs();
            self.focus_pending = Some(id);
            self.ensure_active();
        }
    }
    fn restore_actual_url(&mut self, id: u64) {
        let url = self.view(id).and_then(|v| v.current_url());
        if let Some(url) = url.filter(|u| is_allowed_navigation_url(u))
            && let Some(tab) = self.model.tab_mut(id)
        {
            tab.url = url;
            self.dirty = true;
        }
        if id == self.current_id() {
            self.update_active_chrome(true);
        }
    }
    fn new_tab(&mut self, url: &str, focus_address: bool) {
        let previous = self.current_id();
        self.leave_fullscreen();
        let new = self.model.new_tab(url);
        if previous == new {
            self.status("Достигнут предел числа вкладок.");
            return;
        }
        self.focus_pending = None;
        self.activate(!focus_address);
        if focus_address {
            self.window.focus_address();
        }
    }
    fn close_tab(&mut self, id: u64) {
        if self.model.tab(id).is_none() {
            return;
        }
        if self.downloads.active_for_tab(id) {
            self.status(
                "В этой вкладке незавершённая загрузка. Завершите или отмените её в Ctrl+J.",
            );
            self.set_panel(Panel::Downloads);
            return;
        }
        if self.model.tabs.len() == 1 {
            self.request_exit();
            return;
        }
        self.close_browser(id, Reason::Tab, false);
    }
    fn close_browser(&mut self, id: u64, reason: Reason, force: bool) {
        let Some(key) = self.key(id) else {
            return;
        };
        match self.life.request_close(key, reason) {
            CloseAction::Close(browser_id) => {
                if let Some(view) = self.views.get(&browser_id) {
                    view.close(force);
                }
            }
            CloseAction::Pending | CloseAction::AlreadyClosing => {}
            CloseAction::Missing => {
                if reason == Reason::Tab {
                    if self.model.tabs.len() == 1 {
                        self.begin_shutdown();
                        return;
                    }
                    let active = self.current_id() == id;
                    self.model.close(id);
                    if active {
                        self.activate(true);
                    } else {
                        self.refresh_tabs();
                        self.dirty = true;
                    }
                }
            }
        }
    }
    fn unload_active(&mut self) {
        let id = self.current_id();
        if self.model.tabs.len() < 2 {
            self.status("Для выгрузки оставьте ещё одну вкладку.");
            return;
        }
        if self.downloads.active_for_tab(id) {
            self.status("Дождитесь загрузки.");
            return;
        }
        if self.view(id).is_none() {
            self.status("Вкладка еще не загружена.");
            return;
        }
        if !ask(
            self.window.hwnd(),
            "Выгрузить вкладку? Музыка, видео, звонок, несохранённый ввод и временная история могут прерваться. URL и заголовок сохранятся.",
        ) {
            return;
        }
        self.model.cycle(true);
        self.activate(true);
        self.close_browser(id, Reason::Unload, true);
        self.status("Закрытие контроллера выгруженной вкладки…");
    }
    fn set_panel(&mut self, panel: Panel) {
        self.panel = panel;
        if panel == Panel::Downloads {
            self.window.set_downloads(&self.downloads.poll());
        }
        if panel == Panel::Bookmarks {
            self.refresh_bookmarks();
        }
        self.window.set_panel(panel);
        self.sync_views();
    }
    fn set_fullscreen(&mut self, value: bool) {
        if self.fullscreen == value {
            return;
        }
        self.fullscreen = value;
        self.window.set_fullscreen(value);
        self.sync_views();
    }
    fn leave_fullscreen(&mut self) {
        if let Some(v) = self.active_view() {
            let _ = v.exit_fullscreen();
        }
        self.set_fullscreen(false);
    }
    fn toggle_site_exception(&mut self) {
        let Some(site) = host_of(&self.model.active().url).map(|h| site_key_from_host(&h)) else {
            self.status("Для этой страницы нет домена.");
            return;
        };
        let list = &mut self.model.prefs.ad_block_exceptions;
        let added = if let Some(i) = list.iter().position(|v| v == &site) {
            list.remove(i);
            false
        } else {
            if list.len() >= 1024 {
                self.status("Список исключений заполнен.");
                return;
            }
            list.push(site);
            true
        };
        self.blocker.configure(
            self.model.prefs.ad_block_enabled,
            &self.model.prefs.ad_block_exceptions,
        );
        self.dirty = true;
        self.update_active_chrome(false);
        self.status(if added {
            "Сайт добавлен в исключения; перезагрузите страницу."
        } else {
            "Сайт удалён из исключений; перезагрузите страницу."
        });
    }
    fn tick(&mut self) {
        let downloads = self.downloads.poll();
        if self.panel == Panel::Downloads {
            self.window.set_downloads(&downloads);
        }
        while let Ok(result) = self.writer.reports.try_recv() {
            if let Err(e) = result {
                self.status(&format!("Не удалось сохранить сессию: {e}"));
                self.dirty = true;
            }
        }
        if self.dirty
            && self.last_save.elapsed() >= Duration::from_secs(2)
            && self.writer.offer(&self.model)
        {
            self.dirty = false;
            self.last_save = Instant::now();
        }
    }
    fn command(&mut self, cmd: Command) {
        match cmd {
            Command::NewTab => self.new_tab(BLANK_URL, true),
            Command::CloseTab(id) => self.close_tab(id),
            Command::CloseActive => self.close_tab(self.current_id()),
            Command::SelectTab(id) => {
                if id != self.current_id() && self.model.tab(id).is_some() {
                    self.leave_fullscreen();
                    self.model.select(id);
                    self.activate(true);
                }
            }
            Command::NextTab => {
                self.leave_fullscreen();
                self.model.cycle(true);
                self.activate(true);
            }
            Command::PreviousTab => {
                self.leave_fullscreen();
                self.model.cycle(false);
                self.activate(true);
            }
            Command::ReopenTab => {
                self.leave_fullscreen();
                if self.model.reopen().is_some() {
                    self.activate(true);
                }
            }
            Command::Navigate(url) => self.navigate(&url),
            Command::FocusAddress => {
                self.focus_pending = None;
                self.window.focus_address();
            }
            Command::Back => {
                if let Some(v) = self.active_view()
                    && let Err(e) = v.go_back()
                {
                    self.status(&e.to_string());
                }
            }
            Command::Forward => {
                if let Some(v) = self.active_view()
                    && let Err(e) = v.go_forward()
                {
                    self.status(&e.to_string());
                }
            }
            Command::Reload => {
                if let Some(v) = self.active_view() {
                    if let Err(e) = v.reload() {
                        self.status(&e.to_string());
                    }
                } else {
                    self.ensure_active();
                }
            }
            Command::ToggleDownloads => self.set_panel(if self.panel == Panel::Downloads {
                Panel::None
            } else {
                Panel::Downloads
            }),
            Command::ToggleBookmarks => self.set_panel(if self.panel == Panel::Bookmarks {
                Panel::None
            } else {
                Panel::Bookmarks
            }),
            Command::ToggleBookmark => {
                let t = self.model.active();
                let (u, title) = (t.url.clone(), t.title.clone());
                let added = self.model.bookmark_toggle(&u, &title);
                self.dirty = true;
                self.refresh_bookmarks();
                self.status(if added {
                    "Закладка добавлена."
                } else {
                    "Закладка удалена или адрес не подходит."
                });
            }
            Command::OpenBookmark(i) => {
                if let Some(b) = self.model.bookmarks.get(i) {
                    let url = b.url.clone();
                    self.navigate_url(url);
                }
            }
            Command::ToggleAdBlock => {
                self.model.prefs.ad_block_enabled = !self.model.prefs.ad_block_enabled;
                self.blocker.configure(
                    self.model.prefs.ad_block_enabled,
                    &self.model.prefs.ad_block_exceptions,
                );
                self.dirty = true;
                self.update_active_chrome(false);
                self.status(if self.model.prefs.ad_block_enabled {
                    "Фильтр запросов включён. Перезагрузите страницу."
                } else {
                    "Фильтр запросов отключён."
                });
            }
            Command::ToggleSiteException => self.toggle_site_exception(),
            Command::UnloadActive => self.unload_active(),
            Command::ToggleFullscreen => {
                if self.fullscreen {
                    self.leave_fullscreen();
                } else {
                    self.set_fullscreen(true);
                }
            }
            Command::ExitFullscreen => self.leave_fullscreen(),
            Command::PauseDownload(id) => {
                if let Err(e) = self.downloads.pause(id) {
                    self.status(&e.to_string());
                }
            }
            Command::ResumeDownload(id) => {
                if let Err(e) = self.downloads.resume(id) {
                    self.status(&e.to_string());
                }
            }
            Command::CancelDownload(id) => {
                if let Err(e) = self.downloads.cancel(id) {
                    self.status(&e.to_string());
                }
            }
            Command::OpenDownloadFolder(id) => {
                if let Some(path) = self.downloads.path(id)
                    && let Some(dir) = path.parent()
                    && let Err(e) = std::process::Command::new("explorer.exe").arg(dir).spawn()
                {
                    self.status(&e.to_string());
                }
            }
            Command::Resize => self.sync_views(),
            Command::Tick => self.tick(),
            Command::CloseWindow => self.request_exit(),
        }
    }
    fn event(&mut self, evt: BrowserEvent) {
        match evt {
            BrowserEvent::Created {
                id,
                generation,
                view,
            } => {
                let key = Key {
                    tab_id: id,
                    generation,
                };
                let browser_id = view.browser_id();
                let initial = self.creating_urls.remove(&key);
                let current = self.key(id) == Some(key);
                match self.life.on_created(key, browser_id, current) {
                    Created::Attach => {
                        let _ = view.set_visible(false);
                        if id != self.current_id() {
                            self.window.show_tab_container(id, false);
                        }
                        let _ = view.resize(self.local_rect());
                        if let Some(t) = self.model.tab(id)
                            && initial.as_deref() != Some(t.url.as_str())
                        {
                            let _ = view.navigate(&t.url);
                        }
                        self.views.insert(browser_id, view);
                        self.sync_views();
                        if self.focus_pending == Some(id) && id == self.current_id() {
                            if let Some(v) = self.active_view() {
                                let _ = v.focus();
                            }
                            self.focus_pending = None;
                        }
                    }
                    Created::Close => {
                        let _ = view.set_visible(false);
                        self.views.insert(browser_id, view);
                        if let Some(v) = self.views.get(&browser_id) {
                            v.close(true);
                        }
                    }
                    Created::IgnoreDuplicate => {}
                }
            }
            BrowserEvent::CreateFailed {
                id,
                generation,
                message,
            } => {
                let key = Key {
                    tab_id: id,
                    generation,
                };
                let reason = match self.life.state(key) {
                    Some(State::Creating { close }) => close,
                    _ => None,
                };
                if self.life.creation_failed(key) {
                    self.creating_urls.remove(&key);
                    if self.key(id) == Some(key) {
                        self.model.set_loaded(id, false);
                        self.window.destroy_tab_container(id);
                        if reason == Some(Reason::Tab) && !self.life.is_shutting_down() {
                            if self.model.tabs.len() == 1 {
                                self.begin_shutdown();
                            } else {
                                let active = self.current_id() == id;
                                self.model.close(id);
                                if active {
                                    self.activate(true);
                                } else {
                                    self.refresh_tabs();
                                }
                            }
                        }
                    }
                    if !self.life.is_shutting_down() {
                        self.status(&format!(
                            "Не удалось создать вкладку: {message}. Нажмите обновить."
                        ));
                    }
                }
            }
            BrowserEvent::ReadyToClose {
                id,
                generation,
                browser_id,
            } => {
                let key = Key {
                    tab_id: id,
                    generation,
                };
                // The native child is owned by this one exact browser; never
                // destroy a tab container for an old callback or a different instance.
                if self.life.live_browser(key) == Some(browser_id) {
                    let _ = self.life.request_close(key, Reason::External);
                }
                if matches!(self.life.state(key),Some(State::Closing{browser_id:b,..}) if b==browser_id)
                    && self.key(id) == Some(key)
                {
                    self.window.destroy_tab_container(id);
                } else if let Some(view) = self.views.get(&browser_id) {
                    let _ = view.finish_close();
                }
            }
            BrowserEvent::BeforeClose {
                id,
                generation,
                browser_id,
            } => {
                let key = Key {
                    tab_id: id,
                    generation,
                };
                if let Some(closed) = self.life.on_before_close(key, browser_id) {
                    self.views.remove(&browser_id);
                    if !closed.orphan && self.key(id) == Some(key) {
                        self.window.destroy_tab_container(id);
                        self.downloads.tab_closed(id);
                        self.model.set_loaded(id, false);
                        self.audible.remove(&id);
                        if self.focus_pending == Some(id) {
                            self.focus_pending = None;
                        }
                        match closed.reason {
                            Reason::Tab | Reason::External => {
                                if self.model.tabs.len() == 1 {
                                    self.begin_shutdown();
                                } else if !self.life.is_shutting_down() {
                                    let active = self.current_id() == id;
                                    self.model.close(id);
                                    if active {
                                        self.activate(true);
                                    } else {
                                        self.refresh_tabs();
                                        self.dirty = true;
                                    }
                                }
                            }
                            Reason::Unload if !self.life.is_shutting_down() => {
                                self.refresh_tabs();
                                if id == self.current_id() {
                                    self.ensure_active();
                                } else {
                                    self.status("Вкладка выгружена.");
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            BrowserEvent::BeforeUnload {
                id,
                generation,
                browser_id,
                callback,
            } => {
                if !callback.is_pending() {
                    return;
                }
                let key = Key {
                    tab_id: id,
                    generation,
                };
                let allow = self.life.is_shutting_down()
                    || ask(
                        self.window.hwnd(),
                        "Страница предупреждает о несохранённых изменениях. Продолжить?",
                    );
                if !callback.is_pending() {
                    return;
                }
                if !allow {
                    self.life.cancel_close(key, browser_id);
                    if self.life.is_live(key, browser_id) {
                        self.restore_actual_url(id);
                    }
                }
                callback.cont(i32::from(allow), None);
            }
            BrowserEvent::Source {
                id,
                generation,
                url,
            } if self.valid(id, generation) => {
                if is_allowed_navigation_url(&url) {
                    if let Some(t) = self.model.tab_mut(id)
                        && t.url != url
                    {
                        t.url = url;
                        self.dirty = true;
                    }
                    if id == self.current_id() {
                        self.update_active_chrome(false);
                    }
                }
            }
            BrowserEvent::Title {
                id,
                generation,
                title,
            } if self.valid(id, generation) => {
                if let Some(t) = self.model.tab_mut(id)
                    && t.title != title
                {
                    t.title = title;
                    self.dirty = true;
                    self.refresh_tabs();
                }
            }
            BrowserEvent::NavState {
                id,
                generation,
                back,
                forward,
            } if self.valid(id, generation) => {
                if let Some(t) = self.model.tab_mut(id) {
                    t.can_go_back = back;
                    t.can_go_forward = forward;
                }
                if id == self.current_id() {
                    self.window.set_nav(back, forward);
                }
            }
            BrowserEvent::NavigationCompleted {
                id,
                generation,
                success,
                message,
            } if self.valid(id, generation) => {
                if id == self.current_id() {
                    if success {
                        self.status("Готово.");
                    } else if !message.is_empty() {
                        self.restore_actual_url(id);
                        self.status(&format!("Ошибка загрузки: {message}. Нажмите обновить."));
                    } else {
                        self.restore_actual_url(id);
                        self.status("Переход завершён или отменён.");
                    }
                }
            }
            BrowserEvent::Audio {
                id,
                generation,
                audible,
            } if self.valid(id, generation) => {
                let changed = if audible {
                    self.audible.insert(id)
                } else {
                    self.audible.remove(&id)
                };
                if changed {
                    self.refresh_tabs();
                }
            }
            BrowserEvent::Fullscreen {
                id,
                generation,
                full,
            } if self.valid(id, generation) => {
                if id == self.current_id() {
                    self.set_fullscreen(full);
                }
            }
            BrowserEvent::Popup {
                id,
                generation,
                url,
            } if self.valid(id, generation) => {
                if !self.life.is_shutting_down() && is_allowed_navigation_url(&url) {
                    self.new_tab(&url, false);
                } else {
                    self.status("Неподдерживаемая ссылка в новом окне заблокирована.");
                }
            }
            BrowserEvent::ProcessFailed {
                id,
                generation,
                message,
            } if self.valid(id, generation) => {
                self.status(&format!(
                    "Процесс страницы завершился: {message}. Нажмите обновить."
                ));
                // CEF can recreate a renderer on explicit Reload; don't replay forms automatically.
            }
            _ => {}
        }
    }
    fn request_exit(&mut self) {
        if self.life.is_shutting_down() {
            return;
        }
        if self.model.tabs.len() == 1 && !self.downloads.has_active() {
            self.close_browser(self.current_id(), Reason::Tab, false);
            return;
        }
        if !ask(
            self.window.hwnd(),
            "Закрыть браузер? Активные загрузки будут отменены; несохранённые данные страниц могут быть потеряны. Сессия вкладок сохраняется.",
        ) {
            return;
        }
        self.begin_shutdown();
    }
    fn begin_shutdown(&mut self) {
        if self.life.is_shutting_down() {
            return;
        }
        for item in self.downloads.poll() {
            if item.can_cancel {
                let _ = self.downloads.cancel(item.id);
            }
        }
        for (_, browser_id) in self.life.begin_shutdown() {
            if let Some(v) = self.views.get(&browser_id) {
                v.close(true);
            }
        }
        self.status("Закрытие браузерных процессов…");
    }
    fn finish(&mut self) {
        debug_assert!(self.life.ready_to_shutdown());
        self.views.clear();
        self.creating_urls.clear();
        self.events.borrow_mut().clear();
        self.writer.finish(&self.model);
        for result in self.writer.reports.try_iter() {
            if let Err(e) = result {
                show_error(
                    Some(self.window.hwnd()),
                    &format!("Не удалось сохранить сессию: {e}"),
                );
            }
        }
        self.window.destroy();
    }
    fn pump(&mut self) {
        loop {
            let mut msg = MSG::default();
            // The browser and its UI share this thread; never pump while a RefCell
            // borrow is held by a caller.
            for _ in 0..128 {
                // SAFETY: msg is a valid out parameter; this reads our own thread queue.
                if !unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                    break;
                }
                if msg.message == WM_QUIT {
                    self.begin_shutdown();
                    break;
                }
                // SAFETY: the message originated from the current thread queue.
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            cef::do_message_loop_work();
            for _ in 0..256 {
                let cmd = { self.commands.borrow_mut().pop_front() };
                let evt = { self.events.borrow_mut().pop_front() };
                if cmd.is_none() && evt.is_none() {
                    break;
                }
                if let Some(cmd) = cmd
                    && !self.life.is_shutting_down()
                {
                    self.command(cmd);
                }
                if let Some(evt) = evt {
                    self.event(evt);
                }
            }
            if self.life.ready_to_shutdown() {
                self.finish();
                return;
            }
            // SAFETY: no handle array is supplied (0 handles); waits for the UI queue
            // or the next CEF pump tick without busy-spinning.
            unsafe {
                let _ = MsgWaitForMultipleObjectsEx(None, 15, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            }
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
fn ask(hwnd: HWND, text: &str) -> bool {
    let text = wide(text);
    let title = wide("Chrome-Rust");
    // SAFETY: hwnd belongs to this UI thread; both UTF-16 buffers are terminated and live for the call.
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONWARNING,
        ) == IDYES
    }
}
fn show_error(hwnd: Option<HWND>, text: &str) {
    let text = wide(text);
    let title = wide("Chrome-Rust");
    // SAFETY: the strings remain live during this synchronous call.
    unsafe {
        MessageBoxW(
            hwnd,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}
mod startup {
    use cef::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    wrap_browser_process_handler! {
        struct HostContext { ready: Arc<AtomicBool> }
        impl BrowserProcessHandler {
            fn on_context_initialized(&self) { self.ready.store(true, Ordering::Release); }
        }
    }
    wrap_app! {
        struct HostApp { ready: Arc<AtomicBool> }
        impl App {
            fn browser_process_handler(&self) -> Option<BrowserProcessHandler> { Some(HostContext::new(self.ready.clone())) }
        }
    }
    pub fn engine_app(ready: Arc<AtomicBool>) -> cef::App {
        HostApp::new(ready)
    }
}
fn run_browser(args: &cef::MainArgs, sandbox_info: *mut u8) -> AppResult<i32> {
    let config = Config::parse()?;
    let _lock = lock_profile(&config.profile)?;
    let cef_root = config.profile.join("CEF");
    std::fs::create_dir_all(&cef_root)?;
    let cef_root = cef_root
        .to_str()
        .ok_or("Путь профиля не является корректной Unicode-строкой")?;
    let settings = cef::Settings {
        no_sandbox: 0,
        multi_threaded_message_loop: 0,
        external_message_pump: 0,
        command_line_args_disabled: 1,
        root_cache_path: cef::CefString::from(cef_root),
        cache_path: cef::CefString::from(cef_root),
        persist_session_cookies: 0,
        log_severity: cef::LogSeverity::DISABLE,
        ..Default::default()
    };
    // SAFETY: the owning main/browser thread initializes DPI before creating HWNDs.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut handler = startup::engine_app(ready.clone());
    if cef::initialize(
        Some(args),
        Some(&settings),
        Some(&mut handler),
        sandbox_info,
    ) == 0
    {
        // CefInitialize may return false for a normal early exit/relaunch.
        // Match upstream cefsimple: immediately release our profile lock and return
        // CEF's exit code without calling other CEF functions or blocking in a dialog.
        return Ok(cef::get_exit_code());
    }
    let init_started = Instant::now();
    while !ready.load(std::sync::atomic::Ordering::Acquire) {
        cef::do_message_loop_work();
        if init_started.elapsed() > Duration::from_secs(30) {
            drop(handler);
            cef::shutdown();
            return Err("CEF не завершил инициализацию профиля за 30 секунд".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    let mut app = match App::new(config) {
        Ok(app) => app,
        Err(e) => {
            drop(handler);
            cef::shutdown();
            return Err(e);
        }
    };
    app.pump();
    drop(app);
    drop(handler);
    cef::shutdown();
    Ok(0)
}

/// Entry point required by CEF's matching sandbox-enabled bootstrap.exe.
/// Renderer/GPU processes exit through ExecuteProcess, before accessing host state.
///
/// # Safety
/// The matching CEF bootstrap must call this function using its documented
/// Windows ABI and valid HINSTANCE and sandbox_info pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn RunWinMain(
    instance: cef::sys::HINSTANCE,
    _command_line: *mut u16,
    _command_show: i32,
    sandbox_info: *mut u8,
    _version_info: *mut std::ffi::c_void,
) -> i32 {
    if sandbox_info.is_null() {
        show_error(
            None,
            "Chrome-Rust требует оригинальный CEF bootstrap 158.0.7 с Chromium sandbox.",
        );
        return 2;
    }
    let result = std::panic::catch_unwind(|| -> AppResult<i32> {
        let _ = cef::api_hash(cef::sys::CEF_API_VERSION_LAST, 0);
        let args = cef::MainArgs { instance };
        let code = cef::execute_process(Some(&args), None, sandbox_info);
        if code >= 0 {
            return Ok(code);
        }
        run_browser(&args, sandbox_info)
    });
    match result {
        Ok(Ok(code)) => code,
        Ok(Err(e)) => {
            show_error(None, &e.to_string());
            1
        }
        Err(_) => {
            show_error(None, "Непредвиденная ошибка браузера.");
            1
        }
    }
}
