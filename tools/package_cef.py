#!/usr/bin/env python3
"""Create a verified CEF Windows runtime directory from a matching x86 or x64 Rust DLL."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import struct
import tempfile
import tomllib

from prepare_cef import (
    CEF_VERSION, DISTRIBUTIONS, distribution, runtime_files,
    digest_file, resolve_normalized, walk_archive
)

APP_EXPORT = "RunWinMain"
APP_NAME = "chrome-rust"

def inspect_pe(path, *, dll, export=None, arch="x64"):
    """Read PE headers and, when requested, verify a real non-forwarder code export."""
    dist = distribution(arch)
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
        if u16(coff) != dist.machine:
            raise ValueError(f"PE target is not Windows {dist.architecture}")
        nsections = u16(coff + 2)
        optional_size = u16(coff + 16)
        flags = u16(coff + 18)
        optional = coff + 20
        # PE32 has BaseOfData and 32-bit image/stack/heap fields; directory
        # count/export offsets differ from PE32+ (AMD64).
        count_offset, directory_offset = (92, 96) if arch == "x86" else (108, 112)
        if not 0 < nsections <= 96 or optional_size < directory_offset or u16(optional) != dist.pe_magic:
            raise ValueError(f"Invalid PE optional header for {dist.architecture}")
        read(optional, optional_size)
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
            if optional_size < directory_offset + 8 or u32(optional + count_offset) < 1:
                raise ValueError("PE has no export directory")
            er, es = u32(optional + directory_offset), u32(optional + directory_offset + 4)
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
                # The export name must terminate in file-backed bytes of its
                # section, never reach through another section or EOF.
                cap = next(min(512, vsize - (nr - start), rsize - (nr - start))
                           for start, vsize, raw, rsize, _ in sections
                           if 0 <= nr - start < min(vsize, rsize) and raw + nr - start == np)
                name, nul, _ = read(np, cap).partition(b"\0")
                if not nul:
                    raise ValueError("Unterminated PE export name")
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

def validate_brand_icon(path):
    if not path.is_file() or path.is_symlink() or path.stat().st_size > 4 * 1024 * 1024:
        raise ValueError("Missing or unsafe host-owned brand.ico")
    data = path.read_bytes()
    if len(data) < 6:
        raise ValueError("Truncated ICO header")
    reserved, image_type, count = struct.unpack_from("<HHH", data)
    if reserved != 0 or image_type != 1 or not 1 <= count <= 16 or len(data) < 6 + 16 * count:
        raise ValueError("Invalid host ICO directory")
    for n in range(count):
        size, offset = struct.unpack_from("<II", data, 6 + 16*n + 8)
        if not size or offset < 6 + 16 * count or offset + size > len(data):
            raise ValueError("ICO image exceeds file")
    return {"size": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def package(cache, app_dll, output, archive=None, arch="x64"):
    dist = distribution(arch)
    required_runtime = runtime_files(arch)
    repo = Path(__file__).resolve().parents[1]
    app_version = tomllib.loads((repo / "Cargo.toml").read_text(encoding="utf-8-sig"))["package"]["version"]
    brand = repo / "src/window/brand.ico"
    brand_info = validate_brand_icon(brand) if brand.exists() or app_version in {"0.1.0-beta.4", "0.1.0-beta.5", "0.1.0-beta.6", "0.1.0-beta.7"} else None
    cache, app_dll, output = Path(cache).resolve(), Path(app_dll).resolve(), Path(output).resolve()
    if output.exists():
        raise ValueError(f"Output already exists; refusing overwrite: {output}")
    inspect_pe(app_dll, dll=True, export=APP_EXPORT, arch=arch)
    app_hash = digest_file(app_dll)
    flat = resolve_normalized(cache, arch)
    archive = Path(archive).resolve() if archive else cache / dist.archive
    trusted = walk_archive(archive, flat, arch=arch)
    inspect_pe(flat / "bootstrap.exe", dll=False, arch=arch)
    for vendor in [p for p in required_runtime if p.endswith(".dll")]:
        inspect_pe(flat / vendor, dll=True, arch=arch)
    output.parent.mkdir(parents=True, exist_ok=True)
    stage = Path(tempfile.mkdtemp(prefix=".chrome-rust-package-", dir=output.parent))
    try:
        for rel in required_runtime:
            dest_name = f"{APP_NAME}.exe" if rel == "bootstrap.exe" else ("LICENSE-CEF.txt" if rel == "LICENSE.txt" else rel)
            copy_checked(flat / rel, stage / dest_name, trusted[rel])
        for rel in sorted(p for p in trusted if p.startswith("locales/")):
            if not rel.endswith(".pak"):
                raise ValueError(f"Unexpected locale component: {rel}")
            copy_checked(flat / rel, stage / rel, trusted[rel])
        shutil.copyfile(app_dll, stage / f"{APP_NAME}.dll")
        if digest_file(stage / f"{APP_NAME}.dll") != app_hash:
            raise ValueError("Application DLL changed while packaging")
        repo_license = repo / "LICENSE"
        shutil.copyfile(repo_license, stage / "LICENSE-CHROME-RUST.txt")
        # Both x64 registry cef-rs and the i686 source subset use upstream's
        # dual-licensed bindings. Choose MIT and preserve the original notice.
        cef_rs_license = repo / "vendor/cef-i686/LICENSE-MIT"
        if app_version in {"0.1.0-beta.4", "0.1.0-beta.5", "0.1.0-beta.6", "0.1.0-beta.7"} or cef_rs_license.exists():
            expected_license = "968a067d2458015543add393bbde51ef3f330ea122cf7b3380ea62e5a8945aee"
            if not cef_rs_license.is_file() or digest_file(cef_rs_license) != expected_license:
                raise ValueError("Missing or altered upstream CEF-rs MIT license")
            copy_checked(cef_rs_license, stage / "LICENSE-CEF-RS-MIT.txt",
                         {"size": cef_rs_license.stat().st_size, "sha256": expected_license})
        if brand_info is not None:
            copy_checked(brand, stage / "brand.ico", brand_info)
        manifest = {
            "cef_version": CEF_VERSION,
            "app_version": app_version,
            "architecture": dist.architecture,
            "rust_target": dist.rust_target,
            "cef_archive": {"name": dist.archive, "bytes": dist.archive_size,
                            "sha1": dist.archive_sha1, "sha256": dist.archive_sha256},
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
    parser.add_argument("--arch", choices=DISTRIBUTIONS, default="x64")
    args = parser.parse_args()
    try:
        package(args.cache, args.app_dll, args.output, args.archive, args.arch)
    except (OSError, ValueError, struct.error) as err:
        parser.exit(1, f"CEF packaging failed: {err}\n")

if __name__ == "__main__":
    main()
