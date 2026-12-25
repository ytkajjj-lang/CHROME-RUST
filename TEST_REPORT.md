# Chrome-Rust CEF — проверки и границы


## Beta.5: локальные алгоритмы и release gate

129 portable Rust tests PASS (1 manual benchmark ignored), 29 loopback HTTP fixture tests, 10 package/PE tests, 10 standalone layout tests, 22 PowerShell scripts parsed, 4 C# native QA helpers compiled; fractional timing regression PASS. MSVC dox — проверка типов, не нативный браузер; exact CI — [Actions](https://github.com/ytkajjj-lang/CHROME-RUST/actions). Векторное сглаживание протестировано фактическим raster algorithm при 20/25/30/40 px (эквивалент размеров 100/125/150/200% DPI), не четырьмя реальными мониторами. Число redundant layout writes и структура — в ARCHITECTURE.md.

Обязательная нативная приёмка beta.5 сохраняет gates beta.4 плюс -LongPage и -Privacy. LongPage использует две собственные 160-section страницы, реальные UIA form/scroll, precise viewport/PID/tab container, panels, F11, resize, minimize и проверку сохранения document/scroll/form identity. Privacy использует два изолированных профиля, без cookie contents в отчёте; подтверждение/отмена, callbacks, cookie marker и профильная изоляция, HTTP-cache и DevTools проверяются отдельно. Недоступные дополнительные доказательства имеют статус NOT_PROVEN, а не PASS. Linux X11 preview должен собрать и запустить настоящий sandboxed CEF ELF в CI, не только portable test. Windows Setup и Linux archive публикуются лишь после фактического соответствующего native gate. **Физические GPU, звук и реальные сайты/4K, тестирование всех дистрибутивов не подтверждены.**

## История beta.3

