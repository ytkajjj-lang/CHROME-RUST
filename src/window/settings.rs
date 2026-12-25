//! Native Settings: one panel, four real sections, and staged editable colors.
//! No renderer injection, network action on typing, or profile import here.
use super::*;
use crate::model::{Preferences, Rgb, SearchProvider, ThemeColors};

const BALANCED: &str =
    "Сбалансировано (по умолчанию): обычная работа браузера, без автоматической выгрузки вкладок.";
const GAMING: &str = "Игры: скрытые вкладки продолжают звук и активные загрузки.";
const LOW_MEMORY: &str =
    "Мало памяти: выберите ненужную вкладку и выгрузите вручную. Браузер спросит подтверждение.";
const ID_CATEGORY_UPDATES: usize = 48;
const ID_CATEGORY_SEARCH: usize = 49;
const ID_CATEGORY_APPEARANCE: usize = 50;
const ID_CATEGORY_PRIVACY: usize = 51;
const ID_SEARCH_HOST: usize = 52;
const ID_SEARCH_YANDEX: usize = 53;
const ID_SEARCH_GOOGLE: usize = 54;
const ID_SEARCH_DDG: usize = 55;
const ID_SEARCH_CUSTOM_LABEL: usize = 56;
const ID_SEARCH_CUSTOM: usize = 57;
const ID_SEARCH_APPLY: usize = 58;
const ID_SEARCH_HELP: usize = 59;
const ID_THEME_HELP: usize = 60;
const ID_THEME_DARK: usize = 61;
const ID_THEME_LIGHT: usize = 62;
const ID_THEME_PREVIEW: usize = 63;
const ID_THEME_APPLY: usize = 64;
const ID_THEME_CANCEL: usize = 65;
const ID_THEME_IMPORT: usize = 66;
const ID_THEME_EXPORT: usize = 67;
const COLOR_FIRST: usize = 68;
const ID_SECURITY_INFO: usize = 92;
const ID_SECURITY_PAGE: usize = 93;
const ID_SECURITY_COOKIES: usize = 94;
const ID_SECURITY_CACHE: usize = 95;
const ID_SECURITY_DEVTOOLS: usize = 96;
const ID_SECURITY_HELP: usize = 97;
const EM_LIMITTEXT: u32 = 0xc5;
const WS_BORDER: u32 = 0x0080_0000;
const COLOR_NAMES: [&str; 12] = [
    "Фон",
    "Панель",
    "Поле",
    "Наведение",
    "Нажатие",
    "Активное",
    "Текст",
    "Подписи",
    "Неактивное",
    "Акцент",
    "Граница",
    "Закрытие",
];

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SettingsSection {
    #[default]
    Updates,
    Search,
    Appearance,
    Privacy,
}
const CATEGORIES: [(usize, SettingsSection, &str); 4] = [
    (ID_CATEGORY_UPDATES, SettingsSection::Updates, "Обновления"),
    (ID_CATEGORY_SEARCH, SettingsSection::Search, "Поиск"),
    (
        ID_CATEGORY_APPEARANCE,
        SettingsSection::Appearance,
        "Оформление",
    ),
    (ID_CATEGORY_PRIVACY, SettingsSection::Privacy, "Защита"),
];

