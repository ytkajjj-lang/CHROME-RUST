# Isolated smoke QA

These tests use only an HTTP server bound to 127.0.0.1 with an ephemeral port. No external traffic or personal profile is needed. The WAV is a quiet deterministic sine test tone, not microphone audio. Test downloads are synthetic byte sequences. The fixture intentionally has no external content.

## Protocol test (Linux or Windows)

From the repository root:

```sh
python3 -B -m unittest discover -s qa -p 'test_fixture.py' -v
```

This tests the HTTP fixture only, not the browser.

## Actual Windows executable

Build using the installed MSVC Rust stable, Visual Studio Build Tools, Windows SDK, Python, CMake and Ninja. Run from an x64 Developer PowerShell: `./BUILD-WINDOWS.ps1`. The output is a **directory** containing the CEF sandbox bootstrap (chrome-rust.exe), matching application DLL, bundled CEF 158.0.7, locale/resources and SHA256SUMS.json. Keep the whole directory together. No Edge/WebView2 runtime is required. A cross-target typecheck on Linux does not verify actual GUI, media or downloads.

Prerequisites: Python 3, Windows PowerShell, verified complete CEF bundle from BUILD-WINDOWS.ps1. Native smoke must be run during an approved desktop QA session; it opens the EXE. From root:

```powershell
.\qa\smoke-windows.ps1 -Exe .\dist\Chrome-Rust-windows-x64\chrome-rust.exe
.\qa\smoke-windows.ps1 -Exe .\dist\Chrome-Rust-windows-x64\chrome-rust.exe -Manual
```

The script first validates the adjacent bundle against its pinned CEF archive metadata and SHA256SUMS.json. It allocates fresh temporary profile/download directories, starts a local fixture, and launches the EXE with `--profile-dir`, `--download-dir`, `--start-url`. The app must honor **all three** flags. Do not run until code review confirms the app's flags redirect all persisted data and the CEF root cache and cache directories; the user's actual ChromeRust profile must not be used. The basic smoke passes only if the owned process has a main window, fixture logs completed local /one GET and renderer JavaScript callback, the app exits 0 after normal close, and isolated active session is saved. It does not prove rendered pixels or interactions. No automatic foreground input injection. On failure it terminates only the owned browser/fixture PID after normal-close attempt; evidence stays in the printed directory.

### Native controls automation (isolated session)
`./qa/smoke-windows.ps1 -Exe <bundle>/chrome-rust.exe -Extended -StartupSeconds 120` exercises the process-owned native controls only. It opens a second tab, uses its real address edit to navigate to Two, switches both tabs, starts a local CEF download, verifies the downloaded file SHA256, closes the second tab and checks the first tab remains. The basic smoke checks normal exit and session persistence next. The helper uses documented window messages only on exact HWNDs owned by the launched browser, never global keys. It does not claim clickable webpage links, audio or visible pixel quality. The actual CI result determines success.

### Manual UI acceptance (isolated session)

Use the fixture URL shown by the script. Record outcomes, timestamps, CEF runtime version from SHA256SUMS.json, OS, window screenshots without personal content and actual EXE SHA. Mark any unavailable feature NOT IMPLEMENTED or NOT RUN, never pass it by assumption.

- Paint: Fixture One marker visible in actual browser window; verify navigation to Two, Redirect to Two (actual URL), Back/Forward, reload, Cyrillic address, title. Keep all requests local; do not enter external search queries.
- Tabs: open another tab; navigate to Two, switch to One, verify each history/title/page remains independent. Close/reopen tab and check behavior; close-last exits if specified.
- Audio: open /media; manually press Play; note playback counter and time, then switch to second tab for five seconds and return. Confirm local tone continues only if the system is already audible; never unmute. Compare counter and request log play/tick/visibility rows, or mark audio output unverified. Pause tone; test suspend/discard if implemented, checking restore semantics and no crash.
- Downloads: click 1 MiB download; verify status in download panel and compare local file SHA256 against manifest. Click paced 16 MiB download, pause/resume/cancel separately while not interfering with other browser windows. Confirm status, speed, and completed hash when appropriate. Range requests are captured in fixture log. Cancel behavior may leave partial files depending on documented CEF download semantics; record actual behavior.
- Blocker: /block-test makes two separate inert GIF requests. With blocker disabled expect both records; if app supports a test-only local rule, block /blocked.gif and reload. Expect /allowed.gif still arrives and /blocked.gif not requested; add site exception and reload. No external ad site necessary.
- Session: bookmark local One, leave two tabs with Two active, close normally. To test reopen, retain the exact QA profile and fixture port. Basic harness terminates fixture after exit so use a separate manually maintained fixture process and the same profile/download dirs for both launches. Check tab order and which pages are initially requested; confirm bookmark persists. Do not substitute user's normal profile.
- Exit: close the browser normally, assert 0 exit, verify only test-owned windows/processes were closed. Test data remains in the temporary QA folder. Inspect request log and manifest before deciding cleanup.

