# Video observation timestamp correction (offline QA only)

Base: tested main `6047be3945b21d6d9b1f495fe2ecc282be22e2ac`, exact original `qa/video-probe.ps1` Git blob `869a7b30e1ed43881a2af9ca8f396a7d959e650f`. Patch changes only the observation timestamp conversion and adds an offline regression; the native frame/timeline proof thresholds, URLs, media payload, and browser behavior are unchanged. No native rerun of the corrected script is claimed.

PowerShell 7.5+ can deserialize ISO strings to typed DateTime. Calling `DateTime.Parse($row.time_utc)` on a typed value coerced it through a locale-dependent string and truncated fractions, producing negative launch-relative observations. The new helper handles DateTime/DateTimeOffset directly and validates explicit ISO string timestamps via invariant DateTimeOffset parsing. It rejects ambiguous, negative and out-of-bounded-phase values before rounding. It preserves support for older pwsh versions whose JSON reader returns strings.

Raw evidence-only ZIPs from actual verified native CI, checked against official GitHub artifact server digests:
- x64 run 51821053407, artifact 17862845996, ZIP SHA256 `383294f4e56d952c7891f1e18c98e5ebe8c66a26ee5d1f8e85c278ec0c2bbcbc`, JSONL member `ChromeRust-QA-Video-841c71107bf24c77884ec2098490ec0d/requests.jsonl`, member SHA256 `73270d47324b3ca1978013f26170bef6cd650e6a8b5147169a425925b8ce64d3`.
- x86 run 51821053442, artifact 17861629032, ZIP SHA256 `1a3effc2f21a8a8d567836e386592233293ca99e60f5accc500fdae05684bd49`, JSONL member `ChromeRust-QA-Video-143fb4c3ac4f44118d3c538b1b49db6b/requests.jsonl`, member SHA256 `935511b309ee2a9637273e26b82ff6e323f43491471d2828478a7dc5b217f04e`.

Independent Python ISO subtraction and replay with fixed PowerShell helper (both default typed JSON and explicit DateKind String) use the first local HTML page GET request-start receipt for each A/B stream and the earliest matching non-paused, visible 1280x720 frame-event receipt by sequence. These are server observation timestamps on the same local fixture, not decoder timestamps or launch times:
| arch/stream | page GET start UTC | first observed frame receipt UTC | result |
|---|---|---|---:|
| x64/a | 17:27:31.862890 | 17:27:32.003493 | 140.6 ms |
| x64/b | 17:27:35.179431 | 17:27:35.240404 | 61.0 ms |
| x86/a | 17:28:08.388434 | 17:28:08.496577 | 108.1 ms |
| x86/b | 17:28:11.572229 | 17:28:11.640196 | 68.0 ms |

The original launch/phase start timestamp is not present in the raw JSONL. It cannot be recovered exactly, and the defective old launch-relative numbers must not be used. No YouTube, hardware decode, FPS, comparative performance, or real startup timing claim follows from these local receipts.

Local regression command: `pwsh -NoProfile -File qa/test-video-timing.ps1` (synthetic typed/string/rejection cases), optional `-EvidenceDirectory /path/to/evidence` to replay the two exact local ZIPs. All passed with official PowerShell 7.7.1 offline. No executable/artifact binary was downloaded or executed by this correction.
