# Фактическая архитектура CEF-кандидата

| Файл | Ответственность |
|---|---|
| `src/app.rs` | `RunWinMain`, разделение browser/subprocess, проверка sandbox_info, CEF initialize/context ready, основной UI pump, команды, асинхронный writer сессии, согласование закрытия |
| `src/window.rs` | Нативные Win32 controls/GDI, DPI, отдельные HWND контейнеры, viewport, панели, фокус |
| `src/cef_browser.rs` | CEF ALLOY windowed browser, client handlers; события навигации/title/history, popup, fullscreen, before-unload, keyboard; IO resource filter |
| `src/lifecycle.rs` | Чистый Tracker с tab ID + generation + CEF browser ID, Creating/Live/Closing, поздние события, ожидание завершения |
| `src/model.rs` | Состояние вкладок, восстановление, закладки, preferences, атомарный JSON с резервной копией |
| `src/downloads.rs` | CEF DownloadHandler, immutable snapshots, UI-local управление callback, уникальные каталоги, скорость / ETA |
| `src/navigation.rs` | Разбор пользовательского адреса/поиска, фильтрация схем, IDN, безопасный URL logging helper |
| `src/blocker.rs` | Потокобезопасный список правил, локальные исключения; по умолчанию выключен |
| `qa/` | Локальный loopback server, WAV test tone, synthetic file/Range requests, Windows smoke checklist |

```mermaid
flowchart TB
    A["Vendor bootstrap.exe / sandbox_info"] --> B["chrome-rust.dll / RunWinMain"]
    B --> C["CefExecuteProcess, renderer/GPU etc"]
    B --> D["Browser process: CefInitialize + context initialized"]
    D --> W["Win32 host window + per-tab container"]
    D --> V["CEF browser per loaded tab, common cache"]
    W --> Q["UI command queue"]
    V --> E["Lifecycle / navigation events"]
    Q --> S["App + Tracker + Model"]
    E --> S
    S --> W
    S --> V
    S --> P["Async session writer / own profile"]
    V --> DL["CEF native DownloadHandler"]
    V --> IO["CEF resource request handler / thread-safe filter"]
```

Контроллеры CEF остаются в UI browser process. CEF event handler wrappers не хранят Rust UI Rc состояния, доступ к которому идёт по key на UI потоке; callbacks IO получают только потокобезопасные данные правил. App не держит RefCell borrow при вызове CEF. Нативный HWND каждой вкладки удаляется только в закрывающем уведомлении для данного browser id; завершение CEF после обработки всех pending/closing browser objects и освобождения ссылок. Renderer/GPU процессы не открывают host JSON/profile lock: ExecuteProcess выполняется до browser-only initialization.

Сессия не включает cookies, содержимое страниц/форм, пароли. CEF ведёт свой обычный изолированный web profile (включая cookie/cache), приложение его не импортирует. Сохранённые URL очищаются от userinfo и очевидных auth parameters. Из произвольного текста/URL невозможно гарантированно распознать все секреты. Лог CEF отключён; UI сообщения не отправляются по сети.

Фильтр не заменяет HTTPS, сетевой стек, разрешения, проверку сертификатов или DRM CEF. Chromium отвечает за сеть, JS, рендер, звук, GPU и web APIs. Количество renderer процессов выбирает Chromium. В программной реализации нет искусственного отключения фонового звука. Отдельно проверяется живой Windows запуск и все пользовательские сценарии; эта схема не является подтверждением runtime-работы.
