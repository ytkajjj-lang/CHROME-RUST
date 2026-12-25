//! Native CEF Views sidebar for Linux: local bookmarks, search/appearance,
//! consented history, and their accessible, bounded controls.
use super::*;

wrap_view_delegate! {
    pub(super) struct SideScroll {}
    impl ViewDelegate {
        fn preferred_size(&self,_view:Option<&mut View>)->Size{
            Size{width:SIDEBAR_WIDTH,height:440}
        }
        fn on_theme_changed(&self,view:Option<&mut View>){
            if let Some(view)=view{
                view.set_background_color(argb(theme().toolbar().colorref()));
            }
        }
    }
}
fn short_label(raw: &str, count: usize) -> String {
    let mut chars = raw.chars();
    let mut s = chars.by_ref().take(count).collect::<String>();
    if chars.next().is_some() {
        s.push('…')
    }
    s
}
pub(super) fn side_notice(message: &str) {
    let label = ui(|s| {
        s.side_notice = message.to_owned();
        s.status_label.clone()
    })
    .flatten();
    if let Some(label) = label {
        label.set_text(Some(&cf(&short_label(message, 42))));
        label.set_tooltip_text(Some(&cf(message)));
        label.set_accessible_name(Some(&cf(message)));
    }
}
pub(super) fn update_sidebar_visibility() {
    let state = ui(|s| {
        (
            s.sidebar.clone(),
            s.window.clone(),
            !s.close_busy()
                && s.side_mode != SidePanel::None
                && s.side_mode != SidePanel::Downloads,
        )
    });
    if let Some((Some(scroll), window, visible)) = state
        && (scroll.is_visible() != 0) != visible
    {
        scroll.set_visible(visible as i32);
        if let Some(window) = window {
            window.invalidate_layout();
            window.layout();
        }
    }
}
pub(super) fn switch_sidebar(mode: SidePanel) {
    ui(|s| {
        s.side_mode = if s.side_mode == mode {
            SidePanel::None
        } else {
            mode
        };
        s.side_page = 0;
        s.side_notice.clear();
    });
    render_sidebar();
}
fn side_row(parent: &Panel) -> Option<(Panel, BoxLayout)> {
    let row = panel_create(Some(&mut ChromePanel::new()))?;
    let layout = row.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 1,
        between_child_spacing: 4,
        cross_axis_alignment: AxisAlignment::STRETCH,
        minimum_cross_axis_size: 34,
        ..Default::default()
    }))?;
    parent.add_child_view(Some(&mut View::from(&row)));
    Some((row, layout))
}
fn pair(parent: &Panel, a: (&str, i32), b: (&str, i32), enable_a: bool, enable_b: bool) {
    if let Some((row, layout)) = side_row(parent) {
        for ((label, action), enabled) in [(a, enable_a), (b, enable_b)] {
            if let Some(button) = make_button(&row, label.into(), action, 0, None) {
                button.set_enabled(enabled as i32);
                layout.set_flex_for_view(Some(&mut View::from(&button)), 1);
            }
        }
    }
}
fn side_text(parent: &Panel, text: &str) {
    add_button(parent, short_label(text, 44), LABEL, 0);
}
#[derive(Clone)]
struct SideItem {
    url: String,
    title: String,
}
struct SideSnapshot {
    scroll: ScrollView,
    mode: SidePanel,
    section: SettingsSection,
    provider: SearchProvider,
    palette: ThemePalette,
    marked: bool,
    bookmarkable: bool,
    history_enabled: bool,
    history_pending: bool,
    items: Vec<SideItem>,
    page: usize,
    pages: usize,
    notice: String,
}
pub(super) fn page_count(len: usize) -> usize {
    len.div_ceil(LIST_PAGE).max(1)
}
pub(super) fn render_sidebar() {
    let old = ui(|s| {
        (
            s.custom_field.take(),
            s.status_label.take(),
            std::mem::take(&mut s.side_trace_controls),
            s.sidebar.clone(),
            s.side_mode == SidePanel::None || s.close_busy(),
        )
    });
    let Some((old_field, old_status, old_trace, Some(scroll), hidden)) = old else {
        return;
    };
    drop((old_field, old_status, old_trace));
    if hidden {
        event_trace("sidebar-closed");
        update_sidebar_visibility();
        return;
    }
    let Some(snap) = ui(|s| {
        let len = match s.side_mode {
            SidePanel::Bookmarks => s.model.bookmarks.len(),
            SidePanel::History => s.model.history().len(),
            _ => 0,
        };
        let pages = page_count(len);
        s.side_page = s.side_page.min(pages - 1);
        let start = s.side_page * LIST_PAGE;
        let items = match s.side_mode {
            SidePanel::Bookmarks => s
                .model
                .bookmarks
                .iter()
                .skip(start)
                .take(LIST_PAGE)
                .map(|b| SideItem {
                    url: b.url.clone(),
                    title: b.title.clone(),
                })
                .collect(),
            SidePanel::History => s
                .model
                .history()
                .iter()
                .skip(start)
                .take(LIST_PAGE)
                .map(|b| SideItem {
                    url: b.url.clone(),
                    title: b.title.clone(),
                })
                .collect(),
            _ => Vec::new(),
        };
        let active = s.model.active();
        SideSnapshot {
            scroll: scroll.clone(),
            mode: s.side_mode,
            section: s.settings_section,
            provider: s.model.prefs.search_provider.clone(),
            palette: s.model.prefs.theme,
            marked: active.transient_address.is_none() && s.model.is_bookmarked(&active.url),
            bookmarkable: active.transient_address.is_none() && nav::host_of(&active.url).is_some(),
            history_enabled: s.model.prefs.history_enabled,
            history_pending: s.history_pending.is_some(),
            items,
            page: s.side_page,
            pages,
            notice: s.side_notice.clone(),
        }
    }) else {
        return;
    };
    let Some(panel) = panel_create(Some(&mut ChromePanel::new())) else {
        return;
    };
    panel.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 0,
        cross_axis_alignment: AxisAlignment::STRETCH,
        between_child_spacing: 4,
        inside_border_horizontal_spacing: 4,
        inside_border_vertical_spacing: 4,
        ..Default::default()
    }));
    event_trace("sidebar-reset");
    pair(
        &panel,
        ("Закладки", SIDE_BOOKMARKS),
        ("История", SIDE_HISTORY),
        true,
        true,
    );
    pair(
        &panel,
        ("Настройки", SIDE_SETTINGS),
        ("Закрыть панель", SIDE_CLOSE),
        true,
        true,
    );
    match snap.mode {
        SidePanel::Bookmarks => {
            side_text(&panel, "Закладки · сохранены в этом профиле");
            if let Some(button) = make_button(
                &panel,
                if snap.marked {
                    "Удалить текущую (Ctrl+D)"
                } else {
                    "Добавить текущую (Ctrl+D)"
                }
                .into(),
                BOOKMARK_TOGGLE,
                0,
                None,
            ) {
                button.set_enabled(snap.bookmarkable as i32);
            }
        }
        SidePanel::History => {
            side_text(&panel, "История · локальная, по согласию");
            side_text(&panel, "Без параметров запроса и фрагментов");
            pair(
                &panel,
                (
                    if snap.history_enabled {
                        "Отключить и удалить"
                    } else {
                        "Включить историю"
                    },
                    HISTORY_TOGGLE,
                ),
                ("Очистить", HISTORY_CLEAR),
                !snap.history_pending,
                !snap.history_pending,
            );
        }
        SidePanel::Settings => {
            pair(
                &panel,
                ("Поиск", SETTINGS_SEARCH),
                ("Оформление", SETTINGS_THEME),
                true,
                true,
            );
            match snap.section {
                SettingsSection::Search => {
                    side_text(&panel, &format!("Поисковик: {}", snap.provider.host()));
                    for (provider, label, cmd) in [
                        (SearchProvider::Yandex, "Яндекс", SEARCH_YANDEX),
                        (SearchProvider::Google, "Google", SEARCH_GOOGLE),
                        (SearchProvider::DuckDuckGo, "DuckDuckGo", SEARCH_DDG),
                    ] {
                        add_button(
                            &panel,
                            if snap.provider == provider {
                                format!("● {label}")
                            } else {
                                label.into()
                            },
                            cmd,
                            0,
                        );
                    }
                    side_text(&panel, "Свой HTTPS-адрес с {query}");
                    if let Some(field) = textfield_create(Some(&mut CustomField::new())) {
                        field.set_focusable(1);
                        field.set_accessible_name(Some(&cf("Шаблон пользовательского поиска")));
                        field.set_placeholder_text(Some(&cf("https://example.org/?q={query}")));
                        if matches!(snap.provider, SearchProvider::Custom(_)) {
                            field.set_text(Some(&cf(snap.provider.template())));
                        }
                        panel.add_child_view(Some(&mut View::from(&field)));
                        ui(|s| s.custom_field = Some(field));
                    }
                    add_button(&panel, "Применить свой поиск".into(), SEARCH_CUSTOM, 0);
                    side_text(&panel, "Смена поисковика не отправляет запрос");
                }
                SettingsSection::Theme => {
                    side_text(
                        &panel,
                        if snap.palette == ThemePalette::light() {
                            "Текущая тема: светлая"
                        } else if snap.palette == ThemePalette::default() {
                            "Текущая тема: тёмная"
                        } else {
                            "Текущая тема: пользовательская"
                        },
                    );
                    pair(
                        &panel,
                        ("Тёмная", THEME_DARK),
                        ("Светлая", THEME_LIGHT),
                        true,
                        true,
                    );
                    side_text(&panel, "Непрозрачные общие палитры");
                }
            }
        }
        _ => {}
    }
    if matches!(snap.mode, SidePanel::Bookmarks | SidePanel::History) {
        if snap.items.is_empty() {
            side_text(
                &panel,
                if snap.mode == SidePanel::Bookmarks {
                    "Закладок пока нет"
                } else {
                    "История пуста"
                },
            );
        }
        for (index, item) in snap.items.iter().enumerate() {
            let id = (snap.page * LIST_PAGE + index + 1) as u64;
            let label = short_label(
                if item.title.trim().is_empty() {
                    &item.url
                } else {
                    &item.title
                },
                26,
            );
            if snap.mode == SidePanel::Bookmarks {
                if let Some((row, layout)) = side_row(&panel) {
                    if let Some(button) =
                        make_button(&row, label, BOOKMARK_OPEN, id, Some(item.url.clone()))
                    {
                        button.set_maximum_size(Some(&Size {
                            width: 236,
                            height: 32,
                        }));
                        layout.set_flex_for_view(Some(&mut View::from(&button)), 1);
                    }
                    let _ = make_button(
                        &row,
                        "Удалить".into(),
                        BOOKMARK_REMOVE,
                        id,
                        Some(item.url.clone()),
                    );
                }
            } else {
                let _ = make_button(&panel, label, HISTORY_OPEN, id, Some(item.url.clone()));
            }
        }
        pair(
            &panel,
            ("◀ Назад", SIDE_PREV),
            ("Далее ▶", SIDE_NEXT),
            snap.page > 0,
            snap.page + 1 < snap.pages,
        );
        side_text(
            &panel,
            &format!("Страница {} / {}", snap.page + 1, snap.pages),
        );
    }
    if let Some(label) = make_button(&panel, short_label(&snap.notice, 42), LABEL, 0, None) {
        label.set_tooltip_text(Some(&cf(&snap.notice)));
        label.set_accessible_name(Some(&cf(&snap.notice)));
        ui(|s| s.status_label = Some(label));
    }
    // ScrollView content must have an explicit size. Bounded pages keep
    // controls finite, and a short native window scrolls rather than
    // hiding the privacy confirmation or custom template field.
    let rows = panel.child_view_count().min(32) as i32;
    let height = (rows * 38 + 8).max(320);
    panel.set_size(Some(&Size {
        width: SIDEBAR_CONTENT_WIDTH,
        height,
    }));
    snap.scroll.set_content_view(Some(&mut View::from(&panel)));
    panel.layout();
    update_sidebar_visibility();
    if let Some(window) = ui(|s| s.window.clone()).flatten() {
        window.invalidate_layout();
        window.layout();
    }
    if trace_enabled()
        && let Some((controls, field)) =
            ui(|s| (s.side_trace_controls.clone(), s.custom_field.clone()))
    {
        for (id, arg, button) in controls {
            sidebar_geometry(&View::from(&button), id, arg);
        }
        if let Some(field) = field {
            sidebar_geometry(&View::from(&field), CUSTOM_INPUT, 0);
        }
    }
    event_trace("sidebar-rendered");
}
pub(super) fn refresh_bookmark_panel() {
    if ui(|s| s.side_mode == SidePanel::Bookmarks && !s.close_busy()) == Some(true) {
        render_sidebar();
    }
}
pub(super) fn refresh_history_panel() {
    if ui(|s| s.side_mode == SidePanel::History && !s.close_busy()) == Some(true) {
        render_sidebar();
    }
}
pub(super) fn bookmark_current() {
    let change = ui(|s| {
        s.side_mode = SidePanel::Bookmarks;
        s.side_page = 0;
        let tab = s.model.active();
        if tab.transient_address.is_some() {
            return BookmarkChange::InvalidAddress;
        }
        let (url, title) = (tab.url.clone(), tab.title.clone());
        s.model.bookmark_change(&url, &title)
    });
    match change {
        Some(BookmarkChange::Added) => {
            event_trace("bookmark-added");
            save_user_action("Закладка добавлена");
        }
        Some(BookmarkChange::Removed) => {
            event_trace("bookmark-removed");
            save_user_action("Закладка удалена");
        }
        Some(BookmarkChange::AtCapacity) => side_notice("Лимит закладок достигнут"),
        _ => side_notice("Этот адрес нельзя сохранить"),
    }
    render_sidebar();
}
pub(super) fn side_entry_action(action: i32, target: &str) {
    if ui(|s| s.close_busy()).unwrap_or(true) {
        return;
    }
    let valid = ui(|s| match action {
        BOOKMARK_OPEN | BOOKMARK_REMOVE => {
            s.side_mode == SidePanel::Bookmarks && s.model.bookmarks.iter().any(|b| b.url == target)
        }
        HISTORY_OPEN => {
            s.side_mode == SidePanel::History && s.model.history().iter().any(|b| b.url == target)
        }
        _ => false,
    }) == Some(true);
    if !valid || !nav::is_allowed_navigation_url(target) || target == BLANK_URL {
        return;
    }
    if action == BOOKMARK_REMOVE {
        if ui(|s| s.model.bookmark_change(target, "")) == Some(BookmarkChange::Removed) {
            event_trace("bookmark-removed");
            save_user_action("Закладка удалена");
            render_sidebar();
        }
    } else {
        navigate_url(target.to_owned());
        event_trace(if action == HISTORY_OPEN {
            "history-opened"
        } else {
            "bookmark-opened"
        });
    }
}
fn refresh_active_home() {
    let home = ui(|s| {
        let tab = s.model.active();
        (tab.url == BLANK_URL && tab.transient_address.is_none()).then_some(tab.id)
    })
    .flatten();
    if let Some(id) = home
        && let Some(b) = active_page()
        && let Some(frame) = b.main_frame()
    {
        ui(|s| {
            if let Some(proof) = s.commits.get_mut(&id) {
                proof.reset_for_transition();
            }
        });
        frame.load_url(Some(&cf(&themed_url(id, BLANK_URL))));
    }
}
pub(super) fn set_search(provider: SearchProvider) {
    let changed = ui(|s| {
        if s.model.prefs.search_provider == provider {
            false
        } else {
            s.model.prefs.search_provider = provider;
            true
        }
    }) == Some(true);
    if changed {
        event_trace("search-provider-changed");
        save_user_action("Поисковик выбран");
        refresh_active_home();
    } else {
        side_notice("Поисковик уже выбран");
    }
    render_sidebar();
}
pub(super) fn apply_custom_search() {
    let field = ui(|s| s.custom_field.clone()).flatten();
    let Some(field) = field else { return };
    let raw = CefString::from(&field.text()).to_string();
    match SearchProvider::custom(&raw) {
        Ok(provider) => set_search(provider),
        Err(_) => {
            side_notice("Нужен HTTPS-шаблон с одним {query}");
            event_trace("search-template-rejected");
        }
    }
}
pub(super) fn set_theme(light: bool) {
    let palette = if light {
        ThemePalette::light()
    } else {
        ThemePalette::default()
    };
    if ui(|s| {
        if s.model.prefs.theme == palette {
            false
        } else {
            s.model.prefs.theme = palette;
            true
        }
    }) == Some(true)
    {
        event_trace("theme-preset-changed");
        save_user_action(if light {
            "Светлая тема"
        } else {
            "Тёмная тема"
        });
        if let Some(window) = ui(|s| s.window.clone()).flatten() {
            window.theme_changed();
        }
        refresh_active_home();
    }
    render_sidebar();
}
pub(super) fn history_write(action: HistoryWrite) {
    let started = ui(|s| {
        if s.history_pending.is_some() {
            return false;
        }
        match action {
            HistoryWrite::Enable => {
                s.model.set_history_enabled(true);
            }
            HistoryWrite::Disable => {
                s.model.set_history_enabled(false);
            }
            HistoryWrite::Clear => {
                s.model.clear_history();
            }
        }
        match s.writer.submit_privacy(&s.model) {
            Ok((serial, rx)) => {
                s.save_latest = serial;
                s.save_notice = None;
                s.history_pending = Some(PendingHistoryWrite { action, result: rx });
                true
            }
            Err(_) => {
                if action == HistoryWrite::Enable {
                    s.model.set_history_enabled(false);
                }
                s.save_warning = true;
                false
            }
        }
    }) == Some(true);
    if started {
        side_notice("История · запись приватности…");
        event_trace("history-write-requested");
        queue_save_poll();
        if post_delayed_task(ThreadId::UI, Some(&mut PollHistory::new()), 120) == 0 {
            side_notice("Не удалось подтвердить запись истории");
        }
    } else {
        side_notice("Не удалось подтвердить запись истории");
    }
    refresh_history_panel();
}
wrap_task! {
    struct PollHistory {}
    impl Task {
        fn execute(&self){
            let outcome=ui(|s|{
                let pending=s.history_pending.as_ref()?;
                let ok=match pending.result.try_recv(){
                    Ok(r)=>r.is_ok(),
                    Err(std::sync::mpsc::TryRecvError::Disconnected)=>false,
                    Err(std::sync::mpsc::TryRecvError::Empty)=>return None,
                };
                let action=s.history_pending.take()?.action;
                Some((action,ok))
            }).flatten();
            if let Some((action,ok))=outcome{
                if ok {
                    let (notice,event)=match action {
                        HistoryWrite::Enable=>("История включена · сохранено","history-enable-ack"),
                        HistoryWrite::Disable=>("История выключена · удалена","history-disable-ack"),
                        HistoryWrite::Clear=>("История очищена · сохранено","history-clear-ack"),
                    };
                    side_notice(notice);
                    event_trace(event);
                }else{
                    ui(|s| {
                        s.save_warning=true;
                        if action==HistoryWrite::Enable{
                            // Never start recording after an unconfirmed enable.
                            s.model.set_history_enabled(false);
                            s.save_latest=s.writer.submit(&s.model);
                        }
                    });
                    side_notice("История не записана. Повторите.");
                    event_trace("history-save-failed");
                    chrome_labels();
                    queue_save_poll();
                }
                refresh_history_panel();
            } else if ui(|s|s.history_pending.is_some()&&!s.destroyed)==Some(true){
                let _=post_delayed_task(ThreadId::UI,Some(&mut PollHistory::new()),120);
            }
        }
    }
}

