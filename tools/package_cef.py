#!/usr/bin/env python3
"""Create a verified CEF Windows x64 runtime directory from a real Rust DLL."""
import argparse
import json
from pathlib import Path
import shutil
import struct
import tempfile

from prepare_cef import (
    ARCHIVE, ARCHIVE_SHA1, ARCHIVE_SHA256, ARCHIVE_SIZE, CEF_VERSION,
    RUNTIME_FILES, digest_file, resolve_normalized, walk_archive
)

APP_EXPORT = "RunWinMain"
APP_NAME = "chrome-rust"

def inspect_pe(path, *, dll, export=None):
    """Read PE headers and, when requested, verify a real non-forwarder code export."""
    if not path.is_file():
        raise ValueError(f"Missing executable image: {path}")
    size = path.stat().st_size
    with path.open("rb") as f:
        def read(offset, length):
            if offset < 0 or length < 0 or offset + length > size:
                raise ValueError("Invalid PE offset")
            f.seek(offset)
            data = f.read(length)
            if len(data) != length:
                raise ValueError("Truncated PE image")
            return data
        def u16(off): return struct.unpack("<H", read(off, 2))[0]
        def u32(off): return struct.unpack("<I", read(off, 4))[0]
        if read(0, 2) != b"MZ":
            raise ValueError("Not a PE executable (MZ header missing)")
        pe = u32(0x3c)
        if read(pe, 4) != b"PE\0\0":
            raise ValueError("Not a PE executable (PE header missing)")
        coff = pe + 4
        if u16(coff) != 0x8664:
            raise ValueError("PE target is not Windows AMD64")
        nsections = u16(coff + 2)
        optional_size = u16(coff + 16)
        flags = u16(coff + 18)
        optional = coff + 20
        if not 0 < nsections <= 96 or optional_size < 112 or u16(optional) != 0x20b:
            raise ValueError("Invalid PE32+ optional header")
        if not flags & 2 or bool(flags & 0x2000) != dll:
            raise ValueError("PE is not executable or has incorrect DLL/EXE type")
        sections = []
        section_base = optional + optional_size
        for i in range(nsections):
            p = section_base + i * 40
            virtual_size, rva, raw_size, raw_offset = struct.unpack("<IIII", read(p + 8, 16))
            chars = u32(p + 36)
            if raw_size and raw_offset + raw_size > size:
                raise ValueError("Truncated PE section")
            sections.append((rva, max(virtual_size, raw_size), raw_offset, raw_size, chars))
        def locate(rva, count):
            for start, vsize, raw, rsize, chars in sections:
                delta = rva - start
                if 0 <= delta and delta + count <= vsize and delta + count <= rsize:
                    return raw + delta, chars
            raise ValueError("PE RVA not backed by a section")
        if export:
            if optional_size < 120 or u32(optional + 108) < 1:
                raise ValueError("PE has no export directory")
            er, es = u32(optional + 112), u32(optional + 116)
            if not er or es < 40:
                raise ValueError("PE has no export directory")
            ep, _ = locate(er, 40)
            fn_count, name_count, fn_rva, name_rva, ord_rva = struct.unpack("<IIIII", read(ep + 20, 20))
            if not 0 < name_count <= 65536 or not 0 < fn_count <= 65536:
                raise ValueError("Invalid PE export counts")
            names, _ = locate(name_rva, name_count * 4)
            ordinals, _ = locate(ord_rva, name_count * 2)
            functions, _ = locate(fn_rva, fn_count * 4)
            for i in range(name_count):
                nr = u32(names + 4 * i)
                np, _ = locate(nr, 1)
                name = read(np, min(512, size - np)).split(b"\0", 1)[0]
                if name != export.encode("ascii"):
                    continue
                ordinal = u16(ordinals + 2 * i)
                if ordinal >= fn_count:
                    raise ValueError("Invalid export ordinal")
                fr = u32(functions + 4 * ordinal)
                if not fr or er <= fr < er + es:
                    raise ValueError("RunWinMain is a missing/forwarded export")
                _, chars = locate(fr, 1)
                if not chars & 0x20000000:
                    raise ValueError("RunWinMain does not resolve to executable code")
                return
            raise ValueError(f"PE missing required named export: {export}")

def copy_checked(source, dest, expected):
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, dest)
    if dest.stat().st_size != expected["size"] or digest_file(dest) != expected["sha256"]:
        raise ValueError(f"Copy verification failed: {dest.name}")

def package(cache, app_dll, output, archive=None):
    cache, app_dll, output = Path(cache).resolve(), Path(app_dll).resolve(), Path(output).resolve()
    if output.exists():
        raise ValueError(f"Output already exists; refusing overwrite: {output}")
    inspect_pe(app_dll, dll=True, export=APP_EXPORT)
    app_hash = digest_file(app_dll)
    flat = resolve_normalized(cache)
    archive = Path(archive).resolve() if archive else cache / ARCHIVE
    trusted = walk_archive(archive, flat)
    inspect_pe(flat / "bootstrap.exe", dll=False)
    for vendor in [p for p in RUNTIME_FILES if p.endswith(".dll")]:
        inspect_pe(flat / vendor, dll=True)
    output.parent.mkdir(parents=True, exist_ok=True)
    stage = Path(tempfile.mkdtemp(prefix=".chrome-rust-package-", dir=output.parent))
    try:
        for rel in RUNTIME_FILES:
            dest_name = f"{APP_NAME}.exe" if rel == "bootstrap.exe" else ("LICENSE-CEF.txt" if rel == "LICENSE.txt" else rel)
            copy_checked(flat / rel, stage / dest_name, trusted[rel])
        for rel in sorted(p for p in trusted if p.startswith("locales/")):
            if not rel.endswith(".pak"):
                raise ValueError(f"Unexpected locale component: {rel}")
            copy_checked(flat / rel, stage / rel, trusted[rel])
        shutil.copyfile(app_dll, stage / f"{APP_NAME}.dll")
        if digest_file(stage / f"{APP_NAME}.dll") != app_hash:
            raise ValueError("Application DLL changed while packaging")
        repo_license = Path(__file__).resolve().parents[1] / "LICENSE"
        shutil.copyfile(repo_license, stage / "LICENSE-CHROME-RUST.txt")
        manifest = {
            "cef_version": CEF_VERSION,
            "cef_archive": {"name": ARCHIVE, "bytes": ARCHIVE_SIZE,
                            "sha1": ARCHIVE_SHA1, "sha256": ARCHIVE_SHA256},
            "sandbox": "official CEF bootstrap; matching client DLL",
            "files": {p.relative_to(stage).as_posix(): {"bytes": p.stat().st_size, "sha256": digest_file(p)}
                      for p in sorted(stage.rglob("*")) if p.is_file()},
        }
        (stage / "SHA256SUMS.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")
        if output.exists():
            raise ValueError("Output appeared while packaging")
        stage.rename(output)
    finally:
        if stage.exists():
            shutil.rmtree(stage)
    print(f"Packaged verified runtime: {output}")
    print(f"Application DLL SHA256: {app_hash}")

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", required=True, type=Path)
    parser.add_argument("--app-dll", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--archive", type=Path)
    args = parser.parse_args()
    try:
        package(args.cache, args.app_dll, args.output, args.archive)
    except (OSError, ValueError, struct.error) as err:
        parser.exit(1, f"CEF packaging failed: {err}\n")

if __name__ == "__main__":
    main()
