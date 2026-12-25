# CEF-rs 158.1.1, Win32-only ABI repair

This is a minimal, Windows-i686-only source subset of the upstream CEF-rs project,
licensed Apache-2.0 OR MIT. Exact upstream licenses are included. Chrome-Rust
uses the upstream MIT license in its runtime attribution. This derivative is not
an official upstream release; all non-i686 platforms still use the published cef
crate, unchanged. No Chromium/C++ SDK code or binary is modified.

Upstream VCS commit: https://github.com/tauri-apps/cef-rs/tree/6c4b3df07387a600a2dc77e0a8cf2f4c87cdcb46
Published crate: cef 158.1.1+158.0.7, CEF 158.0.7 from the official Spotify CEF builds.
Raw cef-dll-sys i686 bindings are the exact published registry crate; they were not edited.
The raw binding file and the published wrapper initially matched the exact source
archive byte for byte. Hashes are recorded in provenance/SHA256SUMS.json.

## Why this exists

The released official wrapper generator discards non-C callback fields. Win32
CEF_CALLBACK is stdcall in the genuine generated raw i686 AST; the 64-bit C
ABI wrapper worked, but the official i686 wrapper omitted its callback methods
and used C-ABI Rust refcount callbacks incompatible with the raw pointers.
The upstream-repair patch accepts C/stdcall fields, preserves the original
per-field AST ABI in each generated callback, and gives the four handwritten
refcount callbacks the exact target-specific ABI. Global C-exported APIs and
raw layouts stay unchanged. No x64 layouts were copied, no function pointers
are cast to suppress an ABI mismatch.

The i686 generated file is unmodified generator output, 62,237 lines.
The remaining copied support modules are the corresponding upstream published
crate source; only rc.rs has ABI repair. lib.rs and bindings/mod.rs restrict
this subset to x86 Windows, omitting feature-gated utilities and other target
bindings, and Cargo.toml declares the same raw CEF ABI crate for this target.
The path package is named chrome-rust-cef-i686 to keep the registry cef used on
x64 separate.

## Reproduce

1. Download the exact upstream source tarball:
   https://codeload.github.com/tauri-apps/cef-rs/tar.gz/6c4b3df07387a600a2dc77e0a8cf2f4c87cdcb46
   Verify against provenance/SHA256SUMS.json and extract in a new directory.
2. Apply provenance/abi-aware-generator.patch with patch -p1.
   The workspace member reduction only avoids resolving unrelated examples
   while building the official update-bindings executable.
3. Copy provenance/generator.Cargo.lock to Cargo.lock in the extracted source.
4. With Rust 1.101.0/rustfmt, run:
   cargo run --locked -p update-bindings -- -t i686-pc-windows-msvc
   Do not add -b or -d: it uses the checked-in official raw i686 AST, no SDK
   installation, Clang bindgen, downloads of CEF SDK, or raw regeneration.
5. Check SHA-256 of raw sys/src/bindings/i686_pc_windows_msvc.rs,
   generated cef/src/bindings/i686_pc_windows_msvc.rs and cef/src/rc.rs
   against provenance/SHA256SUMS.json. Copy the two repaired wrapper files.

Verified locally: the actual Chrome-Rust app target passes i686 CEF/dox Clippy
against this exact vendor and official raw registry bindings. This proves native
pointer signatures compile without casts and does not prove a linked or running
Windows browser. Separate native Windows x86 (WOW64) CI with official bootstrap,
PE32/export validation, real local smoke and interactive installer QA remains
mandatory; physical 32-bit Windows OS testing is not claimed.