Use `Get-FileHash -Algorithm SHA256 <QA downloads path>` for file verification; do not use a file selected outside the printed QA directory.

## Fixture log interpretation

`requests.jsonl` contains known route names, statuses, planned byte counts, range coordinates, completed and sent counts, plus validated synthetic audio timeline events. No cookies, headers, arbitrary path or query contents are recorded. Request completion means bytes were written to the connection; the local /render-ready callback additionally demonstrates page JavaScript and DOM execution. Neither proves pixel-level rendering or download integrity.

## Current execution status

Protocol tests can be run on Linux. Windows smoke is **NOT RUN** until a Windows host with complete CEF bundle is connected and an actual isolated execution succeeds.


## beta.4 native regression phases

For the separately verified x86 bundle add `-Architecture x86`. The smoke validates the pinned x86 CEF hash, manifest target and PE machine of bootstrap/application/CEF DLLs; hosted Windows checks the actual process is WOW64 via IsWow64Process2. Native x86 on a true 32-bit Windows device is not established by WOW64 CI. x64 and x86 have independent workflows and artifact names.

- `-Extended -Downloads -SessionRestart`: base native tabs and hash; paced 16 MiB download pause/resume/cancel and cleanup; actual process restart from persisted isolated profile with only active tab loading, bookmarks/settings preserved.
- `-Media`: fresh isolated profile, trusted native UIA activation of nonlooping 240-second local PCM test tone. Requires at least 25 seconds of real timeline advancement separately while another tab is active, during a paced 32 MiB local download (nominal 51 seconds, verified SHA256), and while the host is minimized. Checks owned native state throughout; no DOM injection or autoplay override. Restores original one-tab state only after new HTTP/renderer callback and exact committed autosave.
- `-History`: fresh profile verifies absent history file before consent, explicit exact owned native enable/clear/disable dialogs, query/fragment removed from successful main-frame history URLs, local 404 excluded, exact redacted native row reopens One, empty enabled clear and empty disabled tombstone, and persisted opt-out after actual process restart. Session/cookies/cache are not implied to be deleted.
- `-Settings` (disposable hosted Windows CI only): opens the owned native Settings gear and checks startup updates are off by default, performs the real official-repository manual check, verifies explicit opt-in modal and persistence, restarts with automatic check enabled, disables and restarts again to confirm no automatic check. A terminal explicit check error is an honest network outcome, never reported as a successful response; verified release button is only inspected, never activated. No installer is downloaded/launched by QA.
- Mandatory `qa/video-probe.ps1`: uses two SHA-256-pinned local silent synthetic 720p30 VP9 clips, observes actual native CEF foreground frame callbacks and media timeline progression during cold start and warm same-tab navigation. No FFmpeg needed on Windows; missing/changed clips or renderer proof failure fail CI. No external media, YouTube, GPU decode, FPS or internet performance claim.
- Memory and CPU evidence: interval-begin/end root+descendant private bytes, working set bytes, CPU ticks, PID/creation-time-checked identities. CPU sum covers only processes matched at both snapshots (transient identities excluded); one-core percent can exceed 100. Single CI samples, not performance savings or user-PC metrics.
- Optional hosted-CI diagnostic checks only test-owned PID + creation time, CEF subprocess type and owner-filtered Windows GPU Engine 3D/VideoDecode samples. Unavailable counters are explicitly reported. Presence of a GPU subprocess or counter does not prove video decoding; local fixture is PCM, no physical GPU or external media claim.
- Best-effort native HWND-only PrintWindow captures in disposable hosted Windows CI of the fixture One and playable media window. Flat/hung/unavailable capture is recorded as unavailable, never replaced with a desktop screenshot. Actual PNGs may omit compositor content; no guaranteed visual assertion. No physical audio output, YouTube, FPS or DRM test.
- `rustc --edition 2024 --test qa/window-layout-tests.rs -o layout-tests`: independent pure geometry regression.
- `python -B -m unittest discover -s qa -p 'test_*fixture.py' -v`: combined HTTP fixture protocol tests.

Actual results must be read from the matching GitHub Actions run. Never mark unavailable native UIA or phase as pass.

### Harmless native navigation-policy QA

`-Security` runs only in disposable hosted Windows CI. Uses the unregistered inert marker URI and a nonexistent local file within its fresh temporary QA folder. Trusted owned UIA clicks exercise page navigation and inert popup; exact owned address attempts verify explicit rejection. The same renderer supplies fresh local receipts, the committed HTTP session and owned tab/top-level-window counts remain unchanged, no marker file or download appears, and ordinary loopback HTTP navigation still works. No handler registration, OS launch, real external protocol, remote file path, protected or personal data, or universal malware-safety guarantee. Wire tests are separate from native execution.

