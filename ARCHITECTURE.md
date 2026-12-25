# Архитектура Chrome-Rust

Один проект, единая логика модели и политики; нативные слои разделены по платформенной ответственности. Не монолит и не новая библиотека на каждый метод.

| Подсистема | Ответственность |
| --- | --- |
| `src/app/{browser,chrome,preferences,runtime}.rs` | Windows: lifecycle вкладок/событий, команды и панели, профильные действия, entry/pump/shutdown. |
| `src/app/profile.rs`, `src/profile_writer.rs`, `external.rs` | Блокировка профиля и bounded ordered asynchronous persistence: максимум четыре принятых снимка, exact acknowledgement, сохранение/ошибка без ожидания диска в CEF UI, финальный join после закрытия browser lifecycle; отдельная граница внешних действий ОС. |
| `src/cef_browser/` | CEF callbacks, создание/закрытие точного browser ID/generation, native HWND, навигация/transport, media и privacy callbacks. |
| `src/window/` | Нативные Win32-контролы, геометрия, DPI, панель вкладок, focus, layout, paint и settings. |
| `src/linux.rs`, `src/linux/panels.rs` | Linux x64 CEF Views frontend и независимый жизненный цикл, keyed tab widgets, нативная sidebar Settings/Bookmarks/History, shared navigation/session policy, bounded writer и close lifecycle. |
| `src/model/` | Строгое чтение/восстановление сессии, history (opt-in), bookmarks, search/appearance preferences, атомарное сохранение. |
| `src/navigation/` | Валидация URL отдельно для input/engine/download, безопасный поисковый шаблон, локальная home и per-view history. |
| `src/presentation.rs`, `app_types.rs` | Общие векторные глифы/антиалиас, palette, key/command policy и accessibility labels. |
| `src/lifecycle/`, `downloads/`, `resource_policy.rs`, `blocker.rs` | Точные состояния generation, callbacks/end/download ownership, consent для ручной выгрузки; bounded lookup сторонних доменов. |
| `src/diagnostics.rs`, `src/cef_browser/media_diagnostics.rs`, `src/permissions.rs` | Ограниченный parser фактически наблюдаемых media properties, явно запрошенный локальный CEF observer без remote debugging, общий явный deny permission handler. |
| `src/update/` | Windows HTTPS transport и независимый строгий парсер канала, release metadata и checksum; проверяет даже старший локальный candidate без предложения понижения. |
| `tools/`, `installer/`, `qa/` | Подготовка закреплённого upstream runtime, проверка PE/ELF/пакета, установка, реальные fixture-тесты и доказательства. |

## Поток событий

CEF UI callbacks и Win32 messages → короткие типизированные события → App state machine → точная команда для живого browser ID/generation → UI/cache or engine. Никаких прямых веб-команд в ОС. При resize native chrome/container и привязанный live child обновляют текущую геометрию прямо в WM_SIZE без reentrant CEF callback; скрытые sibling containers не перемещаются повторно. При изменении заголовка обновляется одна native row и её close label. Реестры используют точный идентификатор generation, устаревшие callbacks не присваивают новой вкладке чужие данные или focus.

## Ресурсы, формы и данные

- Один CEF context, отдельные живые browser instances только после ленивой активации. При минимизации сохраняется последний пригодный native viewport; icon-sized geometry не отправляется живому CEF child и не уничтожает scroll anchor. Никакой автоматической выгрузки по таймеру или вставки JS в сайты. Ручная выгрузка требует consent, повторяет проверку активных загрузок и уважает beforeunload.
- Layout cache хранит последнее геометрическое/visibility состояние точного HWND. Отдельный deterministic план на 30 вкладок и 120 повторов выявил 3 720 прежних redundant parent writes против 0 неизменных в новом варианте (120 при изменении). Это счёт операций, а не FPS benchmark.
- Кэш сглаженных глифов ограничен 192 вариантами максимум 96 px; шрифты Windows делятся между controls и обновляются при изменении DPI, не создаются для каждой перерисовки. Per-view home history ограничена 96 документами и 512 КиБ, сохраняет identity в пределах навигации только этой вкладки. Нет бесконтрольного глобального роста.
- Сессия и отдельный opt-in history хранятся локально. Bounded writer с финальным commit barrier. Theme import читает только выбранный regular файл ≤4096 bytes; экспортирует только цвета, не путь профиля, cookies, историю или account data.
- Browser transport/permissions/downloads остаются в стандартном Chromium sandbox. Запросы разрешений сайта и захвата камеры/микрофона отклоняются явным callback обеих оболочек; исключений с автоматическим grant нет. Отдельные локальные DevTools browser IDs имеют собственный LifeSpanHandler; завершение родительской вкладки ждёт OnBeforeClose инспектора, CEF shutdown ждёт освобождения всех дополнительных browser refs. User-opened Media observer ограничен временем/размером, регулярно проверяет exact active browser/document identity, unregister/Media.disable при отмене или завершении; вывод не включает адреса, заголовки плееров или исходное CDP содержимое. Очистка cookies и cache — две отдельные, явно подтверждённые операции в текущем context, результат по native callback.
- Update checker не получает список личных браузерных данных и не загружает произвольные адреса. Только pinned channel, SemVer, exact release/architecture/checksum и явный переход к релизу.

## Ревизия структуры beta.5

Сравнение с предыдущим main: число production Rust-файлов (без отдельных tests.rs и vendored bindings) 61 → 51, файлов короче 100 строк 14 → 5. Windows app layer 13 → 6 файлов. Устранены повторные shortcut tables, domain/suffix scan, update/layout paths и ненужный фиктивный audio-indicator. Функции объединены там, где действительно одинаковое владение и результат, а системные границы сохранены. Новые функции увеличивают объём кода; сокращение файлов само по себе не доказательство ускорения.

## Платформы и поставка

Windows x64/x86: официальный CEF bootstrap, app DLL, локали/resources, комплект лицензий и манифест, versioned per-user Setup EXE. Win32 ABI-адаптация upstream в vendor/cef-i686. Linux x64: CEF Views ELF, тот же движок, X11 preview с защищённым sandbox. Отличия UI/функциональности документированы отдельно; нет Wine, не заявляется паритет. См. [TEST_REPORT](TEST_REPORT.md), [Linux preview](LINUX-PREVIEW.md) и [QA](qa/README.md).
