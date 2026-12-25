//! Native Settings panel. It exposes real update commands and read-only resource guidance.
use super::*;

const BALANCED: &str =
    "Сбалансировано (по умолчанию): обычная работа браузера, без автоматической выгрузки вкладок.";
const GAMING: &str = "Игры: скрытые вкладки продолжают звук и активные загрузки.";
const LOW_MEMORY: &str =
    "Мало памяти: выберите ненужную вкладку и выгрузите вручную. Браузер спросит подтверждение.";

// Rows share the panel's real native scroll/focus path. Static text is wrapped,
// never a synthetic browser page. Keep rows short enough for compact windows.
const SETTINGS_IDS: [usize; 10] = [
    ID_SETTINGS_UPDATES,
    ID_SETTINGS_CHECK,
    ID_SETTINGS_AUTO,
    ID_SETTINGS_STATUS,
    ID_SETTINGS_RELEASE,
    ID_SETTINGS_GPU,
    ID_SETTINGS_RESOURCES,
    ID_SETTINGS_BALANCED,
    ID_SETTINGS_GAMING,
    ID_SETTINGS_LOW_MEMORY,
];

impl State {
    pub(super) fn init_settings(&self) -> Result<()> {
        for (id, caption, display, action) in [
            (
                ID_SETTINGS_CHECK,
                "Проверить обновления",
                "Проверить обновления",
                Command::CheckUpdates,
            ),
            (
                ID_SETTINGS_AUTO,
                "Автоматическая проверка обновлений при запуске: выключена",
                "Автопроверка: выкл.",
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
        ] {
            self.named_button(id, caption, display, Some(action))?;
        }
        for (id, text) in [
            (ID_SETTINGS_UPDATES, "Обновления"),
            (ID_SETTINGS_STATUS, "Проверка ещё не выполнялась"),
            (ID_SETTINGS_RESOURCES, "Ресурсы и вкладки"),
            (ID_SETTINGS_BALANCED, BALANCED),
            (ID_SETTINGS_GAMING, GAMING),
            (ID_SETTINGS_LOW_MEMORY, LOW_MEMORY),
        ] {
            self.create(id, "STATIC", text, 0, None)?;
        }
        unsafe {
            EnableWindow(self.h(ID_SETTINGS_RELEASE), 0);
        }
        Ok(())
    }
    pub(super) fn settings_control(&self, h: Handle) -> bool {
        !h.is_null() && SETTINGS_IDS.iter().any(|&id| self.h(id) == h)
    }
    pub(super) fn settings_handles(&self) -> Vec<Handle> {
        SETTINGS_IDS.iter().map(|&id| self.h(id)).collect()
    }
    pub(super) fn settings_heights(&self) -> [i32; 10] {
        let width = (rect(self.hwnd.get()).right - self.viewport().right - self.scale(16)).max(0);
        let status = get_text(self.h(ID_SETTINGS_STATUS));
        let dpi = self.dpi.get();
        [
            24,
            34,
            34,
            layout::wrapped_text_dip(&status, width, dpi, 96),
            34,
            34,
            26,
            layout::wrapped_text_dip(BALANCED, width, dpi, 76),
            layout::wrapped_text_dip(GAMING, width, dpi, 66),
            layout::wrapped_text_dip(LOW_MEMORY, width, dpi, 86),
        ]
        .map(|dip| self.scale(dip + 4))
    }
    pub(super) fn place_settings(&self, visible: bool, view: RECT) {
        if !visible {
            for id in SETTINGS_IDS {
                self.place_box(self.h(id), Default::default(), false);
            }
            return;
        }
        let heights = self.settings_heights();
        let s = |n| self.scale(n);
        let mut y = view.top + layout::panel_list_top(self.dpi.get(), false);
        let width = (rect(self.hwnd.get()).right - view.right - s(16)).max(0);
        let scroll = layout::panel_scroll(&heights, view.bottom - y, self.panel_offset.get());
        self.panel_offset.set(scroll.start);
        unsafe {
            EnableWindow(self.h(ID_PANEL_UP), i32::from(scroll.start > 0));
            EnableWindow(
                self.h(ID_PANEL_DOWN),
                i32::from(scroll.start < scroll.max_start),
            );
        }
        for (index, id) in SETTINGS_IDS.into_iter().enumerate() {
            let show = (scroll.start..scroll.end).contains(&index);
            self.place(
                self.h(id),
                view.right + s(8),
                y,
                width,
                (heights[index] - s(4)).max(0),
                show,
            );
            if show {
                y += heights[index];
            }
        }
    }
}
impl Window {
    pub fn set_settings(&self, auto_check: bool, update_status: &str, release_available: bool) {
        let s = &self.state;
        if s.panel.get() != Panel::Settings {
            return;
        }
        let auto = s.h(ID_SETTINGS_AUTO);
        let caption = if auto_check {
            "Автоматическая проверка обновлений при запуске: включена"
        } else {
            "Автоматическая проверка обновлений при запуске: выключена"
        };
        if get_text(auto) != caption {
            set_text(auto, caption);
        }
        s.set_button_visual(
            auto,
            if auto_check {
                "Автопроверка: вкл."
            } else {
                "Автопроверка: выкл."
            },
        );
        s.select_control(auto, auto_check);
        unsafe {
            EnableWindow(s.h(ID_SETTINGS_RELEASE), i32::from(release_available));
        }
        let status = s.h(ID_SETTINGS_STATUS);
        if get_text(status) != update_status {
            set_text(status, update_status);
            s.relayout();
        }
        if s.hover.get() == auto || s.hover.get() == status {
            s.render_status();
        }
    }
}