/// Native text height keyed by the exact text, available device pixels, DPI
/// and selected owned font; a hover/resize callback with unchanged geometry
/// never remeasures the row or allocates another HFONT.
pub(super) struct TextMeasurement {
    text: String,
    width: i32,
    dpi: u32,
    font: Handle,
    pixels: i32,
}
#[derive(Clone, Copy)]
enum Row {
    Button(usize),
    Text(usize, i32),
    Pair(usize, usize),
    Edit(usize),
    Color(usize, usize), // label, native edit
}
impl Row {
    fn ids(self) -> [Option<usize>; 2] {
        match self {
            Self::Button(id) | Self::Text(id, _) | Self::Edit(id) => [Some(id), None],
            Self::Pair(a, b) | Self::Color(a, b) => [Some(a), Some(b)],
        }
    }
}
const NAV_ROWS: [Row; 2] = [
    Row::Pair(ID_CATEGORY_UPDATES, ID_CATEGORY_SEARCH),
    Row::Pair(ID_CATEGORY_APPEARANCE, ID_CATEGORY_PRIVACY),
];
const THEME_ACTION_ROWS: [Row; 3] = [
    Row::Pair(ID_THEME_PREVIEW, ID_THEME_APPLY),
    Row::Button(ID_THEME_CANCEL),
    Row::Pair(ID_THEME_IMPORT, ID_THEME_EXPORT),
];
const UPDATE_ROWS: [Row; 12] = [
    Row::Text(ID_SETTINGS_UPDATES, 64),
    Row::Button(ID_SETTINGS_CHECK),
    Row::Button(ID_SETTINGS_AUTO),
    Row::Text(ID_SETTINGS_STATUS, 96),
    Row::Button(ID_SETTINGS_RELEASE),
    Row::Button(ID_SETTINGS_GPU),
    Row::Text(ID_SETTINGS_RESOURCES, 26),
    Row::Button(ID_UNLOAD),
    Row::Button(ID_FULL),
    Row::Text(ID_SETTINGS_BALANCED, 76),
    Row::Text(ID_SETTINGS_GAMING, 66),
    Row::Text(ID_SETTINGS_LOW_MEMORY, 86),
];
const SEARCH_ROWS: [Row; 7] = [
    Row::Text(ID_SEARCH_HOST, 70),
    Row::Pair(ID_SEARCH_YANDEX, ID_SEARCH_GOOGLE),
    Row::Button(ID_SEARCH_DDG),
    Row::Text(ID_SEARCH_CUSTOM_LABEL, 60),
    Row::Edit(ID_SEARCH_CUSTOM),
    Row::Button(ID_SEARCH_APPLY),
    Row::Text(ID_SEARCH_HELP, 112),
];
const PRIVACY_ROWS: [Row; 8] = [
    Row::Text(ID_SECURITY_INFO, 64),
    Row::Button(ID_ADBLOCK),
    Row::Button(ID_EXCEPTION),
    Row::Button(ID_SECURITY_PAGE),
    Row::Button(ID_SECURITY_COOKIES),
    Row::Button(ID_SECURITY_CACHE),
    Row::Button(ID_SECURITY_DEVTOOLS),
    Row::Text(ID_SECURITY_HELP, 100),
];
fn color_edit(index: usize) -> usize {
    COLOR_FIRST + index * 2 + 1
}
fn section_rows(section: SettingsSection) -> Vec<Row> {
    match section {
        SettingsSection::Updates => UPDATE_ROWS.to_vec(),
        SettingsSection::Search => SEARCH_ROWS.to_vec(),
        SettingsSection::Privacy => PRIVACY_ROWS.to_vec(),
        SettingsSection::Appearance => {
            let mut rows = vec![
                Row::Text(ID_THEME_HELP, 100),
                Row::Pair(ID_THEME_DARK, ID_THEME_LIGHT),
            ];
            rows.extend(
                (0..COLOR_NAMES.len()).map(|i| Row::Color(color_edit(i) - 1, color_edit(i))),
            );
            rows.extend(THEME_ACTION_ROWS);
            rows
        }
    }
}
fn settings_ids() -> impl Iterator<Item = usize> {
    [
        ID_SETTINGS_CHECK,
        ID_SETTINGS_AUTO,
        ID_SETTINGS_RELEASE,
        ID_SETTINGS_GPU,
        ID_SETTINGS_STATUS,
        ID_SETTINGS_BALANCED,
        ID_SETTINGS_UPDATES,
        ID_SETTINGS_LOW_MEMORY,
        ID_SETTINGS_RESOURCES,
        ID_SETTINGS_GAMING,
        ID_ADBLOCK,
        ID_EXCEPTION,
        ID_UNLOAD,
        ID_FULL,
    ]
    .into_iter()
    .chain(ID_CATEGORY_UPDATES..=ID_SECURITY_HELP)
}
pub(super) fn button_role(id: usize) -> Option<visual::Role> {
    use visual::Role;
    Some(match id {
        ID_CATEGORY_UPDATES..=ID_CATEGORY_PRIVACY => Role::PanelCategory,
        ID_SETTINGS_CHECK | ID_SEARCH_APPLY | ID_THEME_APPLY => Role::PanelPrimary,
        ID_THEME_DARK | ID_THEME_LIGHT | ID_THEME_PREVIEW | ID_THEME_CANCEL | ID_THEME_IMPORT
        | ID_THEME_EXPORT | ID_SEARCH_YANDEX | ID_SEARCH_GOOGLE => Role::PanelAction,
        ID_SETTINGS_AUTO
        | ID_SETTINGS_RELEASE
        | ID_SETTINGS_GPU
        | ID_SEARCH_DDG
        | ID_ADBLOCK
        | ID_EXCEPTION
        | ID_UNLOAD
        | ID_FULL
        | ID_SECURITY_PAGE..=ID_SECURITY_DEVTOOLS => Role::PanelLabel,
        _ => return None,
    })
}
pub(super) fn heading(id: usize) -> bool {
    matches!(
        id,
        ID_SETTINGS_UPDATES | ID_SETTINGS_RESOURCES | ID_SEARCH_HOST | ID_SEARCH_CUSTOM_LABEL
    )
}
pub(super) fn secondary_static(id: usize) -> bool {
    matches!(
        id,
        ID_SETTINGS_STATUS
            | ID_SETTINGS_BALANCED
            | ID_SETTINGS_GAMING
            | ID_SETTINGS_LOW_MEMORY
            | ID_SEARCH_HELP
            | ID_THEME_HELP
            | ID_SECURITY_INFO
            | ID_SECURITY_HELP
    )
}

