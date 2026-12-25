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


## beta.3 native regression phases

- `-Extended -Downloads -SessionRestart`: base native tabs and hash; paced 16 MiB download pause/resume/cancel and cleanup; actual process restart from persisted isolated profile with only active tab loading, bookmarks/settings preserved.
- `-Media`: separate fresh profile/loopback fixture, trusted UIA user activation of a synthetic local WAV, page timeline and visibility through tab switching/minimize/overlap with paced CEF download; exact test-owned process tree memory snapshots. No injected JS/autoplay override, no sound-device or YouTube claim.
- `rustc --edition 2024 --test qa/window-layout-tests.rs -o layout-tests`: independent pure geometry regression.
- `python -B -m unittest discover -s qa -p 'test_*fixture.py' -v`: combined HTTP fixture protocol tests.

Actual results must be read from the matching GitHub Actions run. Never mark unavailable native UIA or phase as pass.
