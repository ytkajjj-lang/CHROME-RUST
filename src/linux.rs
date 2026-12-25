//! Experimental Linux x86_64 host. CEF Views owns all native widgets; renderer
//! callbacks never gain an OS bridge. UI objects stay on the CEF UI thread.
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn main() {
    eprintln!("This preview requires Linux x86_64.");
    std::process::exit(2)
}
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn main() {
    match linux::run() {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("Chrome-Rust: {e}");
            std::process::exit(1)
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod linux {
    use cef::*;
    use chrome_rust::{
        model::Model,
        navigation::{self as nav, BLANK_URL, InputAction},
    };
    use std::{
        cell::RefCell,
        collections::{HashMap, HashSet},
        fs::{self, File, OpenOptions},
        io,
        os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        path::{Path, PathBuf},
    };

    const NAME: &str = "Chrome-Rust · Linux preview";
    const BACK: i32 = 1;
    const NEXT: i32 = 2;
    const RELOAD: i32 = 3;
    const NEW: i32 = 4;
    const CYCLE: i32 = 5;
    const ADDRESS: i32 = 6;
    const EXIT: i32 = 7;
    const PREV_TAB: i32 = 8;
    const CLOSE: i32 = 9;
    const STAY: i32 = 10;
    const LEAVE: i32 = 11;
    const GUARDED_ENTER: i32 = 12;

    // One active native close intent: bound to both the model id and the CEF
    // browser id; stale approvals or destruction never close another tab.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum TabClose {
        Waiting(u64),
        Requested(u64, i32),
        Approved(u64, i32),
    }

    fn accept_tab_close(intent: &mut Option<TabClose>, tab: u64, browser: i32) -> bool {
        if *intent != Some(TabClose::Requested(tab, browser)) {
            return false;
        }
        *intent = Some(TabClose::Approved(tab, browser));
        true
    }
    #[derive(Debug, PartialEq, Eq)]
    enum Closed {
        Select(u64),
        ContinueExit,
    }
    fn finish_tab_close(
        intent: &mut Option<TabClose>,
        model: &mut Model,
        quitting: bool,
        tab: u64,
        browser: i32,
    ) -> Option<Closed> {
        if *intent != Some(TabClose::Approved(tab, browser)) {
            return None;
        }
        *intent = None;
        if quitting {
            // Window close retires controllers, not the saved tabs.
            Some(Closed::ContinueExit)
        } else {
            model.close(tab).then(|| Closed::Select(model.active_id()))
        }
    }
    fn next_exit_tab(model: &Model, exists: impl Fn(u64) -> bool) -> Option<u64> {
        let active = model.active_id();
        if exists(active) {
            Some(active)
        } else {
            model.tabs.iter().map(|t| t.id).find(|id| exists(*id))
        }
    }
    struct PendingPrompt {
        tab: u64,
        browser: i32,
        callback: JsdialogCallback,
    }

    // Only the most recent snapshot is retained. The UI never waits for a
    // filesystem write; dropping the writer on normal shutdown flushes it.
    struct Writer {
        latest: std::sync::Arc<std::sync::Mutex<Option<Model>>>,
        wake: Option<std::sync::mpsc::SyncSender<()>>,
        worker: Option<std::thread::JoinHandle<()>>,
    }
    impl Writer {
        fn new(profile: PathBuf) -> std::io::Result<Self> {
            let latest = std::sync::Arc::new(std::sync::Mutex::new(None::<Model>));
            let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
            let work = latest.clone();
            let worker = std::thread::Builder::new()
                .name("session-writer".into())
                .spawn(move || {
                    while rx.recv().is_ok() {
                        let snapshot = work.lock().expect("save queue").take();
                        if let Some(model) = snapshot
                            && let Err(e) = model.save(&profile)
                        {
                            eprintln!("Could not save preview session: {e}");
                        }
                    }
                })?;
            Ok(Self {
                latest,
                wake: Some(tx),
                worker: Some(worker),
            })
        }
        fn submit(&self, model: &Model) {
            *self.latest.lock().expect("save queue") = Some(model.clone());
            if let Some(w) = &self.wake {
                let _ = w.try_send(());
            }
        }
    }
    impl Drop for Writer {
        fn drop(&mut self) {
            self.wake.take();
            if let Some(t) = self.worker.take() {
                let _ = t.join();
            }
        }
    }
    struct Desktop {
        model: Model,
        writer: Writer,
        save_scheduled: bool,
        close_intent: Option<TabClose>,
        prompt: Option<PendingPrompt>,
        _lock: File,
        window: Option<Window>,
        field: Option<Textfield>,
        deck: Option<Panel>,
        tabs: Option<Panel>,
        pages: HashMap<u64, BrowserView>,
        live: HashSet<i32>,
        browser_ids: HashMap<u64, i32>,
        homes: HashMap<u64, nav::home::HomeHistory>,
        pending_addresses: HashMap<u64, String>,
        guard_keys: bool,
        closing: bool,
        destroyed: bool,
    }
    impl Desktop {
        fn close_busy(&self) -> bool {
            self.closing || self.destroyed || self.close_intent.is_some() || self.prompt.is_some()
        }
    }
    thread_local! {static UI:RefCell<Option<Desktop>>=const{RefCell::new(None)};}
    fn ui<T>(f: impl FnOnce(&mut Desktop) -> T) -> Option<T> {
        UI.with(|s| s.borrow_mut().as_mut().map(f))
    }
    fn cf(s: &str) -> CefString {
        CefString::from(s)
    }
    // Opt-in diagnostics contain event names only: never address text, URLs,
    // titles, page content, request headers, cookies or profile paths.
    fn trace_enabled() -> bool {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ENABLED.get_or_init(|| std::env::var("CHROME_RUST_PREVIEW_TRACE").as_deref() == Ok("1"))
    }
    fn event_trace(event: &'static str) {
        if trace_enabled() {
            eprintln!("preview-event {event}");
        }
    }
    fn address_geometry(view: &View) {
        if trace_enabled() && view.window().is_some() {
            let r = view.bounds_in_screen();
            if r.width > 0 && r.height > 0 {
                eprintln!(
                    "preview-address-bounds {} {} {} {}",
                    r.x, r.y, r.width, r.height
                );
            }
        }
    }
    fn local_view_rect(view: &View) -> Option<Rect> {
        // cef-rs 158.1.1's ConvertPointToWindow wrapper passes a copy of
        // the in/out Point and does not copy the resulting coordinates back.
        // GetBounds is documented in parent coordinates, so accumulate
        // those actual values up to (but not including) the owning Window.
        let window = view.window()?;
        let mut root = View::from(&window);
        let mut current = view.clone();
        let size = current.bounds();
        if size.width <= 0 || size.height <= 0 {
            return None;
        }
        let (mut x, mut y) = (0_i32, 0_i32);
        for _ in 0..16 {
            if current.is_same(Some(&mut root)) != 0 {
                return Some(Rect {
                    x,
                    y,
                    width: size.width,
                    height: size.height,
                });
            }
            let r = current.bounds();
            x = x.checked_add(r.x)?;
            y = y.checked_add(r.y)?;
            current = current.parent_view()?;
        }
        None
    }
    fn control_geometry(view: &View, action: i32, tab: u64) {
        if trace_enabled()
            && let Some(r) = local_view_rect(view)
        {
            eprintln!(
                "preview-control-bounds {action} {tab} {} {} {} {}",
                r.x, r.y, r.width, r.height
            );
        }
    }
    fn page_geometry(view: &View, tab: u64) {
        if trace_enabled()
            && let Some(r) = local_view_rect(view)
        {
            eprintln!(
                "preview-page-bounds {tab} {} {} {} {} drawn={} focusable={} focus={}",
                r.x,
                r.y,
                r.width,
                r.height,
                view.is_drawn(),
                view.is_focusable(),
                view.has_focus()
            );
        }
    }
    fn trace_active_page() {
        if trace_enabled()
            && let Some((id, view)) = ui(|s| {
                let id = s.model.active_id();
                s.pages.get(&id).cloned().map(|view| (id, view))
            })
            .flatten()
        {
            page_geometry(&View::from(&view), id);
        }
    }
    fn snapshot_save() {
        ui(|s| s.writer.submit(&s.model));
    }
    wrap_task! {

        struct SaveSoon {}
        impl Task {
            fn execute(&self) {
                ui(|s| s.save_scheduled = false);
                snapshot_save();
            }
        }
    }
    fn schedule_save() {
        let needed = ui(|s| {
            if s.destroyed || s.save_scheduled {
                return false;
            }
            s.save_scheduled = true;
            true
        });
        if needed == Some(true)
            && post_delayed_task(ThreadId::UI, Some(&mut SaveSoon::new()), 650) == 0
        {
            ui(|s| s.save_scheduled = false);
            snapshot_save();
        }
    }
    fn request_tab_close(id: u64, view: BrowserView) {
        if let Some(browser) = view.browser() {
            let bid = browser.identifier();
            if let Some(host) = browser.host() {
                ui(|s| s.close_intent = Some(TabClose::Requested(id, bid)));
                chrome_labels();
                host.close_browser(0);
            } else if ui(|s| s.closing).unwrap_or(false) {
                resume_after_cancel(id);
            }
        } else {
            ui(|s| s.close_intent = Some(TabClose::Waiting(id)));
            chrome_labels();
        }
    }
    fn close_active() {
        let Some((id, last, view)) = ui(|s| {
            (
                s.model.active_id(),
                s.model.tabs.len() == 1,
                s.pages.get(&s.model.active_id()).cloned(),
            )
        }) else {
            return;
        };
        if last {
            action(EXIT);
            return;
        }
        if let Some(view) = view {
            request_tab_close(id, view);
        } else {
            // A failed/lazy creation owns no CEF object and has no beforeunload.
            if let Some(next) = ui(|s| {
                s.model.close(id);
                s.model.active_id()
            }) {
                select(next);
            }
        }
    }
    fn resume_after_cancel(tab: u64) {
        // If a later background tab declines quit, earlier completed close
        // steps cannot be rolled back in CEF. Their model entries remain and
        // will lazily recreate the views when selected.
        ui(|s| {
            s.close_intent = None;
            s.closing = false;
        });
        select(tab);
    }
    fn answer_close(leave: bool) {
        let Some(p) = ui(|s| s.prompt.take()).flatten() else {
            return;
        };
        if ui(|s| s.close_intent == Some(TabClose::Requested(p.tab, p.browser))).unwrap_or(false) {
            if !leave {
                // Return control to CEF before reselecting/showing this view.
                p.callback.cont(0, None);
                resume_after_cancel(p.tab);
            } else {
                p.callback.cont(1, None);
            }
        }
        chrome_labels();
    }
    wrap_task! {
        struct ContinueExit {}
        impl Task {
            fn execute(&self) {
                continue_exit();
            }
        }
    }
    fn queue_exit_step() {
        if post_task(ThreadId::UI, Some(&mut ContinueExit::new())) == 0 {
            // No CEF view is approved/in flight at this boundary. Do not force
            // any browser closed if its UI queue cannot accept the next step.
            if let Some(id) = ui(|s| s.model.active_id()) {
                resume_after_cancel(id);
            }
        }
    }
    fn continue_exit() {
        let next = ui(|s| {
            if !s.closing || s.destroyed || s.close_intent.is_some() {
                return None;
            }
            next_exit_tab(&s.model, |id| s.pages.contains_key(&id))
                .and_then(|id| s.pages.get(&id).cloned().map(|page| (id, page)))
        })
        .flatten();
        if let Some((id, view)) = next {
            request_tab_close(id, view);
        } else if let Some(w) = ui(|s| {
            (s.closing
                && !s.destroyed
                && s.live.is_empty()
                && s.pages.is_empty()
                && s.close_intent.is_none())
            .then(|| s.window.clone())
            .flatten()
        })
        .flatten()
        {
            w.close();
        }
    }
    wrap_task! {

        struct DetachTab {
            id: u64,
            browser: i32,
        }
        impl Task {
            fn execute(&self) {
                let Some((deck, page)) = ui(|s| {
                    if s.close_intent != Some(TabClose::Approved(self.id, self.browser)) {
                        return None;
                    }
                    Some((s.deck.clone()?, s.pages.remove(&self.id)?))
                })
                .flatten() else {
                    return;
                };
                // CEF has accepted beforeunload. The Alloy default would close
                // the entire Views widget. Release only this BrowserView, after
                // the DoClose callback has unwound; OnBeforeClose owns the model edit.
                deck.remove_child_view(Some(&mut View::from(&page)));
                drop(page);
            }
        }
    }
    fn active_page() -> Option<Browser> {
        ui(|s| s.pages.get(&s.model.active_id()).cloned())
            .flatten()?
            .browser()
    }
    fn chrome_labels() {
        let Some((
            w,
            field,
            tabs,
            idx,
            count,
            url,
            title,
            groups,
            prompt,
            quitting,
            busy,
            guard_change,
        )) = ui(|s| {
            let id = s.model.active_id();
            let idx = s.model.tabs.iter().position(|t| t.id == id).unwrap_or(0);
            let start = idx
                .saturating_sub(2)
                .min(s.model.tabs.len().saturating_sub(5));
            let groups = s
                .model
                .tabs
                .iter()
                .skip(start)
                .take(5)
                .map(|t| (t.id, t.id == id, t.title.clone()))
                .collect::<Vec<_>>();
            let t = s.model.active();
            let busy = s.close_busy();
            let guard_change = (busy != s.guard_keys).then_some(busy);
            s.guard_keys = busy;
            (
                s.window.clone(),
                s.field.clone(),
                s.tabs.clone(),
                idx,
                s.model.tabs.len(),
                t.transient_address.unwrap_or(&t.url).to_string(),
                t.title.clone(),
                groups,
                s.prompt.as_ref().map(|p| {
                    s.model
                        .tab(p.tab)
                        .map(|t| t.title.chars().take(42).collect::<String>())
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| format!("#{}", p.tab))
                }),
                s.closing,
                busy,
                guard_change,
            )
        })
        else {
            return;
        };
        if let Some(w) = w {
            if let Some(enabled) = guard_change {
                // Return/Esc/Ctrl+Enter are dialogue accelerators, not
                // permanent browser shortcuts. Do not steal normal Enter
                // from the native address field or an ordinary page.
                for (id, key, ctrl) in [(STAY, 27, 0), (LEAVE, 13, 1), (GUARDED_ENTER, 13, 0)] {
                    if enabled {
                        w.set_accelerator(id, key, 0, ctrl, 0, 1);
                    } else {
                        w.remove_accelerator(id);
                    }
                }
            }
            w.set_title(Some(&cf(&format!(
                "{NAME} · {}/{} · {}",
                idx + 1,
                count,
                if let Some(ref target) = prompt {
                    if quitting {
                        format!("Подтвердите выход · {target}")
                    } else {
                        "Подтвердите закрытие вкладки".into()
                    }
                } else if quitting {
                    "Завершение вкладок…".into()
                } else {
                    title.chars().take(72).collect::<String>()
                }
            ))));
        }
        if let Some(field) = field {
            field.set_enabled((!busy) as i32);
            if field.has_focus() == 0 {
                field.set_text(Some(&cf(if url == BLANK_URL { "" } else { &url })));
            }
        }
        if let Some(tabs) = tabs {
            event_trace("tabs-reset");
            tabs.remove_all_child_views();
            if prompt.is_some() {
                add_button(&tabs, "Остаться (Esc)".into(), STAY, 0);
                let label = if quitting {
                    "Закрыть и продолжить (Ctrl+Enter)"
                } else {
                    "Закрыть вкладку (Ctrl+Enter)"
                };
                add_button(&tabs, label.into(), LEAVE, 0);
                tabs.layout();
                return;
            }
            for (i, (id, on, name)) in groups.into_iter().enumerate() {
                let text = if name.trim().is_empty() {
                    format!("Вкладка {}", idx.saturating_sub(2) + i + 1)
                } else {
                    name.chars().take(16).collect()
                };
                add_button(&tabs, if on { format!("● {text}") } else { text }, 0, id);
            }
            tabs.layout();
        }
    }

    fn theme() -> chrome_rust::model::ThemePalette {
        ui(|s| s.model.prefs.theme.clone()).unwrap_or_default()
    }
    fn argb(rgb: u32) -> u32 {
        0xff00_0000 | ((rgb & 0x0000ff) << 16) | (rgb & 0x00ff00) | ((rgb & 0xff0000) >> 16)
    }
    fn themed_url(id: u64, url: &str) -> String {
        // Histories belong to a live tab. An exact older themed page remains
        // recognizable on Back without treating any other data: document as home.
        ui(|s| {
            s.homes
                .entry(id)
                .or_default()
                .engine_url_with(url, &s.model.prefs)
        })
        .unwrap_or_default()
    }
    wrap_panel_delegate! {
        struct ChromePanel {}
        impl ViewDelegate {
            fn on_theme_changed(&self, view: Option<&mut View>) {
                if let Some(view)=view {
                    // CEF resets View backgrounds when added to a Window
                    // or its theme changes. Reapply the validated palette.
                    view.set_background_color(argb(theme().toolbar().colorref()));
                }
            }
        }
        impl PanelDelegate {}
    }
    fn add_button(parent: &Panel, label: String, action: i32, tab: u64) {
        if let Some(b) = label_button_create(Some(&mut Click::new(action, tab)), Some(&cf(&label)))
        {
            b.set_minimum_size(Some(&Size {
                width: 44,
                height: 32,
            }));
            use chrome_rust::presentation::{Icon, glyph_bitmap};
            let palette = theme();
            let fg = palette.text().colorref();
            let bg = palette.toolbar().colorref();
            b.set_enabled_text_colors(argb(fg));
            b.set_background_color(argb(bg));
            let icon = match action {
                BACK => Some(Icon::Back),
                NEXT => Some(Icon::Forward),
                RELOAD => Some(Icon::Refresh),
                NEW => Some(Icon::Plus),
                CLOSE => Some(Icon::Close),
                _ => None,
            };
            if let Some(icon) = icon
                && let Some(mut img) = image_create()
            {
                for (scale, pixel) in [(1.0, 18u32), (1.5, 27), (2.0, 36)] {
                    let bytes: Vec<u8> = glyph_bitmap(icon, pixel, fg, bg)
                        .iter()
                        .flat_map(|x| x.to_le_bytes())
                        .collect();
                    img.add_bitmap(
                        scale,
                        pixel as i32,
                        pixel as i32,
                        ColorType::BGRA_8888,
                        AlphaType::OPAQUE,
                        Some(&bytes),
                    );
                }
                b.set_image(ButtonState::NORMAL, Some(&mut img));
            }
            b.set_tooltip_text(Some(&cf(&label)));
            let mut v = View::from(&b);
            parent.add_child_view(Some(&mut v));
        }
    }
    wrap_button_delegate! {

        struct Click {
            action: i32,
            tab: u64,
        }
        impl ViewDelegate {
            fn on_theme_changed(&self, view: Option<&mut View>) {
                if let Some(view)=view {
                    let palette=theme();
                    view.set_background_color(argb(palette.toolbar().colorref()));
                    if let Some(button)=view.as_button().and_then(|b|b.as_label_button()) {
                        button.set_enabled_text_colors(argb(palette.text().colorref()));
                    }
                }
            }
            fn on_layout_changed(&self, view: Option<&mut View>, _bounds: Option<&Rect>) {
                if let Some(view)=view {
                    control_geometry(view,self.action,self.tab);
                }
            }
        }
        impl ButtonDelegate {
            fn on_button_pressed(&self, _b: Option<&mut Button>) {
                if self.tab != 0 {
                    select(self.tab)
                } else {
                    action(self.action)
                }
            }
        }
    }
    fn action(id: i32) {
        if ui(|s| s.prompt.is_some()).unwrap_or(false) {
            if id == STAY || id == LEAVE {
                answer_close(id == LEAVE);
            }
            return;
        }
        if ui(|s| s.close_busy()).unwrap_or(true) {
            return;
        }
        match id {
            CLOSE => close_active(),
            BACK => {
                if let Some(b) = active_page()
                    && b.can_go_back() != 0
                {
                    b.go_back();
                }
            }
            NEXT => {
                if let Some(b) = active_page()
                    && b.can_go_forward() != 0
                {
                    b.go_forward();
                }
            }
            RELOAD => {
                if let Some(b) = active_page() {
                    b.reload();
                }
            }
            NEW => {
                if let Some(t) = ui(|s| s.model.new_tab(BLANK_URL)) {
                    select(t);
                }
            }
            CYCLE | PREV_TAB => {
                if let Some(t) = ui(|s| s.model.cycle(id == CYCLE)).flatten() {
                    select(t);
                }
            }
            ADDRESS => {
                if let Some(t) = ui(|s| s.field.clone()).flatten() {
                    t.request_focus();
                    t.select_all(0);
                    if t.has_focus() != 0 {
                        event_trace("address-ready");
                    } else {
                        event_trace("address-focus-requested");
                    }
                }
            }
            EXIT => {
                if let Some(w) = ui(|s| s.window.clone()).flatten() {
                    w.close();
                }
            }
            _ => {}
        }
    }
    fn submit(raw: &str) {
        event_trace("address-submit");
        if ui(|s| s.close_busy()).unwrap_or(true) {
            return;
        }
        let target =
            match ui(|s| nav::parse_input_with_provider(raw, &s.model.prefs.search_provider))
                .unwrap_or(InputAction::Ignore)
            {
                InputAction::Navigate(u) | InputAction::Search { url: u, .. } => u,
                InputAction::Reject { message } => {
                    event_trace("address-rejected");
                    if let Some(window) = ui(|s| s.window.clone()).flatten() {
                        window
                            .set_title(Some(&cf(&format!("{NAME} · Адрес не открыт: {message}"))));
                    }
                    return;
                }
                InputAction::Ignore => {
                    event_trace("address-empty");
                    return;
                }
            };
        event_trace("address-accepted");
        let Some(id) = ui(|s| s.model.active_id()) else {
            return;
        };
        if let Some(b) = active_page()
            && load_address(id, &b, &target)
        {
            ui(|s| {
                s.pending_addresses.remove(&id);
            });
            return;
        }
        // A Views browser can legitimately be null before the native child
        // is created. Keep only the latest validated input for this model
        // tab; never send it to whichever tab happens to be active later.
        if ui(|s| s.pages.contains_key(&id) && !s.browser_ids.contains_key(&id)) == Some(true) {
            ui(|s| {
                s.pending_addresses.insert(id, target);
            });
            event_trace("address-deferred");
        } else {
            event_trace("address-view-unavailable");
        }
    }
    fn load_address(id: u64, b: &Browser, target: &str) -> bool {
        let Some(active) = ui(|s| {
            (!s.close_busy() && s.browser_ids.get(&id) == Some(&b.identifier()))
                .then(|| s.model.active_id() == id)
        })
        .flatten() else {
            return false;
        };
        let Some(frame) = b.main_frame() else {
            return false;
        };
        frame.load_url(Some(&cf(&themed_url(id, target))));
        event_trace("address-load");
        if active {
            if let Some(view) = ui(|s| s.pages.get(&id).cloned()).flatten() {
                view.request_focus();
            }
            if let Some(host) = b.host() {
                host.set_focus(1);
            }
        }
        true
    }
    wrap_task! {
        struct SubmitReady {
            id: u64,
            browser: i32,
        }
        impl Task {
            fn execute(&self) {
                let target = ui(|s| {
                    if s.browser_ids.get(&self.id)!=Some(&self.browser) {
                        return None;
                    }
                    let target = s.pending_addresses.remove(&self.id);
                    if s.close_busy() {
                        return None;
                    }
                    Some((s.pages.get(&self.id)?.clone(), target?))
                }).flatten();
                if let Some((view, target)) = target && let Some(b) = view.browser() {
                    load_address(self.id,&b,&target);
                }
            }
        }
    }
    const MOD_SHIFT: u32 = sys::cef_event_flags_t::CEF_EVENTFLAG_SHIFT_DOWN.0 as u32;
    const MOD_CTRL: u32 = sys::cef_event_flags_t::CEF_EVENTFLAG_CONTROL_DOWN.0 as u32;
    const MOD_ALT: u32 = sys::cef_event_flags_t::CEF_EVENTFLAG_ALT_DOWN.0 as u32;
    const MOD_OTHER: u32 = sys::cef_event_flags_t::CEF_EVENTFLAG_COMMAND_DOWN.0 as u32
        | sys::cef_event_flags_t::CEF_EVENTFLAG_ALTGR_DOWN.0 as u32;
    const REPEAT: u32 = sys::cef_event_flags_t::CEF_EVENTFLAG_IS_REPEAT.0 as u32;
    fn shortcut(key: i32, modifiers: u32, kind: KeyEventType, busy: bool) -> Option<i32> {
        if !matches!(kind, KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN) {
            return None;
        }
        let mods = modifiers & (MOD_SHIFT | MOD_CTRL | MOD_ALT | MOD_OTHER);
        match (key, mods) {
            (27, 0) if busy => Some(STAY),
            (13, MOD_CTRL) if busy => Some(LEAVE),
            (13, 0) if busy => Some(GUARDED_ENTER),
            (76, MOD_CTRL) => Some(ADDRESS),
            (84, MOD_CTRL) => Some(NEW),
            (87, MOD_CTRL) => Some(CLOSE),
            (9, MOD_CTRL) => Some(CYCLE),
            (9, m) if m == MOD_CTRL | MOD_SHIFT => Some(PREV_TAB),
            (82, MOD_CTRL) => Some(RELOAD),
            (37, MOD_ALT) => Some(BACK),
            (39, MOD_ALT) => Some(NEXT),
            (81, MOD_CTRL) => Some(EXIT),
            _ => None,
        }
    }
    wrap_task! {
        struct ShortcutTask { command: i32 }
        impl Task {
            fn execute(&self) {
                action(self.command);
            }
        }
    }
    fn trace_key_probe(key: i32, modifiers: u32, kind: KeyEventType, route: &'static str) {
        // Only the explicit CI probe chord (Control/L) and F9 sentinel,
        // never arbitrary key codes, characters, DOM text or typed input.
        static PROBE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *PROBE.get_or_init(|| {
            std::env::var("CHROME_RUST_PREVIEW_TRACE_SHORTCUT_PROBE").as_deref() == Ok("1")
        }) && (key == 120
            || key == 17
            || ((key == 76 || key == 108) && modifiers & MOD_CTRL != 0))
        {
            eprintln!("preview-key-probe {route} key={key} modifiers={modifiers} kind={kind:?}");
        }
    }
    fn handle_shortcut(key: i32, modifiers: u32, kind: KeyEventType, route: &'static str) -> i32 {
        trace_key_probe(key, modifiers, kind, route);
        let busy = ui(|s| s.close_busy()).unwrap_or(true);
        let Some(command) = shortcut(key, modifiers, kind, busy) else {
            return 0;
        };
        event_trace(route);
        if command == ADDRESS {
            event_trace("address-shortcut");
        }
        // Keep CEF input callbacks simple: complete potentially reentrant
        // window/tab operations after this keyboard dispatch unwinds.
        if modifiers & REPEAT != 0 || command == GUARDED_ENTER {
            return 1;
        }
        post_task(ThreadId::UI, Some(&mut ShortcutTask::new(command)))
    }
    fn address_key(f: &Textfield, key: i32, modifiers: u32, kind: KeyEventType) -> i32 {
        if !matches!(kind, KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN) {
            return 0;
        }
        if handle_shortcut(key, modifiers, kind, "shortcut-textfield") != 0 {
            return 1;
        }
        if ui(|s| s.close_busy()).unwrap_or(true) {
            return 1;
        }
        if key == 13 && modifiers & (MOD_SHIFT | MOD_CTRL | MOD_ALT | MOD_OTHER) == 0 {
            submit(&CefString::from(&f.text()).to_string());
            return 1;
        }
        0
    }
    fn browser_shortcut(
        id: u64,
        browser: &Browser,
        key: i32,
        modifiers: u32,
        kind: KeyEventType,
        route: &'static str,
    ) -> i32 {
        if ui(|s| {
            s.model.active_id() == id && s.browser_ids.get(&id) == Some(&browser.identifier())
        }) != Some(true)
        {
            trace_key_probe(key, modifiers, kind, "inactive-browser");
            return 0;
        }
        handle_shortcut(key, modifiers, kind, route)
    }
    // CEF 158 dispatches its portable InputHandler first. If unhandled it
    // calls the legacy KeyboardHandler, before handing input to the renderer.
    // Handle only exact chrome shortcuts; ordinary page keys stay with CEF.
    wrap_input_handler! {
        struct PageInput { id: u64 }
        impl InputHandler {
            fn on_pre_keyboard_event(&self, b: Option<&mut Browser>, e: Option<&KeyboardInputEvent>, _ctx: Option<&InputEventContext>, _is_shortcut: Option<&mut i32>) -> i32 {
                if let (Some(b),Some(e))=(b,e) {
                    browser_shortcut(self.id,b,e.windows_key_code,e.modifiers,e.type_,"shortcut-browser-portable")
                } else {0}
            }
        }
    }
    wrap_keyboard_handler! {
        struct PageKeyboard { id: u64 }
        impl KeyboardHandler {
            fn on_pre_key_event(&self, b: Option<&mut Browser>, e: Option<&KeyEvent>, _os: Option<&mut sys::XEvent>, _is_shortcut: Option<&mut i32>) -> i32 {
                if let (Some(b),Some(e))=(b,e) {
                    browser_shortcut(self.id,b,e.windows_key_code,e.modifiers,e.type_,"shortcut-browser-legacy")
                } else {0}
            }
        }
    }
    wrap_textfield_delegate! {

        struct AddressField {}
        impl ViewDelegate {
            fn preferred_size(&self, _unused0: Option<&mut View>) -> Size {
                Size {
                    width: 360,
                    height: 34,
                }
            }
            fn on_focus(&self, _view: Option<&mut View>) {
                event_trace("address-ready");
            }
            fn on_blur(&self, _view: Option<&mut View>) {
                event_trace("address-blur");
            }
            fn on_layout_changed(&self, view: Option<&mut View>, _bounds: Option<&Rect>) {
                if let Some(view)=view {
                    address_geometry(view);
                }
            }
        }
        impl TextfieldDelegate {
            fn on_keyboard_event(&self, f: Option<&mut Textfield>, e: Option<&KeyboardInputEvent>) -> i32 {
                if let (Some(f), Some(e)) = (f, e) {
                    address_key(f, e.windows_key_code, e.modifiers, e.type_)
                } else { 0 }
            }
            // CEF 158 exposes a new keyboard snapshot first, then legacy key
            // events when it was not handled. Keep that documented fallback.
            fn on_key_event(&self, f: Option<&mut Textfield>, e: Option<&KeyEvent>) -> i32 {
                if let (Some(f), Some(e)) = (f, e) {
                    address_key(f, e.windows_key_code, e.modifiers, e.type_)
                } else { 0 }
            }
        }
    }
    wrap_browser_view_delegate! {

        struct PageView { id: u64 }
        impl ViewDelegate {
            fn preferred_size(&self, _view: Option<&mut View>) -> Size {
                // In CEF Views a BrowserView with no preferred or parent size
                // can start at zero and fail to display until a later resize.
                // FillLayout still grows/shrinks this preferred starting size.
                Size { width: 800, height: 600 }
            }
            fn on_layout_changed(&self, view: Option<&mut View>, _bounds: Option<&Rect>) {
                if let Some(view)=view { page_geometry(view,self.id); }
            }
            fn on_focus(&self, view: Option<&mut View>) {
                event_trace("page-view-focus");
                if let Some(view)=view { page_geometry(view,self.id); }
            }
        }
        impl BrowserViewDelegate {
            fn browser_runtime_style(&self) -> RuntimeStyle {
                RuntimeStyle::ALLOY
            }
            fn on_browser_created(&self, view: Option<&mut BrowserView>, b: Option<&mut Browser>) {
                let Some(b) = b else { return };
                if let Some(view)=view {
                    // Set this after the actual native WebView was created;
                    // a pre-attach call alone can precede the WebView itself.
                    view.set_focusable(1);
                    view.set_prefer_accelerators(1);
                    page_geometry(&View::from(&*view),self.id);
                }
                event_trace("browser-created");
                if ui(|s| s.pending_addresses.contains_key(&self.id)) == Some(true) {
                    // Let CEF finish the native view and its initial load
                    // before replacing it with the user's pending address.
                    if post_task(ThreadId::UI, Some(&mut SubmitReady::new(self.id,b.identifier()))) == 0 {
                        ui(|s| { s.pending_addresses.remove(&self.id); });
                    }
                }
            }
        }
    }
    fn select(id: u64) {
        let Some((deck, pages, existing, url)) = ui(|s| {
            if s.close_busy() || !s.model.select(id) {
                return None;
            }
            Some((
                s.deck.clone()?,
                s.pages.values().cloned().collect::<Vec<_>>(),
                s.pages.get(&id).cloned(),
                s.model.active().url.clone(),
            ))
        })
        .flatten() else {
            return;
        };
        for p in pages {
            p.set_visible(0);
        }
        let page = existing.or_else(|| {
            let b = browser_view_create(
                Some(&mut PageClient::new(id)),
                Some(&cf(&themed_url(id, &url))),
                Some(&BrowserSettings::default()),
                None,
                None,
                Some(&mut PageView::new(id)),
            )?;
            b.set_focusable(1);
            b.set_prefer_accelerators(1);
            ui(|s| {
                s.pages.insert(id, b.clone());
            });
            deck.add_child_view(Some(&mut View::from(&b)));
            Some(b)
        });
        if let Some(b) = page {
            b.set_visible(1);
            deck.invalidate_layout();
            if let Some(window) = ui(|s| s.window.clone()).flatten() {
                window.layout();
            }
            deck.layout();
            page_geometry(&View::from(&b), id);
            b.request_focus();
        }
        chrome_labels();
        schedule_save();
    }
    wrap_display_handler! {

        struct DisplayPage {
            id: u64,
        }
        impl DisplayHandler {
            fn on_address_change(
                &self,
                browser: Option<&mut Browser>,
                f: Option<&mut Frame>,
                raw: Option<&CefString>,
            ) {
                if f.is_some_and(|f| f.is_main() != 0)
                    && let (Some(browser),Some(raw)) = (browser,raw)
                {
                    event_trace("main-frame-address");
                    let u = raw.to_string();
                    let changed = ui(|s| {
                        if s.browser_ids.get(&self.id)!=Some(&browser.identifier()){return (false,false);}
                        let logical=s.homes.get(&self.id).map_or(u.as_str(),|h|h.model_url(&u));
                        let changed = s.model.apply_source(self.id, logical);
                        (changed, self.id == s.model.active_id())
                    });
                    if let Some((true, active)) = changed {
                        schedule_save();
                        if active {
                            chrome_labels();
                        }
                    }
                }
            }
            fn on_title_change(&self, browser: Option<&mut Browser>, title: Option<&CefString>) {
                let Some(bid)=browser.map(|b|b.identifier()) else{return};
                event_trace("title-changed");
                let t = title.map(CefString::to_string).unwrap_or_default();
                ui(|s| {
                    if s.browser_ids.get(&self.id)==Some(&bid)
                        && let Some(tab) = s.model.tab_mut(self.id)
                        && tab.transient_address.is_none()
                    {
                        tab.title = t.chars().filter(|c| !c.is_control()).take(160).collect();
                    }
                });
                chrome_labels();
            }
        }
    }
    wrap_request_handler! {

        struct Requests {}
        impl RequestHandler {
            fn on_before_browse(
                &self,
                _unused3: Option<&mut Browser>,
                _unused4: Option<&mut Frame>,
                r: Option<&mut Request>,
                _unused5: i32,
                _unused6: i32,
            ) -> i32 {
                let allowed = r.is_some_and(|r| {
                    nav::is_allowed_engine_navigation_url(&CefString::from(&r.url()).to_string())
                });
                event_trace(if allowed { "navigation-allowed" } else { "navigation-denied" });
                (!allowed) as i32
            }
            fn resource_request_handler(
                &self,
                _unused7: Option<&mut Browser>,
                _unused8: Option<&mut Frame>,
                _unused9: Option<&mut Request>,
                navigation: i32,
                download: i32,
                _unused10: Option<&CefString>,
                _unused11: Option<&mut i32>,
            ) -> Option<ResourceRequestHandler> {
                Some(Resource::new(navigation, download))
            }
        }
    }
    wrap_resource_request_handler! {

        struct Resource {
            navigation: i32,
            download: i32,
        }
        impl ResourceRequestHandler {
            fn on_before_resource_load(
                &self,
                _unused12: Option<&mut Browser>,
                _unused13: Option<&mut Frame>,
                r: Option<&mut Request>,
                _unused14: Option<&mut Callback>,
            ) -> ReturnValue {
                let allowed = r.is_some_and(|r| {
                    let u = CefString::from(&r.url()).to_string();
                    self.download == 0
                        && if self.navigation != 0 {
                            nav::is_allowed_engine_navigation_url(&u)
                        } else {
                            nav::is_allowed_engine_resource_url(&u)
                        }
                });
                if allowed {
                    ReturnValue::CONTINUE
                } else {
                    ReturnValue::CANCEL
                }
            }
            fn on_protocol_execution(
                &self,
                _unused15: Option<&mut Browser>,
                _unused16: Option<&mut Frame>,
                _unused17: Option<&mut Request>,
                allow: Option<&mut i32>,
            ) {
                if let Some(allow) = allow {
                    *allow = 0;
                }
            }
        }
    }
    wrap_download_handler! {

        struct DownloadsOff {}
        impl DownloadHandler {
            fn can_download(
                &self,
                _unused18: Option<&mut Browser>,
                _unused19: Option<&CefString>,
                _unused20: Option<&CefString>,
            ) -> i32 {
                0
            }
            fn on_before_download(
                &self,
                _unused21: Option<&mut Browser>,
                _unused22: Option<&mut DownloadItem>,
                _unused23: Option<&CefString>,
                _unused24: Option<&mut BeforeDownloadCallback>,
            ) -> i32 {
                1
            }
        }
    }
    wrap_life_span_handler! {

        struct PageLife {
            id: u64,
        }
        impl LifeSpanHandler {
            fn on_after_created(&self, b: Option<&mut Browser>) {
                let Some(b) = b else { return };
                let bid = b.identifier();
                let deferred = ui(|s| {
                    s.live.insert(bid);
                    s.browser_ids.entry(self.id).or_insert(bid);
                    if s.close_intent == Some(TabClose::Waiting(self.id)) {
                        s.close_intent = Some(TabClose::Requested(self.id, bid));
                        true
                    } else {
                        false
                    }
                });
                if deferred == Some(true)
                    && let Some(h) = b.host()
                {
                    h.close_browser(0);
                }
            }
            fn do_close(&self, b: Option<&mut Browser>) -> i32 {
                let Some(b) = b else { return 0 };
                let bid = b.identifier();
                if ui(|s| s.close_intent == Some(TabClose::Approved(self.id, bid))) == Some(true) {
                    return 1;
                }
                let ours = ui(|s| accept_tab_close(&mut s.close_intent, self.id, bid));
                if ours != Some(true) {
                    return 0;
                }
                if post_task(ThreadId::UI, Some(&mut DetachTab::new(self.id, bid))) == 0 {
                    // DoClose is mandatory after CEF has accepted beforeunload.
                    // Never revert an approved browser to an interactive state.
                    DetachTab::new(self.id, bid).execute();
                }
                1
            }
            fn on_before_close(&self, b: Option<&mut Browser>) {
                let Some(b) = b else { return };
                let bid = b.identifier();
                let result = ui(|s| {
                    s.live.remove(&bid);
                    if s.browser_ids.get(&self.id)==Some(&bid){
                        s.browser_ids.remove(&self.id);
                        s.homes.remove(&self.id);
                        s.pending_addresses.remove(&self.id);
                    }
                    let next = if !s.destroyed {
                        finish_tab_close(&mut s.close_intent, &mut s.model, s.closing, self.id, bid)
                    } else {
                        None
                    };
                    let interrupted = !s.destroyed
                        && s.close_intent == Some(TabClose::Requested(self.id, bid));
                    let released = if interrupted {
                        let prompt = s.prompt.take();
                        let page = s.pages.remove(&self.id);
                        Some((prompt, page, s.deck.clone()))
                    } else {
                        None
                    };
                    (s.live.is_empty() && s.destroyed, next, released)
                });
                if let Some((last, next, released)) = result {
                    if let Some((prompt, page, deck)) = released {
                        drop(prompt);
                        if let (Some(deck), Some(page)) = (deck, page) {
                            deck.remove_child_view(Some(&mut View::from(&page)));
                        }
                        resume_after_cancel(self.id);
                    }
                    match next {
                        Some(Closed::Select(id)) => select(id),
                        Some(Closed::ContinueExit) => queue_exit_step(),
                        None => {}
                    }
                    if last {
                        quit_message_loop();
                    }
                }
            }
            fn on_before_popup(
                &self,
                _unused25: Option<&mut Browser>,
                _unused26: Option<&mut Frame>,
                _unused27: i32,
                _unused28: Option<&CefString>,
                _unused29: Option<&CefString>,
                _unused30: WindowOpenDisposition,
                _unused31: i32,
                _unused32: Option<&PopupFeatures>,
                _unused33: Option<&mut WindowInfo>,
                _unused34: Option<&mut Option<Client>>,
                _unused35: Option<&mut BrowserSettings>,
                _unused36: Option<&mut Option<DictionaryValue>>,
                _unused37: Option<&mut i32>,
            ) -> i32 {
                1
            }
        }
    }
    wrap_jsdialog_handler! {

        struct ConfirmClose {
            id: u64,
        }
        impl JsdialogHandler {
            fn on_before_unload_dialog(
                &self,
                browser: Option<&mut Browser>,
                _text: Option<&CefString>,
                reload: i32,
                callback: Option<&mut JsdialogCallback>,
            ) -> i32 {
                let (Some(b), Some(callback)) = (browser, callback) else {
                    return 0;
                };
                let bid = b.identifier();
                if reload != 0
                    || ui(|s| s.close_intent != Some(TabClose::Requested(self.id, bid))).unwrap_or(true)
                {
                    return 0;
                }
                if ui(|s| s.prompt.is_some()).unwrap_or(true) {
                    callback.cont(0, None);
                    return 1;
                }
                ui(|s| {
                    s.prompt = Some(PendingPrompt {
                        tab: self.id,
                        browser: bid,
                        callback: callback.clone(),
                    })
                });
                chrome_labels();
                1
            }
            fn on_reset_dialog_state(&self, browser: Option<&mut Browser>) {
                let Some(b) = browser else { return };
                let bid = b.identifier();
                let stale = ui(|s| {
                    if s.prompt
                        .as_ref()
                        .is_some_and(|p| p.tab == self.id && p.browser == bid)
                    {
                        s.prompt.take()
                    } else {
                        None
                    }
                })
                .flatten();
                if stale.is_some() {
                    drop(stale);
                    resume_after_cancel(self.id);
                }
            }
        }
    }
    wrap_client! {

        struct PageClient {
            id: u64,
        }
        impl Client {
            fn input_handler(&self) -> Option<InputHandler> {
                Some(PageInput::new(self.id))
            }
            fn keyboard_handler(&self) -> Option<KeyboardHandler> {
                Some(PageKeyboard::new(self.id))
            }
            fn jsdialog_handler(&self) -> Option<JsdialogHandler> {
                Some(ConfirmClose::new(self.id))
            }
            fn display_handler(&self) -> Option<DisplayHandler> {
                Some(DisplayPage::new(self.id))
            }
            fn life_span_handler(&self) -> Option<LifeSpanHandler> {
                Some(PageLife::new(self.id))
            }
            fn request_handler(&self) -> Option<RequestHandler> {
                Some(Requests::new())
            }
            fn download_handler(&self) -> Option<DownloadHandler> {
                Some(DownloadsOff::new())
            }
        }
    }
    // Diagnostic-only CEF renderer callback. There is deliberately no V8
    // extension, native function, IPC handler, URL, title, or page data.
    // The local numeric PID can be mapped to the host PID via NSpid in the
    // test, even when a Linux zygote child retains its parent's argv/name.
    wrap_render_process_handler! {
        struct RendererEvidence {}
        impl RenderProcessHandler {
            fn on_context_created(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, context: Option<&mut V8Context>) {
                if trace_enabled() && let (Some(browser),Some(frame),Some(_))=(browser,frame,context)
                    && frame.is_main()!=0
                {
                    eprintln!("preview-renderer-context pid={} browser={}",std::process::id(),browser.identifier());
                }
            }
        }
    }
    wrap_app! {
        struct RendererEvidenceApp {}
        impl App {
            fn render_process_handler(&self) -> Option<RenderProcessHandler> {
                Some(RendererEvidence::new())
            }
        }
    }
    wrap_app! {

        struct DesktopApp {}
        impl App {
            fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
                Some(Boot::new())
            }
        }
    }
    wrap_browser_process_handler! {

        struct Boot {}
        impl BrowserProcessHandler {
            fn on_context_initialized(&self) {
                if window_create_top_level(Some(&mut ShellWindow::new())).is_none() {
                    eprintln!("Could not create CEF Views window");
                    quit_message_loop();
                }
            }
        }
    }
    wrap_window_delegate! {

        struct ShellWindow {}
        impl ViewDelegate {
            fn preferred_size(&self, _unused38: Option<&mut View>) -> Size {
                Size {
                    width: 1050,
                    height: 710,
                }
            }
        }
        impl PanelDelegate {}
        impl WindowDelegate {
            fn window_runtime_style(&self) -> RuntimeStyle {
                RuntimeStyle::ALLOY
            }
            fn on_window_created(&self, w: Option<&mut Window>) {
                let Some(w) = w else { return };
                let (Some(bar), Some(tabs), Some(deck), Some(field)) = (
                    panel_create(Some(&mut ChromePanel::new())),
                    panel_create(Some(&mut ChromePanel::new())),
                    panel_create(None),
                    textfield_create(Some(&mut AddressField::new())),
                ) else {
                    w.close();
                    return;
                };
                let row = BoxLayoutSettings {
                    horizontal: 1,
                    between_child_spacing: 4,
                    minimum_cross_axis_size: 35,
                    ..Default::default()
                };
                let col = BoxLayoutSettings {
                    horizontal: 0,
                    // The generated default is START. A vertical root must
                    // stretch the row/tab/deck width to the actual client,
                    // rather than leave the BrowserView's preferred 800 DIP.
                    cross_axis_alignment: AxisAlignment::STRETCH,
                    ..Default::default()
                };
                let Some(root) = w.set_to_box_layout(Some(&col)) else {
                    w.close();
                    return;
                };
                let Some(nav) = bar.set_to_box_layout(Some(&row)) else {
                    w.close();
                    return;
                };
                tabs.set_to_box_layout(Some(&row));
                deck.set_to_fill_layout();
                for (name, cmd) in [
                    ("Назад", BACK),
                    ("Вперёд", NEXT),
                    ("Обновить", RELOAD),
                    ("Новая", NEW),
                    ("Закрыть", CLOSE),
                ] {
                    add_button(&bar, name.into(), cmd, 0);
                }
                let palette = theme();
                bar.set_background_color(argb(palette.toolbar().colorref()));
                tabs.set_background_color(argb(palette.toolbar().colorref()));
                field.set_focusable(1);
                field.set_placeholder_text(Some(&cf("Адрес или поиск (Ctrl+L)")));
                let mut address = View::from(&field);
                bar.add_child_view(Some(&mut address));
                nav.set_flex_for_view(Some(&mut address), 1);
                let mut content = View::from(&deck);
                w.add_child_view(Some(&mut View::from(&bar)));
                w.add_child_view(Some(&mut View::from(&tabs)));
                w.add_child_view(Some(&mut content));
                root.set_flex_for_view(Some(&mut content), 1);
                for (cmd, key, shift, ctrl, alt) in [
                    (ADDRESS, 76, 0, 1, 0),
                    (NEW, 84, 0, 1, 0),
                    (CLOSE, 87, 0, 1, 0),
                    (CYCLE, 9, 0, 1, 0),
                    (PREV_TAB, 9, 1, 1, 0),
                    (RELOAD, 82, 0, 1, 0),
                    (BACK, 37, 0, 0, 1),
                    (NEXT, 39, 0, 0, 1),
                    (EXIT, 81, 0, 1, 0),
                ] {
                    w.set_accelerator(cmd, key, shift, ctrl, alt, 1);
                }
                let id = ui(|s| {
                    s.window = Some(w.clone());
                    s.field = Some(field);
                    s.deck = Some(deck);
                    s.tabs = Some(tabs);
                    s.model.active_id()
                });
                if let Some(id) = id {
                    select(id)
                }
                w.show();
                w.activate();
                w.layout();
                if let Some(field) = ui(|s| s.field.clone()).flatten() {
                    address_geometry(&View::from(&field));
                }
                trace_active_page();
                event_trace("window-shown");
            }
            fn on_keyboard_event(&self, _window: Option<&mut Window>, e: Option<&KeyboardInputEvent>) -> i32 {
                if let Some(e)=e {
                    handle_shortcut(e.windows_key_code,e.modifiers,e.type_,"shortcut-window-portable")
                } else {0}
            }
            fn on_key_event(&self, _window: Option<&mut Window>, e: Option<&KeyEvent>) -> i32 {
                if let Some(e)=e {
                    handle_shortcut(e.windows_key_code,e.modifiers,e.type_,"shortcut-window-legacy")
                } else {0}
            }
            fn on_window_activation_changed(&self, window: Option<&mut Window>, active: i32) {
                event_trace(if active!=0 {"window-activated"} else {"window-deactivated"});
                if active!=0 && let Some(window)=window {
                    // Views may have been laid out before native activation.
                    window.layout();
                    if let Some(field)=ui(|s| s.field.clone()).flatten() {
                        address_geometry(&View::from(&field));
                    }
                    trace_active_page();
                }
            }
            fn on_accelerator(&self, _unused39: Option<&mut Window>, id: i32) -> i32 {
                event_trace("shortcut-window-accelerator");
                if id == ADDRESS {
                    event_trace("address-shortcut");
                }
                if id == GUARDED_ENTER {
                    // Plain Return is never an implicit answer, even if the
                    // field lost focus when the pending close disabled it.
                    return ui(|s| s.close_busy()).unwrap_or(true) as i32;
                }
                if matches!(id, STAY | LEAVE) && !ui(|s| s.prompt.is_some()).unwrap_or(false) {
                    return 0;
                }
                action(id);
                1
            }
            fn can_close(&self, _unused40: Option<&mut Window>) -> i32 {
                // A close request from CEF is not a multi-view preflight: once
                // DoClose approves a browser it must actually be torn down.
                // Keep the window alive until each selected view has completed
                // OnBeforeClose. One guard can cancel without leaving a second
                // browser artificially held in the ready-to-close state.
                match ui(|s| {
                    if s.close_intent.is_some() || s.prompt.is_some() {
                        return (false, false);
                    }
                    if s.pages.is_empty() && s.live.is_empty() {
                        s.closing = true;
                        return (true, false);
                    }
                    if s.closing {
                        return (false, false);
                    }
                    s.closing = true;
                    (false, true)
                }) {
                    Some((true, _)) => 1,
                    Some((false, true)) => {
                        chrome_labels();
                        queue_exit_step();
                        0
                    }
                    _ => 0,
                }
            }
            fn on_window_destroyed(&self, _unused41: Option<&mut Window>) {
                snapshot_save();
                let released = ui(|s| {
                    s.destroyed = true;
                    s.closing = true;
                    (
                        s.live.is_empty(),
                        std::mem::take(&mut s.pages),
                        s.window.take(),
                        s.field.take(),
                        s.deck.take(),
                        s.tabs.take(),
                    )
                });
                let last = released.as_ref().map(|r| r.0);
                drop(released); // release CEF refs outside the thread-local borrow
                if last == Some(true) {
                    quit_message_loop();
                }
            }
        }
    }
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    fn private_root(var: &str, fallback: &str) -> io::Result<PathBuf> {
        let base = std::env::var_os(var)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join(fallback))
            })
            .ok_or_else(|| io::Error::other("missing absolute XDG/HOME location"))?;
        private_directory(&base)
    }

    fn private_directory(base: &Path) -> io::Result<PathBuf> {
        let p = base.join("chrome-rust-preview");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&p)?;
        let m = fs::symlink_metadata(&p)?;
        if !m.is_dir() || m.uid() != unsafe { geteuid() } || m.mode() & 0o077 != 0 {
            return Err(io::Error::other(
                "preview data/cache must be private and user-owned",
            ));
        }
        Ok(p)
    }
    fn model_lock(dir: &Path) -> io::Result<File> {
        let f = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(dir.join("session.lock"))?;
        f.try_lock()
            .map_err(|_| io::Error::other("preview profile already in use"))?;
        Ok(f)
    }

    pub fn run() -> Result<i32, Box<dyn std::error::Error>> {
        if unsafe { geteuid() } == 0 {
            return Err("run this sandboxed preview as a normal user".into());
        }
        let argv = args::Args::new();
        let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
        // Production subprocess startup stays unchanged. Only the explicit
        // isolated smoke trace installs this no-bridge identity observer.
        let code = {
            let mut observer = trace_enabled().then(RendererEvidenceApp::new);
            execute_process(
                Some(argv.as_main_args()),
                observer.as_mut(),
                std::ptr::null_mut(),
            )
        };
        if code >= 0 {
            return Ok(code);
        }
        // No browser switches or arbitrary renderer debugging endpoints are exposed.
        if std::env::args_os().count() != 1 {
            return Err("the Linux preview accepts no command-line options".into());
        }
        let profile = private_root("XDG_DATA_HOME", ".local/share")?;
        let cache = private_root("XDG_CACHE_HOME", ".cache")?;
        let lock = model_lock(&profile)?;
        let model = Model::load(&profile);
        let path = cache.to_str().ok_or("cache path is not UTF-8")?;
        let settings = Settings {
            no_sandbox: 0,
            command_line_args_disabled: 1,
            root_cache_path: cf(path),
            cache_path: cf(path),
            persist_session_cookies: 0,
            ..Default::default()
        };
        let writer = Writer::new(profile)?;
        UI.with(|ui| {
            *ui.borrow_mut() = Some(Desktop {
                model,
                writer,
                save_scheduled: false,
                close_intent: None,
                prompt: None,
                _lock: lock,
                window: None,
                field: None,
                deck: None,
                tabs: None,
                pages: HashMap::new(),
                live: HashSet::new(),
                browser_ids: HashMap::new(),
                homes: HashMap::new(),
                pending_addresses: HashMap::new(),
                guard_keys: false,
                closing: false,
                destroyed: false,
            })
        });
        let mut app = DesktopApp::new();
        if initialize(
            Some(argv.as_main_args()),
            Some(&settings),
            Some(&mut app),
            std::ptr::null_mut(),
        ) == 0
        {
            UI.with(|s| s.take());
            return Ok(get_exit_code());
        }
        run_message_loop();
        UI.with(|s| s.take());
        drop(app);
        shutdown();
        Ok(0)
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{
            os::unix::fs::PermissionsExt,
            time::{SystemTime, UNIX_EPOCH},
        };
        #[test]
        fn exact_shortcuts_do_not_steal_normal_page_input() {
            let raw = KeyEventType::RAWKEYDOWN;
            assert_eq!(shortcut(76, MOD_CTRL, raw, false), Some(ADDRESS));
            assert_eq!(shortcut(76, 0, raw, false), None);
            assert_eq!(shortcut(76, MOD_CTRL | MOD_ALT, raw, false), None);
            assert_eq!(shortcut(76, MOD_CTRL | MOD_OTHER, raw, false), None);
            assert_eq!(shortcut(76, MOD_CTRL, KeyEventType::KEYUP, false), None);
            assert_eq!(
                shortcut(9, MOD_CTRL | MOD_SHIFT, raw, false),
                Some(PREV_TAB)
            );
            assert_eq!(shortcut(65, MOD_CTRL, raw, false), None);
            assert_eq!(shortcut(13, 0, raw, false), None);
            assert_eq!(shortcut(13, 0, raw, true), Some(GUARDED_ENTER));
            assert_eq!(shortcut(13, MOD_CTRL, raw, true), Some(LEAVE));
            assert_eq!(shortcut(27, 0, raw, true), Some(STAY));
        }
        #[test]
        fn tab_close_requires_approved_matching_browser_and_keeps_other_tabs() {
            let mut model = Model::default();
            let keep = model.active_id();
            let tab = model.new_tab("https://example.test/two");
            let mut intent = Some(TabClose::Requested(tab, 51));
            assert!(!accept_tab_close(&mut intent, tab, 50));
            assert_eq!(
                finish_tab_close(&mut intent, &mut model, false, tab, 51),
                None
            );
            intent = None; // user chose Stay
            assert!(!accept_tab_close(&mut intent, tab, 51));
            assert_eq!(model.tabs.len(), 2);
            intent = Some(TabClose::Requested(tab, 51));
            assert!(accept_tab_close(&mut intent, tab, 51));
            assert_eq!(
                finish_tab_close(&mut intent, &mut model, false, keep, 51),
                None
            );
            assert_eq!(
                finish_tab_close(&mut intent, &mut model, false, tab, 51),
                Some(Closed::Select(keep))
            );
            assert_eq!(
                finish_tab_close(&mut intent, &mut model, false, tab, 51),
                None
            );
            assert_eq!(model.tabs.len(), 1);
            assert_eq!(model.active_id(), keep);
        }
        #[test]
        fn exit_retires_one_view_at_a_time_without_removing_session_entries() {
            let mut model = Model::default();
            let first = model.active_id();
            let active = model.new_tab("https://example.test/guard");
            let mut live = HashSet::from([active, first]);
            assert_eq!(next_exit_tab(&model, |id| live.contains(&id)), Some(active));
            let mut intent = Some(TabClose::Requested(active, 42));
            assert!(!accept_tab_close(&mut intent, first, 41));
            // Cancel before DoClose: neither browser was committed.
            intent = None;
            assert_eq!(live.len(), 2);
            assert!(!accept_tab_close(&mut intent, active, 42));
            intent = Some(TabClose::Requested(active, 42));
            assert!(accept_tab_close(&mut intent, active, 42));
            assert_eq!(
                finish_tab_close(&mut intent, &mut model, true, first, 41),
                None
            );
            assert_eq!(
                finish_tab_close(&mut intent, &mut model, true, active, 42),
                Some(Closed::ContinueExit)
            );
            live.remove(&active);
            assert_eq!(next_exit_tab(&model, |id| live.contains(&id)), Some(first));
            assert_eq!(model.active_id(), active);
            assert_eq!(model.tabs.len(), 2);
            intent = Some(TabClose::Requested(first, 41));
            assert!(accept_tab_close(&mut intent, first, 41));
            assert_eq!(
                finish_tab_close(&mut intent, &mut model, true, first, 41),
                Some(Closed::ContinueExit)
            );
            live.remove(&first);
            assert_eq!(next_exit_tab(&model, |id| live.contains(&id)), None);
            assert_eq!(model.tabs.len(), 2);
        }
        #[test]
        fn latest_background_snapshot_is_flushed_on_clean_shutdown() {
            let base = std::env::temp_dir().join(format!(
                "chrome-rust-writer-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let profile = private_directory(&base).unwrap();
            let writer = Writer::new(profile.clone()).unwrap();
            let mut model = Model::default();
            for n in 0..24 {
                model.new_tab(format!("https://example.test/{n}"));
                writer.submit(&model);
            }
            model.close(model.active_id());
            writer.submit(&model);
            drop(writer);
            let restored = Model::load(&profile);
            assert_eq!(restored.tabs.len(), 24);
            assert_eq!(restored.active().url, "https://example.test/22");
            fs::remove_dir_all(base).unwrap();
        }
        #[test]
        fn private_profile_permissions_and_exclusive_lock() {
            let name = format!(
                "chrome-rust-preview-fixture-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            );
            let base = std::env::temp_dir().join(name);
            let dir = private_directory(&base).unwrap();
            assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o077, 0);
            let guard = model_lock(&dir).unwrap();
            assert!(model_lock(&dir).is_err());
            drop(guard);
            drop(model_lock(&dir).unwrap());
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(private_directory(&base).is_err());
            fs::remove_dir_all(base).unwrap();
        }
    }
}
