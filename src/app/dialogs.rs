//! Native prompts only for explicit confirmations and visible errors.
use super::*;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
pub(super) fn ask(hwnd: HWND, text: &str) -> bool {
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
pub(super) fn show_error(hwnd: Option<HWND>, text: &str) {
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

impl App {
    pub(super) fn show_gpu_status(&self) {
        let setting = match crate::cef_browser::hardware_acceleration_pref() {
            Some(true) => "Включено (настройка Chromium)",
            Some(false) => "Выключено (настройка Chromium)",
            None => "Неизвестно (настройка недоступна)",
        };
        let message = format!(
            "Аппаратное ускорение: {setting}\n\nДвижок: CEF / Chromium 158, архитектура {}.\nНастройка не доказывает аппаратное декодирование текущего видео.\n\nПроверка: откройте Диспетчер задач → Производительность → GPU → Video Decode и сравните график во время воспроизведения и на паузе.\nВ YouTube откройте «Статистику для сисадминов» и проверьте только поле Codecs (av01 / vp09 / avc1). GTX 1050 Ti не имеет аппаратного декодера AV1; VP9 поддерживается при подходящем драйвере и профиле. CEF сам выбирает доступный путь.\n\nБраузер не изменял настройки GPU, список совместимости, профиль или кодеки.",
            std::env::consts::ARCH,
        );
        let title = wide("Chrome-Rust — Графика и видео");
        let text = wide(&message);
        // SAFETY: this is a read-only owned native dialog, both buffers live through the call.
        unsafe {
            MessageBoxW(
                Some(self.window.hwnd()),
                PCWSTR(text.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_OK | windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION,
            );
        }
    }
}
