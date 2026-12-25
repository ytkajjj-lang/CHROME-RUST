# Архитектура Chrome-Rust CEF beta.4

**Один main, много маленьких исходных модулей.** Rust оболочка и официальный постоянно обновляемый CEF Chromium runtime поставляются вместе. Не переписанный с нуля Chromium и не Edge/WebView2.

## Дерево и владение

| Область | Основные файлы | Ответственность |
|---|---|---|
| app | app/mod.rs, entry.rs, profile.rs, browser.rs, chrome.rs, commands.rs, events.rs, resource.rs, shutdown.rs, dialogs.rs | Точка входа RunWinMain, один native UI thread, одна модель, одна очередь CEF событий / команд, координация браузеров/профиля, жизненный цикл, завершение. |
| cef_browser | mod.rs, state.rs, view.rs, client.rs, lifecycle.rs, navigation.rs, input.rs | Безопасные CEF callbacks (числовой идентификатор вкладки+generation), native child HWND, переходы, обработчики и TLS. |
| model | mod.rs, storage.rs, sanitize.rs, tests.rs | Модель вкладок/закладок/настроек, ленивое восстановление активной вкладки, bounded tolerant session decode, backup/atomic save, никакой поддельной истории. |
| window | mod.rs, ffi.rs, layout.rs + layout/tests.rs, theme.rs, controls.rs, chrome.rs, keyboard.rs, messages.rs, tabs.rs, panels.rs | Win32 UI, шрифты/DPI, независимая раскладка, панели, accessible names, клавиатура и scrollbar/tab overflow. |
| downloads | mod.rs, model.rs, paths.rs, registry.rs, native.rs, native/callbacks.rs, tests.rs | Native CEF downloads, действие только по callback подтверждению, уникальные пути, progress/ETA, очистка пустых собственных reservations, bounded registry. |
| navigation | mod.rs, policy.rs, tests.rs | Адресная строка, search, Unicode/IP/файлы, allowlist, origin/site keys и безопасные логи. |
| lifecycle | mod.rs, tests.rs | Exact lifecycle identity: tab_id, generation, browser_id; создание, закрытие, orphan teardown и graceful exit. |
| resource_policy.rs | pure policy + tests | Явная выгрузка только после проверки наличия другой вкладки, отсутствия активной загрузки и подтверждения пользователя. |
| blocker.rs | domain filter + tests | Необязательный фильтр только выбранных типов сторонних запросов; по умолчанию выключен. |
| qa | loopback fixture + отдельные native controls/download/restart/media harness | Только отдельный профиль/загрузки и запущенные этим тестом процессы, без пользовательских аккаунтов или фальшивых замеров. |
| installer | интерактивный setup, проверка SHA и CI | Комплект официального runtime в одном установщике, per-user без прав администратора, профиль и загрузки вне install directory. |

## Поток событий

```
native Win32 controls → CommandQueue (UI thread)
                         ↓
                     App coordinator
                         ↓
          Model / Browser lifecycle / DownloadManager
                         ↓
                  CEF native View (child HWND)
                         ↓
         CEF callbacks → exact-generation BrowserEvent
                         ↓
               App updates model + UI state
                         ↓
     bounded async writer → profile/session.json + backup
```

Контроллеры CEF остаются живыми при переключении вкладок. Разметка окна и UI не отключают GPU, TLS, sandbox, аудио или защищенные механизмы Chromium. Нет отдельного незащищённого renderer subprocess; все процессы идут через pinned vendor bootstrap.

## Разгрузка ресурсов без обрыва музыки

- При восстановлении сессии из файла создаётся **только активная вкладка**. Другие восстанавливаются по выбору пользователя, а не все одновременно.
- Скрытые загруженные страницы остаются в CEF. CEF native не предоставляет надёжный признак реально тихой вкладки/несохранённой формы, поэтому неизвестное состояние не считается тишиной. Нет автоматического принудительного suspension/discard активных страниц или скачиваний. Ручная выгрузка предупреждает о потере временной истории, звука, форм и не допускается при активной загрузке.
- Обновление менеджера загрузок остаётся активным (таймауты подтверждения, скорость, cleanup), но строки панели не создаются в закрытом UI; native path/callback handles не перечитываются на каждом прогресс-событии. Это конкретное сокращение работы, не обещание процента FPS/RAM.
- Локальная QA media fixture проверяет неподменённый PCM timeline при реальной пользовательской активации, смене вкладок, сворачивании и локальной загрузке. Снимки working set/private bytes собираются только у точного дерева тестового браузера. См. фактические результаты CI; не равны измерению физического звукового выхода, YouTube или реальных физических устройств.

## Runtime и данные

