# Chrome-Rust CEF beta.3 — проверки и границы

Основа: опубликованный beta.2, commit 6a915335556e1dd1bd9eaf9c8c2beec7920dd41f. На beta.2 реально прошли два Windows CI с оригинальным CEF 158.0.7, native x64 MSVC build, 237 runtime files, окно/JSON/HTTP, две вкладки, переключение, локальный download 1 MiB SHA256, нормальная сессия и выход. Это история предыдущей версии.

## Beta.3 локально
- 58/58 Linux Rust unit tests (включая lifecycle, navigation, storage, downloads, resource policy).
- 17/17 loopback fixture protocol tests (контролируемые WAV и paced 16 MiB downloads).
- 5/5 чистых layout tests (72–288 DPI и узкие/широкие окна; 1456 toolbar, 2096 tab и 25 compact address test states).
- Linux Clippy и Windows x64 API Clippy с cef/dox (без нативной линковки), Rustfmt. Эти проверки не создают Windows EXE.
- PowerShell AST: 11 scripts и 10 workflow blocks, Bash syntax: 17 blocks; 3 C# QA declaration modules compiled using official parser. Native Windows runtime still requires CI.
- Beta.2 Setup exact SHA256 8e58a7bca3289eb00ec785279529c673663169fbaa1cc2bc9f01dcc0927bb38a actually passed interactive install→installed CEF native smoke 7/7→interactive uninstall, markers intact (run 51808515127). This is historical beta.2 evidence, not beta.3 proof.

## Native Windows CI
Actual latest result: [Actions](https://github.com/ytkajjj-lang/CHROME-RUST/actions). Candidate publication gates require compile/link of actual CEF, verify runtime manifest, isolated native window/JS startup, tabs/navigation/1MiB download normal exit, paced 16MiB native pause/resume/cancel checks, actual same-profile session restart with lazy inactive tab, and separate genuine local media gesture/timeline/visibility/download overlap test. If media automation cannot produce a trusted activation or test fails, report that rather than relaxing sandbox/autoplay or substituting a fake result. Evidence files are isolated fixture logs, no personal profile.

## Не проверено по умолчанию
Ручная видимая отрисовка/читабельность каждой DPI, Narrator, физический звук, YouTube/account/DRM, реальные CPU/RAM/FPS 8GB GTX1050Ti с игрой, длительная работа, licensed codecs. Tailored Windows runner memory snapshots are only phase-specific test process private/working-set. Never extrapolate them to target PC.

Beta release is not a stable browser guarantee. Actual results, current code and assets are always verifiable from the corresponding CI commit/release.