wrap_textfield_delegate! {
    struct CustomField {}
    impl ViewDelegate {
        fn preferred_size(&self,_view:Option<&mut View>)->Size{
            Size{width:SIDEBAR_CONTENT_WIDTH-8,height:34}
        }
        fn on_layout_changed(&self,view:Option<&mut View>,_bounds:Option<&Rect>){
            if let Some(view)=view{sidebar_geometry(view,CUSTOM_INPUT,0);}
        }
    }
    impl TextfieldDelegate {
        fn on_keyboard_event(&self,_f:Option<&mut Textfield>,e:Option<&KeyboardInputEvent>)->i32{
            if let Some(e)=e{
                custom_key(e.windows_key_code,e.modifiers,e.type_)
            }else{0}
        }
        fn on_key_event(&self,_f:Option<&mut Textfield>,e:Option<&KeyEvent>)->i32{
            if let Some(e)=e{custom_key(e.windows_key_code,e.modifiers,e.type_)}else{0}
        }
    }
}
fn custom_key(key: i32, modifiers: u32, kind: KeyEventType) -> i32 {
    if !matches!(kind, KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN) {
        return 0;
    }
    if handle_shortcut(key, modifiers, kind, "shortcut-custom-field") != 0 {
        return 1;
    }
    if ui(|s| s.close_busy()).unwrap_or(true) {
        return 1;
    }
    if key == 13 && modifiers & (MOD_SHIFT | MOD_CTRL | MOD_ALT | MOD_OTHER) == 0 {
        // The search settings Enter only validates/applies a provider.
        // It can never submit input to the currently loaded page.
        return post_task(ThreadId::UI, Some(&mut ShortcutTask::new(SEARCH_CUSTOM)));
    }
    0
}