Поставляемые официальные CEF DLL, .pak, V8 snapshot, ICU и locales **должны находиться в одной runtime директории рядом с chrome-rust.exe и chrome-rust.dll**. Это штатный sandbox bootstrap, а не монолит исходников. Профиль и браузерные файлы раздельны: %LOCALAPPDATA%\ChromeRust (CEF/cache, JSON), Downloads\Chrome-Rust. Установщик использует отдельный per-user Programs\Chrome-Rust version directory, uninstaller не удаляет profile/downloads.

Реальные совместимость YouTube, OpenGL/DirectX/video decoding, производительность на физических устройствах, долгий idle во время игры, защита media/DRM требуют отдельных тестов. Обходов DRM/авторизации/античитов нет.

## Дополнения beta.4

- `model/history.rs`: ограниченная локальная opt-in история, редактирование адресов, отдельный файл с подтверждением включённого состояния. При копировании снимка модели история разделяет данные через `Arc` и использует copy-on-write. Повреждённая или резервная сессия не включает историю.
- `cef_browser/commit.rs`: доказательство успешного top-level HTTP(S) перехода; `app/history.rs` принимает только точный live browser+generation и callback после последнего изменения согласия. `app/profile.rs` упорядочивает явные операции очистки/включения/выключения после предыдущих снимков и ждёт результат записи.
- `downloads/model.rs`: dirty/maintenance gate и ограниченные по времени повторы очистки уже пустой папки. Нативный UI обновляется только по изменившемуся снимку; обычная пауза/возобновление всё ещё подтверждаются callback CEF.
- `app/resource.rs` повторно проверяет тот же browser/generation и отсутствие активной загрузки после согласия и перед закрытием, `app/events.rs` учитывает загрузку, появившуюся при beforeunload. Неавтоматическая выгрузка не прерывает неизвестную медиасессию без явного согласия.
- Нативное окно по-прежнему управляет реальными дочерними CEF HWND; векторный дизайн собственной оболочки не заменяет GPU-композитор Chromium. Никаких принудительных codec/DRM/GPU-флагов.

### Проверка обновлений и архитектуры

- `update/{mod,protocol,winhttp}.rs`: типизированный SemVer-beta выбор новой версии той же архитектуры, точный публичный GitHub API без аккаунта, ограниченные HTTPS-ответы/redirects и SHA-256 sidecar, WinHTTP с проверкой сертификатов и без cookies/auth. `app/updates.rs`: один worker только по ручному запросу или сохранённому явному startup opt-in. Выбор ссылки на официальный release — только после подтверждения пользователем. Ни установщик, ни произвольные файлы этим механизмом не скачиваются/исполняются.
- `window/settings.rs` и векторные icon assets: реальные нативные контролы, доступные подписи/команды, `Ctrl+,`/gear и read-only GPU/status диагностика. Совместимость с Win32 x86 обеспечивается корректным ABI указателей и реальным отдельным CEF PE32 комплектом; x64 bootstrap остаётся неизменным.
- `tools/prepare_cef.py`, `tools/package_cef.py`, `BUILD-WINDOWS.ps1` параметризованы x64/x86; каждый runtime pin, PE machine/optional-header и точный `RunWinMain` named code export валидируются отдельно. Установщики не смешивают разрядности; CI x86 проверяет реальный WOW64, CI x64 — настоящий x64 процесс, оба запускают из распакованного verified ZIP и из интерактивного Setup.

## Дополнительная интеграция beta.4

- `navigation/home.{rs,html}`: полностью локальная статическая new-tab страница, точный data-document отображается в модели как about:blank. Без AI/сетевого сервиса, внешних ресурсов или host bridge. `Model::apply_source` отделяет временную renderer identity от restorable URL, stale site / bookmark / exception не сохраняется.
- `navigation/policy.rs`, CEF IO guard и `downloads/boundary.rs` формируют fail-closed внешнюю границу. WS/WSS и встроенные renderer resources разрешаются только по назначению; file/UNC/custom OS scheme не передаются оболочке. `app/external.rs` — единственная внешняя запускаемая программа, fixed system Explorer, только проверенная папка завершённой загрузки после клика. Не заявляется защита от неизвестных engine/local CVE.
- `window/shortcuts.rs`, `feedback.rs`, native focus/pagination: exact modifiers, no destructive repeats, F6/Tab exit chrome focus, 200 bookmark controls на странице без потери данных, exact URL identity. Tab controls сохраняются по ключу, title/audio-only не relayout; unchanged download rows сохраняют HWND и cached caption; новый active admission limit защищает от неограниченных записей.
- `vendor/cef-i686`: оригинальные raw cef-dll-sys unchanged, regenerated wrapper с exact stdcall ABI из upstream CEF-rs и license/provenance; x64 использует stock crate. Native x86 и x64 проверяются раздельно; источники не требуют ChatGPT/Dot/account.
