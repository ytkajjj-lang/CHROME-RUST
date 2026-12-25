<div align="center">

# Chrome-Rust

**Проект браузера для Windows 10/11 на Rust и Microsoft Edge WebView2**

[![CI](https://github.com/ytkajjj-lang/CHROME-RUST/actions/workflows/ci.yml/badge.svg)](https://github.com/ytkajjj-lang/CHROME-RUST/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ytkajjj-lang/CHROME-RUST?include_prereleases&sort=semver)](https://github.com/ytkajjj-lang/CHROME-RUST/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Цель проекта: панель Win32 и отдельный WebView2 на каждую загруженную вкладку.

</div>

> **Статус: бета каркаса 0.1.0-beta.1, не готовый браузер.** В этом дереве есть тестируемый разбор адресов и поиска; двоичный файл выводит `bootstrap` и завершается. Окно и WebView2-контроллер пока не реализованы. [Проверки](TEST_REPORT.md) · [План](CHANGELOG.md).

Релиз этой беты содержит исходный код. Windows EXE из артефактов CI — только проверочный консольный каркас, не готовый браузер.

## Возможности будущего браузера (план)

- Тёмная нативная панель: вкладки, адресная строка, назад/вперёд/обновить, закладки, загрузки, блокировка рекламы.
- Отдельный контроллер WebView2 на вкладку; скрытые вкладки не мешают фоновому звуку YouTube.
- Адреса и поисковые запросы с корректной кириллицей, показ фактического URL после перенаправлений.
- История переходов каждой вкладки, закладки, восстановление сессии (при старте загружается только активная вкладка).
- Приостановка скрытых вкладок средствами движка (`TrySuspend`) и ручная полная выгрузка с предупреждением.
- Штатные загрузки WebView2 (`DownloadStarting` / `DownloadOperation`): панель `Ctrl+J`, пауза, возобновление, отмена, скорость.
- Блокировка рекламных запросов по локальным правилам с исключениями для сайтов.
- Приёмка готового браузера на Windows с реальным WebView2 Runtime.

Разбор адресной строки выполняется локально: доменоподобный IDN (например, `что.где`) распознаётся по синтаксису без обращения к DNS; строка с пробелами, например `что. где`, передаётся в поиск.

## Требования для сборки

| Компонент | Назначение |
|---|---|
| Windows 10/11 x64 | Целевая платформа |
| Rust stable (MSVC, edition 2024, не ниже 1.85) | Компилятор и Cargo |
| Visual Studio Build Tools (MSVC v143+/v145, Windows SDK 10) | Компоновка нативной программы |
| Microsoft Edge WebView2 Runtime (Evergreen) | Движок страниц (уже установлен в Windows 11 и большинстве Windows 10) |

Установка Rust:

```powershell
winget install --id Rustlang.Rustup -e
rustup default stable-msvc
rustup component add rustfmt clippy
```

WebView2 Runtime при необходимости ставится с официальной страницы
<https://developer.microsoft.com/microsoft-edge/webview2/> (Evergreen Bootstrapper).

## Сборка и запуск

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
cargo build --release
.\target\release\chrome-rust.exe
```

Путь при успешной сборке на Windows: `target\release\chrome-rust.exe`. Сейчас это консольный каркас, а не работающий браузер.

### Если Windows SDK или MSVC не найдены автоматически

Rust ищет компоновщик `link.exe` и библиотеки Windows SDK через Visual Studio Build Tools.
При нестандартной установке без прав администратора можно указать пути в пользовательском
`%USERPROFILE%\.cargo\config.toml`:

```toml
[target.x86_64-pc-windows-msvc]
rustflags = [
    "-L", "native=C:/path/to/WindowsSdk/Lib/x64",   # import-библиотеки kernel32.lib и др.
    "-L", "native=C:/path/to/MSVC/lib/x64",         # msvcrt.lib и др.
]
```

а каталог с `link.exe` добавить в пользовательский `PATH`. В репозитории эти машинно-зависимые
настройки не хранятся; GitHub Actions использует штатный образ `windows-latest`.

## Запланированные горячие клавиши

| Клавиши | Действие |
|---|---|
| `Ctrl+T` | Новая вкладка |
| `Ctrl+W` | Закрыть активную вкладку (закрытие последней завершает браузер) |
| `Ctrl+Shift+T` | Восстановить закрытую вкладку |
| `Ctrl+L` / `F6` | Фокус в адресную строку, выделить всё |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Следующая / предыдущая вкладка |
| `Ctrl+R` / `F5` | Обновить (повторить для страницы ошибки) |
| `Alt+Left` / `Alt+Right` | Назад / вперёд |
| `Ctrl+J` | Панель загрузок |
| `Ctrl+D` | Добавить / убрать закладку |
| `Ctrl+B` | Меню закладок |

## Целевая архитектура (не перечень существующих файлов)

```mermaid
flowchart TB
    subgraph Host["Chrome-Rust (Rust, UI-поток STA)"]
        W["window.rs · окно Win32, DPI, сообщения"] --> U["ui.rs · тёмная панель GDI, раскладка, попадания"]
        W --> A["app.rs · команды и состояние"]
        A --> T["tabs.rs · вкладки, история, закрытые вкладки"]
        A --> N["navigation.rs · адрес / поиск / схемы"]
        A --> S["storage.rs · атомарная сессия, закладки, настройки"]
        A --> B["blocker.rs · локальные правила и исключения"]
        A --> V["webview.rs · окружение WebView2, контроллер на вкладку"]
        A --> D["downloads.rs · DownloadStarting, DownloadOperation, панель"]
        V --> Q["очередь событий → окно"]
    end
    subgraph Runtime["Microsoft Edge WebView2 Runtime"]
        E["общее окружение и профиль %LOCALAPPDATA%\\ChromeRust\\WebView2"] --> C1["контроллер вкладки 1"]
        E --> C2["контроллер вкладки N"]
        C1 --> P1["страница / медиа / сеть / загрузки"]
        C2 --> P2["страница / медиа / сеть / загрузки"]
    end
    V <--> E
    B -. "WebResourceRequested: Cancel" .-> C1
    C1 -. "DownloadStarting / DownloadOperation" .-> D
```

Подробное описание модулей, формата правил блокировки, путей данных и ограничений —
в разделах ниже (дополняется по мере готовности этапов).

## Документация

- [DEEPSEEK.md](DEEPSEEK.md) — техническое задание.
- [RENDERING.md](RENDERING.md) — схема пути «страница → кадр» и план приёмки.
- [CHANGELOG.md](CHANGELOG.md) — история версий.
- [TEST_REPORT.md](TEST_REPORT.md) — выполненные проверки и их ограничения.

## Лицензия

[MIT](LICENSE)