Beta.3 `8febfbbcb95cdb6e829c2ce059901cb9a582a82b`: [native Windows CI](https://github.com/ytkajjj-lang/CHROME-RUST/actions/runs/51810535187) PASS. Нативная сборка/линковка CEF x64; 237 runtime files с SHA; окно/две вкладки/навигация/1 MiB download, pause/resume/cancel 16 MiB, восстановление сессии, локальная PCM-проверка переключения/сворачивания/параллельной загрузки и интерактивный install→launch→uninstall. [Beta.3 release](https://github.com/ytkajjj-lang/CHROME-RUST/releases/tag/v0.1.0-beta.3) опубликован после этих проверок. Это не результат beta.4.

## Beta.4: локальные алгоритмы

Portable Rust/fixture/layout tests и Windows API Clippy dox проверяют модель, callback guards, геометрию, повреждённое хранилище истории, copy-on-write и отсутствие лишнего idle polling. `cef/dox` — проверка типов, не нативный CEF EXE. Точное число тестов — в логе соответствующего commit CI.

Детерминированный синтетический сценарий 200 завершённых загрузок × 7 200 полусекундных тиков: менеджер beta.3 посещал 2 880 000 строк при обслуживании/очистке и форматировал 1 440 000 строк при открытой неизменной панели; новый idle gate после первого снимка выполняет 0 таких операций. Изолированное измерение цикла 200×100 000 ticks (медиана пяти запусков) — примерно 27,94 ms против 0,058 ms. Это отдельный алгоритм, **не** измерение суммарной загрузки CPU браузера, GPU, реального FPS или RAM. При десяти загруженных вкладках статическое число вызовов ShowWindow за один sync_views снижено 29→10, SetWindowPos 3→2; это число операций, не бенчмарк FPS.

## Windows release gate

Актуальная проверка [CI](https://github.com/ytkajjj-lang/CHROME-RUST/actions) должна успешно собрать и связать официальный runtime CEF с включённым sandbox, проверить полный manifest, распаковать пакет, запустить реальный HWND с локальной тестовой страницей/JS callback, переключить вкладки и выполнить реальные загрузки с проверкой SHA. Расширенные тесты проверяют нормальный выход, повторный запуск сессии, lazy tab, opt-in историю/редактирование адресов/очистку и длинный контролируемый PCM timeline в сочетании с переключением, сворачиванием и загрузкой файла. Свежий Setup EXE публикуется только после интерактивного install→launch installed browser→uninstall, проверки контрольных сумм и сохранности маркеров профиля. Сведения о точном артефакте и проверенном коммите — в release.

## Ограничения

Тесты loopback используют собственный синтетический PCM-сигнал, не музыку и не видеоматериал YouTube. Windows hosted runner не заменяет проверку на физическом оборудовании: физический звук, GPU-декодирование конкретного видео, игры, аккаунты, DRM, licensed codecs, ручная видимая отрисовка на каждом DPI и Narrator требуют отдельных проверок. Суммарный Working Set процессов может повторно учитывать общие страницы. История очищает только соответствующий локальный файл, а не кеш, cookies или session/bookmarks; не является безопасным физическим стиранием диска. Release остаётся beta, не обещанием отсутствия багов.

### Дополнительные beta.4 gates

Для независимых сборок закреплены официальные CEF x64/x86 одной версии: windows32 minimal 159 212 571 B, SHA-256 `490853c442a2008a9e88c33ea05fbfa55d716a54254f2b526e3371961b65adcb`; локально проверены полный архив и 953 нормализованных файла, 7 архитектурно правильных PE32-образов; x86 не содержит `dxcompiler.dll`, отсутствующий официальный компонент не подменяется. В native Windows job проверяются правильные PE и процесс x86 WOW64 (не 32-bit OS), после чего отдельный интерактивный Setup x86. Пакеты beta.4 включают оригинальный host icon и upstream CEF-rs MIT notice; vendor runtime не изменён.

Обязательный двухпоточный VP9 fixture использует два разных заранее сгенерированных оригинальных немых 1280×720×30 fps видео (15 s, проверены ffprobe и SHA-256, не чужой контент). Они хранятся в qa/fixtures, FFmpeg на Windows не нужен; отсутствие или повреждение файлов — ошибка, не SKIP. Реальный CEF должен подтвердить продвижение renderer frame/timeline обеих страниц и HTTP receipts. Измеряем cold launch и warm same-window switch, first observed frame, dropped/total frames. Изолированная beta.3 с проверенным SHA запускается на том же x64 runner для диагностического сопоставления тех же fixture; один последовательный тест не является точным сравнением реального оборудования. GPU Engine counters только по принадлежащим тесту PID при наличии; отсутствие counter/физического устройства честно помечается.

Нативный тест Settings проверяет default-off, реальную ручную проверку официального GitHub, явное включение автопроверки при запуске, два перезапуска, отключение; сетевой отказ считается только корректно отображённой ошибкой, не успешным ответом. Не открывает release и не запускает установщик механизма обновления. Проверка Setup отдельно фактически запускает и удаляет утверждённый новый установщик.

**Исправление x86 ABI:** официальный CEF Windows32 и исходные сырые `cef-dll-sys` i686 bindings не изменялись. Выявлен upstream `cef 158.1.1` wrapper parser, пропускавший `extern "stdcall"` callback-поля. `vendor/cef-i686` — минимальная Win32-версия из точного upstream commit `6c4b3df07387a600a2dc77e0a8cf2f4c87cdcb46`; официальный генератор изменён, чтобы сохранять original callback ABI, refcount callback Win32 корректен. SHA256 полученного generated source `edd56e42b2227aa003dd98367393e08ce320d98afcd3bedf7c336deb7d677156`. Реальная интеграция прошла locked i686 Clippy с `cef_i686/dox`; x64 остаётся на оригинальном опубликованном cef crate. Это пока проверка типов, нативная MSVC линковка/запуск и Setup каждой архитектуры обязательны.

**Локальная интеграция:** 112/112 Rust (1 ручной microbenchmark intentionally ignored обычным тестом), 25/25 fixture protocol, 10/10 package/PE/license, 8/8 standalone geometry test, x64 `cef/dox` + i686 `cef_i686/dox` Clippy и portable Clippy без предупреждений. Файл brand.ico и точный upstream CEF-rs MIT notice добавляют по одному проверенному host asset к runtime: x64 239 / x86 238 файлов (без самого manifest). Native тесты точного финального коммита — только соответствующие CI.

**Реальные результаты предыдущего кандидата 593d5038:** [CI 51816630713](https://github.com/ytkajjj-lang/CHROME-RUST/actions/runs/51816630713) успешно собрал, запустил и интерактивно установил x64; native 8-step history, Settings ручная и startup проверка официального GitHub обе вернули NO_NEW_BETA, проверены отключение/рестарт, длинная PCM + 32 MiB concurrent загрузка + minimize. Остальные изменения в этой ревизии требуют нового native gate. Тогда обе VP9 попытки корректно SKIP из-за отсутствия FFmpeg; это исправлено обязательными pinned fixture, нельзя выдавать тот SKIP за video PASS.

Добавлены реальные native loopback checks безвредной marker scheme, несуществующего локального файла, нейтрального blob identity и offline renderer home. Они проверяют адрес/сохранение/собственные окна/обычную HTTP навигацию, не выполняют команды ОС и не доказывают отсутствие неизвестных CVE.

## Подтверждённый выпуск beta.4

[Релиз](https://github.com/ytkajjj-lang/CHROME-RUST/releases/tag/v0.1.0-beta.4) закреплён на `6047be3945b21d6d9b1f495fe2ecc282be22e2ac`. Все восемь заданий CI успешны: [x64](https://github.com/ytkajjj-lang/CHROME-RUST/actions/runs/51821053407), [x86 WOW64](https://github.com/ytkajjj-lang/CHROME-RUST/actions/runs/51821053442). Для каждой архитектуры: 112 Rust PASS (1 ручной benchmark ignored), 25 fixture, 10 package/PE, 8 layout, 8 extended, 6 downloads, 6 session restart, 8 PCM/media, 8 history, 5 settings, 8 inert security, обязательный VP9 PASS. Каждая Setup прошла обычный интерактивный install→launch→uninstall с сохранением изолированного профиля и загрузок.

Два оригинальных немых VP9 720p30 потока на каждой архитектуре: продвижение +3,067 с и 92 представленных кадра, 0 зафиксированных пропусков в наблюдённом интервале. Активный декодер неизвестен. Запуск x86 проверен в WOW64, не на физической 32-битной ОС. Физические GPU и звук, реальные сайты/скорость интернета не проверены. JSON-поля launch-relative timings этой ревизии некорректны из-за потери дробных секунд при преобразовании PowerShell; не используются как метрика ускорения.

SHA256 Setup x64 `9f1c53c23477b6835f4600c16ec6046abdcf441c96b844972c499e3cdee9dc47`; x86 `e0dbd9257885ae85bc43cc3d84821b3fecc740aa24515e0d4ee69a0499468a6e`. Хеши сверены у реальных финальных артефактов и публичных release assets.
