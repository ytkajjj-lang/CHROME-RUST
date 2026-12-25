# CEF-кандидат 0.1.0-beta.2 · фактические проверки
Дата: 25 декабря 2026. Основа: публичный коммит CHROME-RUST `3b83be7092e018fd746ebec0229be3e3b61e84b4`; отчёт фиксирует исходные проверки до native Windows CI. Браузер исходно был каркасом. По новому выбору пользователя в кандидате нет Microsoft Edge WebView2; подключён официальный CEF Chromium.

## Движок и toolchain
- Официальный CEF Win64 minimal: `cef_binary_158.0.7+g8900448+chromium-158.0.8127.108_windows64_minimal.tar.bz2`, 181 219 954 байт. Источник: [индекс CEF](https://cef-builds.spotifycdn.com/index.json), канал stable.
- Проверен SHA1 из официального индекса: `2b5634cb982bdac9463a161e009240fcb2601726`. Дополнительно посчитан SHA256: `023833365c59078555fc083642083dfdd047213bc91f2fbf54074089bfc3e9af`.
- CEF API 15800; Rust crate `cef 158.1.1+158.0.7` с feature `sandbox`. Комплект sandbox bootstrap из того же архива, без отдельного незащищённого subprocess или флага no-sandbox. Windows 10+ указана как целевая ОС в [CEF branch 8127](https://chromiumembedded.github.io/cef/branches_and_building.html).
- В облаке Rust 1.101.0, x86_64-pc-windows-msvc std; Clang/LLD 19.1.7, CMake 3.31.6, Ninja 1.12.1 из подписанных пакетов Debian, контрольная компиляция SDK-free COFF x64 прошла. cargo-xwin 0.25.0 скачан с проверкой SHA256 из его официального GitHub Release. Windows SDK в облаке не загружался: отдельное согласие на лицензию SDK ещё не получено.
- Физический ПК пользователя недоступен для подключения. Локальный полный checkout и установленный MSVC/SDK не удалось проверить; это не доказывает их отсутствие.

## Выполнено

| Проверка | Статус | Подтверждение |
|---|---|---|
| Rust format | PASS | `cargo fmt --all -- --check` |
| Чистые Rust тесты | PASS | **51/51**, Linux, с Cargo.lock; навигация, модель/сессия/backup, lifecycle CEF события, загрузки и безопасные имена, правила фильтра, UI thread registry. Это не выполнение движка. |
| Windows x64 API typecheck / Clippy | PASS | `cargo clippy --locked --target x86_64-pc-windows-msvc --features cef/dox --all-targets -- -D warnings`. Официальная doc-only feature CEF отключает native build/линковку; настоящий EXE эта команда не создаёт. |
| Loopback HTTP fixture | PASS | 11/11 Python до расширения; 12/12 после добавления /render-ready: request, redirect, SHA256, Range/416, paced download, WAV, isolated manifest/log. Проверена фикстура, не браузер. |
| Комплект официального CEF | PASS | SHA1/SHA256, 954 файла normalized дерева сравнены с содержимым проверенного архива; x64 PE vendor bootstrap/libcef/chrome_elf. |
| Отрицательные тесты упаковки | PASS | 7/7: отсутствующая DLL, текст вместо PE, vendor DLL без RunWinMain, EXE вместо DLL, неверный архив, traversal member, уже существующая папка. Не создан ложный пакет. |
| CI workflow | YAML проверен локально | Native Windows job с установленными SDK/MSVC. После подготовки к публикации добавлены: запуск распакованного ZIP с проверкой SHA256 всех файлов, окно, loopback /one, callback JavaScript, управление двумя вкладками штатными native controls, загрузка 1 МиБ с SHA256, сохранение изолированной сессии, нормальный выход. Фактический результат и evidence см. в Actions; релизный job выполняется только после успеха всех проверок. |

## Не выполнено в исходной локальной проверке / ограничения

| Проверка | Статус |
|---|---|
| Сборка CEF C++ wrapper, Windows MSVC release DLL, положительная упаковка реальной DLL | НЕ ВЫПОЛНЕНО локально: Windows CI использует уже установленный SDK/MSVC; см. фактический статус Actions. |
| Запуск `chrome-rust.exe` вместе с matching DLL/runtime, нативный UI и отрисовка страниц | НЕ ЗАПУСКАЛОСЬ локально; автоматический Windows runner smoke отдельно. |
| Ctrl+T/W/L, смена вкладок, полноэкранный режим, DPI 100/125/150, закрытие окон и процессы | НЕ ЗАПУСКАЛОСЬ. |
| Реальное CEF скачивание + SHA256, pause/resume/cancel, CEF request filtering, восстановление сессии после выхода | НЕ ЗАПУСКАЛОСЬ. |
| Фоновое аудио, YouTube 144p/1080p60, видео и пропуски кадров при загрузке | НЕ ЗАПУСКАЛОСЬ. |
| CPU/RAM, GPU Video Decode, private working set дерева CEF, сравнение Chrome при одинаковых условиях | НЕ ИЗМЕРЯЛОСЬ. |
| Все кодеки, DRM, логины и OAuth popup opener, расширения Chrome | НЕ ПРОВЕРЕНО / часть API не реализована. Никаких обещаний полной совместимости. |

Точка входа настоящей оболочки — экспорт RunWinMain в Rust cdylib; vendor bootstrap без собранной DLL не является готовым браузером. В старом WebView2 варианте отдельные части прошли чистые тесты; это не доказательство CEF runtime. Для дальнейшей приёмки используйте [qa/README.md](qa/README.md) и `BUILD-WINDOWS.ps1`. При доступном Windows либо после разрешённой native CI сборки проверить настоящий bundle, а не только typecheck. Результаты бенчмарка должны собираться процессами CEF этой программы, без других браузеров. До фактического запуска не считать работу полностью завершённой.