impl State {
    fn settings_edit(&self, id: usize, cue: &str, limit: usize) -> Result<()> {
        let h = self.create(
            id,
            "EDIT",
            "",
            WS_TABSTOP | ES_AUTOHSCROLL | WS_BORDER,
            None,
        )?;
        unsafe {
            // Limits are deliberately higher than the validators' limits so
            // pasting an invalid 8-digit/alpha color cannot silently truncate
            // into a valid RGB value before the user applies it.
            SendMessageW(h, EM_LIMITTEXT, limit, 0);
            SendMessageW(h, EM_SETCUEBANNER, 0, wide(cue).as_ptr() as isize);
        }
        Ok(())
    }
    pub(super) fn init_settings(&self) -> Result<()> {
        for (id, caption, display, action) in [
            (
                ID_ADBLOCK,
                "Блокировка рекламы: выключена",
                "Блокировка рекламы: выкл.",
                Command::ToggleAdBlock,
            ),
            (
                ID_EXCEPTION,
                "Исключение для текущего сайта: выключено",
                "Исключение сайта: выкл.",
                Command::ToggleSiteException,
            ),
            (
                ID_UNLOAD,
                "Выгрузить активную вкладку",
                "Выгрузить активную вкладку…",
                Command::UnloadActive,
            ),
            (
                ID_FULL,
                "Полноэкранный режим (F11)",
                "Полноэкранный режим (F11)",
                Command::ToggleFullscreen,
            ),
            (
                ID_SETTINGS_CHECK,
                "Проверить новую beta браузера",
                "Проверить новую beta",
                Command::CheckUpdates,
            ),
            (
                ID_SETTINGS_AUTO,
                "Проверять новые версии браузера при запуске (без скачивания/установки): выключено",
                "Новая beta при запуске: выкл.",
                Command::ToggleAutoUpdateCheck,
            ),
            (
                ID_SETTINGS_RELEASE,
                "Открыть проверенный релиз",
                "Открыть проверенный релиз",
                Command::OpenUpdateRelease,
            ),
            (
                ID_SETTINGS_GPU,
                "Графика и видео (Ctrl+Shift+G)",
                "Графика и видео…",
                Command::ShowGpuStatus,
            ),
            (
                ID_SEARCH_YANDEX,
                "Яндекс (ya.ru)",
                "Яндекс",
                Command::SelectSearch(SearchProvider::Yandex),
            ),
            (
                ID_SEARCH_GOOGLE,
                "Google (www.google.com)",
                "Google",
                Command::SelectSearch(SearchProvider::Google),
            ),
            (
                ID_SEARCH_DDG,
                "DuckDuckGo (duckduckgo.com)",
                "DuckDuckGo",
                Command::SelectSearch(SearchProvider::DuckDuckGo),
            ),
            (
                ID_SEARCH_APPLY,
                "Применить свой поисковик (без запроса к сети)",
                "Применить шаблон",
                Command::ApplyCustomSearch,
            ),
            (
                ID_THEME_DARK,
                "Подготовить тёмную тему",
                "Тёмная",
                Command::ThemePreset(false),
            ),
            (
                ID_THEME_LIGHT,
                "Подготовить светлую тему",
                "Светлая",
                Command::ThemePreset(true),
            ),
            (
                ID_THEME_PREVIEW,
                "Временный предпросмотр темы",
                "Просмотр",
                Command::PreviewTheme,
            ),
            (
                ID_THEME_APPLY,
                "Применить и сохранить тему",
                "Применить",
                Command::ApplyTheme,
            ),
            (
                ID_THEME_CANCEL,
                "Отменить изменения и восстановить сохранённую тему",
                "Отмена",
                Command::CancelTheme,
            ),
            (
                ID_THEME_IMPORT,
                "Импортировать только цвета из файла темы",
                "Импорт темы",
                Command::ImportTheme,
            ),
            (
                ID_THEME_EXPORT,
                "Экспортировать только цвета в файл темы",
                "Экспорт темы",
                Command::ExportTheme,
            ),
            (
                ID_SECURITY_PAGE,
                "Показать информацию о защите текущей страницы",
                "Защита страницы…",
                Command::ShowPageSecurity,
            ),
            (
                ID_SECURITY_COOKIES,
                "Удалить файлы cookies этого браузера (с подтверждением)",
                "Удалить cookies…",
                Command::ClearCookies,
            ),
            (
                ID_SECURITY_CACHE,
                "Очистить HTTP-кэш этого браузера (с подтверждением)",
                "Очистить кэш…",
                Command::ClearHttpCache,
            ),
            (
                ID_SECURITY_DEVTOOLS,
                "Открыть средства разработчика текущей страницы",
                "Инструменты разработчика…",
                Command::OpenDevTools,
            ),
        ] {
            self.named_button(id, caption, display, Some(action))?;
        }
        for (id, _, caption) in CATEGORIES {
            self.named_button(id, caption, caption, None)?;
        }
        for (id, text) in [
            (ID_SETTINGS_UPDATES, "Обновление браузера Chrome-Rust"),
            (ID_SETTINGS_STATUS, "Проверка ещё не выполнялась"),
            (ID_SETTINGS_RESOURCES, "Ресурсы и вкладки"),
            (ID_SETTINGS_BALANCED, BALANCED),
            (ID_SETTINGS_GAMING, GAMING),
            (ID_SETTINGS_LOW_MEMORY, LOW_MEMORY),
            (ID_SEARCH_HOST, "Текущий поисковик: ya.ru"),
            (
                ID_SEARCH_HELP,
                "Только HTTPS. Один параметр со значением {query}. Без логина, пароля и локальных адресов. Набор текста не отправляет запрос.",
            ),
            (
                ID_THEME_HELP,
                "Цвета #RRGGBB, без прозрачности. Предпросмотр временный, применение сохраняет тему.",
            ),
            (
                ID_SECURITY_INFO,
                "Действия относятся к текущему браузеру и его профилю.",
            ),
            (
                ID_SECURITY_HELP,
                "Очистка требует подтверждения. Удаление cookies может завершить вход на сайтах. Кэш не удаляет закладки и историю.",
            ),
        ] {
            self.create(id, "STATIC", text, 0, None)?;
        }
        // Create labels immediately before their native edit controls. The
        // Win32 accessibility provider can associate the preceding static label.
        self.create(
            ID_SEARCH_CUSTOM_LABEL,
            "STATIC",
            "Свой шаблон поиска (HTTPS, {query})",
            0,
            None,
        )?;
        self.settings_edit(
            ID_SEARCH_CUSTOM,
            "https://example.org/search?q={query}",
            4096,
        )?;
        for (i, name) in COLOR_NAMES.into_iter().enumerate() {
            self.create(color_edit(i) - 1, "STATIC", name, 0, None)?;
            self.settings_edit(color_edit(i), "#RRGGBB", 16)?;
        }
        unsafe {
            EnableWindow(self.h(ID_SETTINGS_RELEASE), 0);
        }
        self.mark_category();
        Ok(())
    }
    fn mark_category(&self) {
        for (id, section, label) in CATEGORIES {
            let selected = self.settings_section.get() == section;
            let h = self.h(id);
            self.select_control(h, selected);
            set_text(
                h,
                &if selected {
                    format!("Раздел {label} (выбран)")
                } else {
                    format!("Раздел {label}")
                },
            );
        }
    }
    pub(super) fn settings_category_click(&self, id: usize) -> bool {
        let Some((_, section, _)) = CATEGORIES.iter().find(|&(key, _, _)| *key == id) else {
            return false;
        };
        if self.panel.get() != Panel::Settings {
            return false;
        }
        if self.settings_section.replace(*section) != *section {
            self.panel_offset.set(0);
            self.mark_category();
            self.relayout();
        }
        true
    }
    pub(super) fn settings_control(&self, h: Handle) -> bool {
        !h.is_null() && settings_ids().any(|id| self.h(id) == h)
    }
    pub(super) fn settings_is_edit(&self, h: Handle) -> bool {
        !h.is_null()
            && (h == self.h(ID_SEARCH_CUSTOM)
                || (0..COLOR_NAMES.len()).any(|i| h == self.h(color_edit(i))))
    }
    // Categories are pinned in ordinary windows. At unusually short/high-DPI
    // sizes they are part of the scrollable list so every row remains reachable.
    fn fixed_categories(&self, view: RECT) -> bool {
        view.bottom - view.top >= self.scale(216)
    }
    pub(super) fn settings_rows_top(&self) -> i32 {
        if self.fixed_categories(self.viewport()) {
            self.scale(48) + 2 * self.scale(36) + self.scale(8)
        } else {
            self.scale(48)
        }
    }
    fn fixed_theme_actions(&self, view: RECT) -> bool {
        self.settings_section.get() == SettingsSection::Appearance
            && view.bottom - view.top >= self.scale(376)
    }
    fn theme_footer_height(&self, view: RECT) -> i32 {
        if self.fixed_theme_actions(view) {
            2 * self.scale(36) + self.scale(40) + 2 * self.scale(8)
        } else {
            self.scale(8)
        }
    }
    pub(super) fn settings_scroll_room(&self) -> i32 {
        let view = self.viewport();
        (view.bottom - view.top - self.settings_rows_top() - self.theme_footer_height(view)).max(0)
    }
    fn scroll_rows(&self, view: RECT) -> Vec<Row> {
        let mut rows = Vec::new();
        if !self.fixed_categories(view) {
            rows.extend(NAV_ROWS);
        }
        rows.extend(section_rows(self.settings_section.get()));
        if self.fixed_theme_actions(view) {
            rows.truncate(rows.len() - THEME_ACTION_ROWS.len());
        }
        rows
    }
    pub(super) fn settings_scroll_handles(&self) -> Vec<Handle> {
        self.scroll_rows(self.viewport())
            .into_iter()
            .flat_map(Row::ids)
            .flatten()
            .map(|id| self.h(id))
            .collect()
    }
    pub(super) fn settings_handles(&self) -> Vec<Handle> {
        NAV_ROWS
            .into_iter()
            .chain(section_rows(self.settings_section.get()))
            .flat_map(Row::ids)
            .flatten()
            .map(|id| self.h(id))
            .collect()
    }
    pub(super) fn text_metrics(&self, id: usize, width: i32, max_dip: i32) -> i32 {
        use windows::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
        let text = get_text(self.h(id));
        let dpi = self.dpi.get();
        let font = self.font_for_control(id);
        if let Some(pixels) = self
            .settings_text_measures
            .borrow()
            .get(&id)
            .filter(|m| m.width == width && m.dpi == dpi && m.font == font && m.text == text)
            .map(|m| m.pixels)
        {
            return pixels;
        }
        let hwnd = HWND(self.hwnd.get());
        let mut pixels = 0;
        if width > 0 && !hwnd.0.is_null() {
            unsafe {
                let dc = GetDC(Some(hwnd));
                if !dc.0.is_null() {
                    let saved = SaveDC(dc.0);
                    if saved != 0 {
                        SelectObject(dc.0, font);
                        let mut rect = RECT {
                            left: 0,
                            top: 0,
                            right: width,
                            bottom: 0,
                        };
                        let mut wide_text = wide(&text);
                        // Same native body/heading font and wrapping flags as
                        // the static text control, not a char-count guess.
                        pixels = DrawTextW(
                            dc.0,
                            wide_text.as_mut_ptr(),
                            -1,
                            &mut rect,
                            0x400 | 0x10 | 0x800,
                        );
                        RestoreDC(dc.0, saved);
                    }
                    ReleaseDC(Some(hwnd), dc);
                }
            }
        }
        if pixels <= 0 {
            pixels = self.scale(layout::wrapped_text_dip(&text, width, dpi, max_dip));
        }
        self.settings_text_measures.borrow_mut().insert(
            id,
            TextMeasurement {
                text,
                width,
                dpi,
                font,
                pixels,
            },
        );
        pixels
    }
    pub(super) fn settings_secondary_static(&self, hwnd: Handle) -> bool {
        !hwnd.is_null()
            && self
                .controls
                .borrow()
                .iter()
                .any(|(&id, control)| control.hwnd == hwnd && secondary_static(id))
    }
    fn row_height(&self, row: Row, width: i32, room: i32) -> i32 {
        match row {
            Row::Text(id, max) => {
                let measured = self.text_metrics(id, width, max);
                let extra = if id == ID_SETTINGS_RESOURCES {
                    12
                } else if heading(id) {
                    8
                } else {
                    4
                };
                layout::measured_row_height(
                    measured,
                    self.dpi.get(),
                    if heading(id) { 20 } else { 16 },
                    max,
                    extra,
                    room,
                )
            }
            Row::Button(_) => self.scale(40).min(room.max(1)),
            Row::Pair(..) | Row::Edit(_) | Row::Color(..) => self.scale(36).min(room.max(1)),
        }
    }
    pub(super) fn settings_heights(&self) -> Vec<i32> {
        let view = self.viewport();
        let width = layout::panel_frame(
            self.geometry().viewport,
            rect(self.hwnd.get()).right,
            self.dpi.get(),
        )
        .content
        .w;
        let room = self.settings_scroll_room();
        self.scroll_rows(view)
            .into_iter()
            .map(|row| self.row_height(row, width, room))
            .collect()
    }
    fn place_row(&self, row: Row, x: i32, y: i32, width: i32, height: i32) {
        let s = |n| self.scale(n);
        let bh = (height - s(4)).max(0);
        match row {
            Row::Text(id, _) => {
                let top = if id == ID_SETTINGS_RESOURCES {
                    s(8).min(bh)
                } else {
                    0
                };
                let gap = if heading(id) && id != ID_SETTINGS_RESOURCES {
                    s(8)
                } else {
                    s(4)
                };
                self.place(
                    self.h(id),
                    x,
                    y + top,
                    width,
                    (height - top - gap).max(0),
                    true,
                );
            }
            Row::Button(id) | Row::Edit(id) => self.place(self.h(id), x, y, width, bh, true),
            Row::Pair(a, b) | Row::Color(a, b) => {
                let gap = s(8).min(width);
                let occupied = (width - gap).max(0);
                let left = occupied / 2;
                // Center narrow labels vertically beside the ordinary edit.
                let label_pad = if matches!(row, Row::Color(..)) {
                    s(8).min(bh / 2)
                } else {
                    0
                };
                self.place(
                    self.h(a),
                    x,
                    y + label_pad,
                    left,
                    (bh - label_pad).max(0),
                    true,
                );
                self.place(self.h(b), x + left + gap, y, occupied - left, bh, true);
            }
        }
    }
    pub(super) fn place_settings(&self, visible: bool, view: RECT) {
        if !visible {
            for id in settings_ids() {
                self.place_box(self.h(id), Default::default(), false);
            }
            return;
        }
        let s = |n| self.scale(n);
        let frame = layout::panel_frame(
            self.geometry().viewport,
            rect(self.hwnd.get()).right,
            self.dpi.get(),
        );
        let width = frame.content.w;
        let x = frame.content.x;
        let rows = self.scroll_rows(view);
        let heights = self.settings_heights();
        let mut y = view.top + self.settings_rows_top();
        let scroll = layout::panel_scroll(
            &heights,
            self.settings_scroll_room(),
            self.panel_offset.get(),
        );
        self.panel_offset.set(scroll.start);
        unsafe {
            EnableWindow(self.h(ID_PANEL_UP), i32::from(scroll.start > 0));
            EnableWindow(
                self.h(ID_PANEL_DOWN),
                i32::from(scroll.start < scroll.max_start),
            );
        }
        // Never hide/re-show existing rows during each relayout. Native
        // placement state owns visibility; changing scroll keeps edits intact.
        let mut shown = Vec::new();
        if self.fixed_categories(view) {
            let mut nav_y = view.top + s(48);
            for r in NAV_ROWS {
                let h = s(36);
                self.place_row(r, x, nav_y, width, h);
                nav_y += h;
                shown.extend(r.ids().into_iter().flatten());
            }
        }
        for index in scroll.start..scroll.end {
            let row = rows[index];
            self.place_row(row, x, y, width, heights[index]);
            y += heights[index];
            shown.extend(row.ids().into_iter().flatten());
        }
        if self.fixed_theme_actions(view) {
            let mut action_y = view.bottom - self.theme_footer_height(view) + s(8);
            for row in THEME_ACTION_ROWS {
                let height = if matches!(row, Row::Button(_)) {
                    s(40)
                } else {
                    s(36)
                };
                self.place_row(row, x, action_y, width, height);
                action_y += height;
                shown.extend(row.ids().into_iter().flatten());
            }
        }
        for id in settings_ids() {
            if !shown.contains(&id) {
                self.place_box(self.h(id), Default::default(), false);
            }
        }
    }
    /// A Tab/Shift+Tab traverses the actual section, even when the next edit
    /// is outside the viewport. Disabled controls are skipped, not focused.
    pub(super) fn settings_focus_step(&self, current: Handle, reverse: bool) -> bool {
        if self.panel.get() != Panel::Settings || !self.settings_control(current) {
            return false;
        }
        let order: Vec<_> = self
            .settings_handles()
            .into_iter()
            .filter(|&h| {
                !h.is_null()
                    && unsafe {
                        IsWindowEnabled(h) != 0
                            && (GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_TABSTOP) != 0
                    }
            })
            .collect();
        let Some(i) = order.iter().position(|&h| h == current) else {
            return false;
        };
        let next = if reverse {
            i.checked_sub(1)
        } else {
            (i + 1 < order.len()).then_some(i + 1)
        };
        let Some(target) = next.map(|i| order[i]) else {
            return false;
        };
        if unsafe { (GetWindowLongPtrW(target, GWL_STYLE) as u32 & WS_VISIBLE) == 0 } {
            let rows = self.scroll_rows(self.viewport());
            if let Some(row) = rows
                .iter()
                .position(|r| r.ids().into_iter().flatten().any(|id| self.h(id) == target))
            {
                self.panel_offset.set(row);
                self.relayout();
            }
        }
        if unsafe { (GetWindowLongPtrW(target, GWL_STYLE) as u32 & WS_VISIBLE) != 0 } {
            unsafe {
                SetFocus(target);
            };
            true
        } else {
            false
        }
    }
}
impl Window {
    pub fn set_preferences(&self, prefs: &Preferences) {
        self.set_search_preferences(&prefs.search_provider);
        self.stage_theme(&prefs.theme);
    }
    /// A successful search selection need not erase a separately staged theme.
    pub fn set_search_preferences(&self, p: &SearchProvider) {
        let s = &self.state;
        set_text(
            s.h(ID_SEARCH_HOST),
            &format!("Текущий поисковик: {}", p.host()),
        );
        for (id, selected, base) in [
            (
                ID_SEARCH_YANDEX,
                matches!(p, SearchProvider::Yandex),
                "Яндекс (ya.ru)",
            ),
            (
                ID_SEARCH_GOOGLE,
                matches!(p, SearchProvider::Google),
                "Google (www.google.com)",
            ),
            (
                ID_SEARCH_DDG,
                matches!(p, SearchProvider::DuckDuckGo),
                "DuckDuckGo (duckduckgo.com)",
            ),
        ] {
            s.select_control(s.h(id), selected);
            set_text(
                s.h(id),
                &if selected {
                    format!("{base} (выбран)")
                } else {
                    base.to_owned()
                },
            );
        }
        set_text(
            s.h(ID_SEARCH_CUSTOM),
            if matches!(p, SearchProvider::Custom(_)) {
                p.template()
            } else {
                ""
            },
        );
        if s.panel.get() == Panel::Settings {
            s.relayout();
        }
    }
    pub fn custom_search_input(&self) -> String {
        get_text(self.state.h(ID_SEARCH_CUSTOM))
    }
    pub fn stage_theme(&self, theme: &ThemePalette) {
        let c = theme.colors();
        for (i, color) in [
            c.background,
            c.toolbar,
            c.control,
            c.hover,
            c.pressed,
            c.active,
            c.text,
            c.secondary,
            c.muted,
            c.accent,
            c.divider,
            c.close_hover,
        ]
        .into_iter()
        .enumerate()
        {
            set_text(self.state.h(color_edit(i)), &color.hex());
        }
    }
    pub fn draft_theme(&self) -> std::result::Result<ThemePalette, String> {
        let mut colors = [Rgb::new(0, 0, 0); 12];
        for (i, name) in COLOR_NAMES.into_iter().enumerate() {
            colors[i] = Rgb::parse(&get_text(self.state.h(color_edit(i))))
                .map_err(|error| format!("{name}: {error}"))?;
        }
        let [
            background,
            toolbar,
            control,
            hover,
            pressed,
            active,
            text,
            secondary,
            muted,
            accent,
            divider,
            close_hover,
        ] = colors;
        ThemePalette::try_from_colors(ThemeColors {
            background,
            toolbar,
            control,
            hover,
            pressed,
            active,
            text,
            secondary,
            muted,
            accent,
            divider,
            close_hover,
        })
        .map_err(|e| e.to_string())
    }
    pub fn set_settings(&self, auto_check: bool, update_status: &str, release_available: bool) {
        let s = &self.state;
        if s.panel.get() != Panel::Settings {
            return;
        }
        let auto = s.h(ID_SETTINGS_AUTO);
        let caption = if auto_check {
            "Проверять новые версии браузера при запуске (без скачивания/установки): включено"
        } else {
            "Проверять новые версии браузера при запуске (без скачивания/установки): выключено"
        };
        if get_text(auto) != caption {
            set_text(auto, caption);
        }
        s.set_button_visual(
            auto,
            if auto_check {
                "Новая beta при запуске: вкл."
            } else {
                "Новая beta при запуске: выкл."
            },
        );
        s.select_control(auto, auto_check);
        unsafe {
            EnableWindow(s.h(ID_SETTINGS_RELEASE), i32::from(release_available));
        }
        let status = s.h(ID_SETTINGS_STATUS);
        if get_text(status) != update_status {
            set_text(status, update_status);
            if s.settings_section.get() == SettingsSection::Updates {
                s.relayout();
            }
        }
        if s.hover.get() == auto || s.hover.get() == status {
            s.render_status();
        }
    }
}