The final beta.4 video proof uses two **pinned local synthetic** VP9 streams in `fixtures/` (ffprobe-confirmed silent 720p30, SHA-256); no FFmpeg is required on Windows and missing/corrupt fixtures fail rather than SKIP. New-tab proof inspects the actual local renderer search edit in the owned HWND, without network navigation or global input. Neutral blob and inert protocol/file security QA verifies stale address/session protection and continued local HTTP; this is not an exploit or malware test. Previous verified beta A/B is one same-runner sequential fixture comparison, not GPU or Internet speed assurance.

### Native long article / viewport regression (beta.5 candidate)

`./qa/smoke-windows.ps1 -Exe <bundle>/chrome-rust.exe -LongPage -StartupSeconds 120 [-Architecture x86]` is an isolated hosted-Windows-only gate. Two independent long 160-section local articles receive exact owned UIA form values and trusted fixture scroll clicks; no JS injection into websites or global input. Native owned container/child geometry is checked against fresh renderer viewport receipts while switching tabs, resizing compact/wide, opening/closing Downloads and Settings, F11 fullscreen/restore, and minimize/restore. The exact document IDs, same tab containers, scroll and synthetic form markers must survive, with no reload; the original local One page is restored before regular smoke normal exit and persistence. Evidence: `long-page-controls.json`, validated local request receipts and UIA subprocess logs. Two live native tabs, not a 30-tab or physical performance test; the portable placement test separately exercises 30. Existing `-Media` PCM/concurrent-download and video gates remain independent. Wire tests on Linux exercise only the deterministic protocol. Native status is NOT RUN until actual matching CI succeeds, including UIA; no fake pixel/CPU/FPS/GPU claim.


### Native profile-isolation regression (beta.5 candidate)

`-Privacy` is a separate disposable-hosted-Windows run. Two distinct isolated CEF profiles use benign boolean cookie markers; the test never reads cookie contents. It checks refusal then confirmed deletion and callback, retained second profile, first-profile restart, separate cache completion and connection diagnostics. Optional wire cache evidence and exact native DevTools caption association may explicitly remain NOT_PROVEN. CEF-confirmed actual local inspector association and normal owner shutdown with the inspector still open are required. Native result is in the matching CI. For Linux, see [LINUX-PREVIEW](../LINUX-PREVIEW.md) and its real X11 smoke workflow.

### Native keyboard boundary: manual acceptance, NOT_PROVEN by automation

The long article fixture exposes exactly two page-focusable controls: `Fixture form marker` (edit), then `Scroll fixture article` (button). Use only a verified bundle and fresh isolated QA profile/download folders on an approved Windows desktop. Start `python -B qa/long_page_fixture.py --ready-file <fresh ChromeRust-QA-guid directory>/manifest.json --log <same directory>/requests.jsonl`; use `base_url` and `long_page.a` from the generated manifest. Launch the verified `chrome-rust.exe --profile-dir <isolated profile> --download-dir <isolated downloads> --start-url <long_page.a>` manually. Never reuse a normal browser profile. Keep one tab, no open panels, and a wide normal window.

1. Physically click the fixture edit, then press and release Tab once. The page button must actually receive focus. Press Tab a second time: focus must visibly leave the page and land on the native `Fixture Long A` tab-title control (first enabled, visible chrome control).
2. Physically click the fixture edit again, then press and release Shift+Tab. Focus must actually leave the page and land on the native `Настройки (Ctrl+,)` gear (last enabled, visible chrome control with panels closed). Do not invoke that button.
3. Repeat after resize and after opening/closing Settings. Confirm the same address/document remains, both chrome targets remain reachable, no additional article GET/reload occurs, and normal close succeeds. Record actual focused control name/role/owner (optionally inspect the focus using Windows SDK Inspect in the isolated desktop), bundle SHA256, architecture and outcomes separately for forward/reverse. A focus ring or accessibility focus must be real, not inferred from callback code or the absence of a crash.

This is not a CI PASS: the existing owned UIA Value/Invoke operations are not keyboard traversal. [Microsoft's GetKeyboardState documentation](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getkeyboardstate) states that posting key messages does not change the receiving thread's keyboard state, so posting synthetic Shift and Tab messages is not a reliable reverse traversal test. No global input injection, cross-thread input attachment, or remote debugger workaround is used. Mark both directions NOT_PROVEN until this native manual case or an equivalently trustworthy scoped test actually succeeds.

**Manual held-resize and real DPI acceptance (NOT_PROVEN):** on the same isolated long-page fixture, hold the window border and drag continuously before releasing. The article viewport must track the visible native container and the form/scroll marker must survive. With actual displays at different DPI, move the window between 100%, 125%, 150% and 200% when available; verify live child coverage, crisp icon/focus states, and no document reload. The automated SetWindowPos regression is not equivalent to this held native modal input or physical display test.

**Independent native gates:** `qa/run-native-phases.ps1` runs each of the eight required isolated regressions, including Privacy, LongPage and pinned VP9, even if an earlier phase fails. Any failed phase throws and prevents verified-package/installer publication. `native-phase-summary.json` and individual controlled fixture diagnostics identify the exact outcome. Visual captures for main chrome and settings use only the owned fixture HWND in dark/light themes at normal bounds and, when available, a requested 1920×1080 window. The prior bounds are restored; no desktop display-mode change, real monitor DPI proof or compositor guarantee. A failed/missing capture is UNAVAILABLE, not a mock replacement.

**Integrated native caption regression (Windows):** real owned BUTTON IDs 7/8/9, exact accessible captions, direct WM_NCHITTEST on known empty drag gap, tab and button hitboxes, retained resize edges, maximize/restore state and work-area bounds, owned minimize+restore, F11 hiding chrome then normal restore, and native close with persisted session/provider/theme. Physical mouse drag, OS keyboard Snap and hover Snap Layout flyout remain NOT_PROVEN (hover flyout not claimed). No synthetic global input.

**Minimize regression:** when the root is actually iconic the exact previously recorded container and live child are sampled repeatedly, and must retain the previous usable dimensions. After restore the same document, form and trusted scroll markers are mandatory. Never substitute DOM scroll injection or weaken state assertions.

### Required HD/4K video matrix (beta.6)

Both native Windows architecture workflows call `qa/video-probe.ps1 -Matrix` as a separate strict phase after the original 720p VP9 and PCM gates; failed media is not skipped. Each of four pinned original silent 1080p30/2160p30 VP9/AV1 sources must show exact intrinsic size, completed own HTTP response, real visible `requestVideoFrameCallback` advancement and media timeline (at least 30 observed presented/total frames and 2.5 seconds of continuous timeline). For each transition, a real second native tab is opened and navigated, the actual previous named tab is selected, and fresh corresponding frame receipts and the same page ID/one document GET verified. It is then closed via its exact native tab X, leaving one active loaded tab for comparable scoped CPU/private bytes/working set diagnostics. Each single-tab interval again requires actual progressing frames, not a sleep-only benchmark. Matching PID/creation-time CPU omits transient identities; it is one-core percent, not target system total CPU. Only fixture-local data are logged. The read-only actual owned Settings → Graphics/Video dialog is invoked after each interval, with strict decoder-name/boolean/report shape checks; known single-player CEF observation is `OBSERVED`, absent/ambiguous/incomplete data `NOT_PROVEN` (never claimed hardware). The actual dialog must open, dismiss normally, and original renderer must still advance after it; missing codec-specific decoder properties remain `NOT_PROVEN`, but the architecture-level gate requires at least one actual known decoder name for an unambiguous playing fixture; four fallback dialogs now fail. A source/autoplay error is matrix failure accompanied by bounded `canPlayType`/`MediaError.code` evidence, never automatic skip/codec override. Runtime `video-probe.json` for the matrix has `suite=matrix`; existing 720p report shape remains unchanged so previous-beta comparison selects only the old phase. All source clips combined <180 KiB (182,297 bytes), no external video/audio or FFmpeg at runtime. Background frame-receipt counts, document.hidden and continuous timeline observations while the next native video tab is active are descriptive only: throttling/no receipts never imply stopped media or constitute a separate playback gate. These are low-complexity synthetic decoder/correctness observations on hosted CI, not a 4K display/YouTube/game FPS/physical GPU benchmark.

### Beta.7: регрессия отдельной системной строки заголовка

В обязательной нативной фазе Settings для x64 и x86 проверяется реальный HWND: в восстановленном состоянии верх клиентской области в физических пикселях точно совпадает с верхом окна (даже +1 px — FAIL); боковые/нижняя рамки и системное меню сохраняются. Собственные кнопки находятся в первой строке (4 DIP). Проверяются изменение размера, нативные hit-test верхней границы и углов, системный modal menu, разворачивание/сворачивание и восстановление, F11 из обычного и максимизированного окна и обратное возвращение геометрии. Повторяется на Windows Server 2022 с тем же проверенным ZIP. Это не тест физического жеста, Snap-hover, всех конфигураций Win10/11 или реального смешанного DPI.

Снимки HWND (PrintWindow) и опциональный ограниченный снимок реально скомпонованной полосы только при подтверждённом foreground fixture на одноразовом GitHub runner — визуальные доказательства, а не автоматический PASS. Если не захвачено, это отмечается явно. На x64 старый опубликованный beta.6 ZIP с проверенным SHA-256 отдельно проходит диагностический отрицательный test; другой сбой не считается воспроизведением проблемы.
