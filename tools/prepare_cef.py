#!/usr/bin/env python3
"""Verify and normalize the exact official CEF Windows x64 distribution."""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import tarfile
import tempfile
from urllib.parse import quote, urlsplit
from urllib.request import urlopen

CEF_VERSION = "158.0.7+g8900448+chromium-158.0.8127.108"
CEF_SHORT_VERSION = "158.0.7"
ARCHIVE = f"cef_binary_{CEF_VERSION}_windows64_minimal.tar.bz2"
ARCHIVE_ROOT = ARCHIVE.removesuffix(".tar.bz2")
URL = "https://cef-builds.spotifycdn.com/" + quote(ARCHIVE)
ARCHIVE_SIZE = 181219954
ARCHIVE_SHA1 = "2b5634cb982bdac9463a161e009240fcb2601726"
ARCHIVE_SHA256 = "023833365c59078555fc083642083dfdd047213bc91f2fbf54074089bfc3e9af"
ARCHIVE_META = {"type": "minimal", "name": ARCHIVE, "sha1": ARCHIVE_SHA1}
# Actual pinned distribution names; include all locale packs, not a subset.
RUNTIME_FILES = (
    "bootstrap.exe", "chrome_elf.dll", "d3dcompiler_47.dll", "dxcompiler.dll",
    "libcef.dll", "vk_swiftshader.dll", "vk_swiftshader_icd.json", "vulkan-1.dll",
    "v8_context_snapshot.bin", "chrome_100_percent.pak", "chrome_200_percent.pak",
    "icudtl.dat", "resources.pak", "LICENSE.txt", "CREDITS.html",
)
BUILD_FILES = ("bootstrapc.exe", "libcef.lib", "CMakeLists.txt", "README.txt",
               "include/cef_version.h", "include/cef_api_versions.h")
ROOT_KEEP = {"CMakeLists.txt", "cmake", "include", "libcef_dll", "CREDITS.html", "LICENSE.txt", "README.txt"}
CHUNK = 1024 * 1024

def digest_file(path, algorithm="sha256"):
    h = hashlib.new(algorithm)
    with path.open("rb") as file:
        for chunk in iter(lambda: file.read(CHUNK), b""):
            h.update(chunk)
    return h.hexdigest()

def verify_archive(path):
    if not path.is_file() or path.stat().st_size != ARCHIVE_SIZE:
        raise ValueError(f"Incorrect CEF archive size: {path}")
    sha1, sha256 = hashlib.sha1(), hashlib.sha256()
    with path.open("rb") as file:
        for chunk in iter(lambda: file.read(CHUNK), b""):
            sha1.update(chunk); sha256.update(chunk)
    if sha1.hexdigest() != ARCHIVE_SHA1 or sha256.hexdigest() != ARCHIVE_SHA256:
        raise ValueError("CEF archive checksum mismatch; refusing extraction")
    return path

def obtain_archive(cache, local=None):
    if local is not None:
        return verify_archive(Path(local).resolve(strict=True))
    archive = cache / ARCHIVE
    if archive.exists():
        return verify_archive(archive)
    cache.mkdir(parents=True, exist_ok=True)
    fd, partial = tempfile.mkstemp(prefix=".cef-download-", dir=cache)
    os.close(fd)
    partial = Path(partial)
    try:
        size = 0
        with urlopen(URL, timeout=90) as response, partial.open("wb") as file:
            if urlsplit(response.geturl()).hostname != "cef-builds.spotifycdn.com":
                raise ValueError("Unexpected CEF CDN response origin")
            for chunk in iter(lambda: response.read(CHUNK), b""):
                size += len(chunk)
                if size > ARCHIVE_SIZE:
                    raise ValueError("CEF archive exceeds pinned size")
                file.write(chunk)
        verify_archive(partial)
        if archive.exists():
            return verify_archive(archive)
        partial.replace(archive)
        return archive
    finally:
        if partial.exists():
            partial.unlink()

def resolve_normalized(cache):
    cache = Path(cache).resolve()
    # Matches download-cef 3.0.1 and cef-dll-sys 158.1.1+158.0.7.
    return cache / CEF_SHORT_VERSION / "cef_windows_x86_64"

def mapped_member(member):
    name = member.name
    path = PurePosixPath(name)
    if (path.is_absolute() or "\\" in name or ":" in name or ".." in path.parts
            or not path.parts or path.parts[0] != ARCHIVE_ROOT
            or not (member.isfile() or member.isdir())):
        raise ValueError(f"Unsafe CEF archive entry: {name}")
    tail = path.parts[1:]
    if member.isdir() or not tail:
        return None
    if tail[0] in {"Release", "Resources"}:
        tail = tail[1:]
    elif tail[0] not in ROOT_KEEP:
        return None
    return PurePosixPath(*tail).as_posix() if tail else None

def validate_flat(root):
    root = Path(root)
    expected = (*RUNTIME_FILES, *BUILD_FILES, "locales/en-US.pak", "locales/ru.pak")
    for rel in expected:
        p = root / rel
        if not p.is_file() or p.is_symlink() or p.stat().st_size == 0:
            raise ValueError(f"CEF required file missing/unsafe: {rel}")
    for directory in ("cmake", "include", "libcef_dll", "locales"):
        p = root / directory
        if not p.is_dir() or p.is_symlink():
            raise ValueError(f"CEF directory missing/unsafe: {directory}")
    if json.loads((root / "archive.json").read_text(encoding="utf-8")) != ARCHIVE_META:
        raise ValueError("CEF archive.json does not match pinned distribution")
    version = (root / "include/cef_version.h").read_text(encoding="utf-8")
    if f'#define CEF_VERSION "{CEF_VERSION}"' not in version:
        raise ValueError("CEF version header mismatch")
    if len(list((root / "locales").glob("*.pak"))) != 220:
        raise ValueError("CEF locale pack count mismatch")

def walk_archive(archive, flat, *, extract=False):
    """Read trusted archive once. Verify exact normalized file bytes or write fresh staging."""
    verify_archive(archive)
    flat = Path(flat)
    if not extract:
        validate_flat(flat)
    files, seen = {}, set()
    expanded = 0
    with tarfile.open(archive, "r|bz2") as tar:
        for member in tar:
            mapped = mapped_member(member)
            expanded += member.size
            if expanded > 2_000_000_000:
                raise ValueError("CEF expanded size exceeds bound")
            if mapped is None:
                continue
            folded = mapped.casefold()
            if folded in seen:
                raise ValueError(f"Duplicate/case-colliding CEF entry: {mapped}")
            seen.add(folded)
            dest = flat.joinpath(*PurePosixPath(mapped).parts)
            if extract:
                dest.parent.mkdir(parents=True, exist_ok=True)
            elif (not dest.is_file() or dest.is_symlink()
                  or not dest.resolve().is_relative_to(flat.resolve())
                  or dest.stat().st_size != member.size):
                raise ValueError(f"Missing, unsafe, or altered CEF file: {mapped}")
            source = tar.extractfile(member)
            if source is None:
                raise ValueError("Unexpected CEF archive member")
            sha = hashlib.sha256()
            count = 0
            with source:
                out = dest.open("xb") if extract else None
                try:
                    for chunk in iter(lambda: source.read(CHUNK), b""):
                        sha.update(chunk); count += len(chunk)
                        if out is not None:
                            out.write(chunk)
                finally:
                    if out is not None:
                        out.close()
            if count != member.size:
                raise ValueError(f"Truncated CEF member: {mapped}")
            file_hash = sha.hexdigest()
            if not extract and digest_file(dest) != file_hash:
                raise ValueError(f"Altered CEF file: {mapped}")
            files[mapped] = {"size": count, "sha256": file_hash}
    if extract:
        (flat / "archive.json").write_text(json.dumps(ARCHIVE_META, indent=2), encoding="utf-8")
    validate_flat(flat)
    if not set(RUNTIME_FILES + BUILD_FILES).issubset(files):
        raise ValueError("Archive missing pinned required component")
    # Reject unexpected files in runtime directories to prevent accidental packaging.
    locale_set = {"locales/" + f.name for f in (flat / "locales").iterdir()}
    if locale_set != {p for p in files if p.startswith("locales/")}:
        raise ValueError("Unexpected locale files in normalized directory")
    return files

def prepare(cache, archive=None, verify_only=False):
    cache = Path(cache).resolve()
    if verify_only and archive is None and not (cache / ARCHIVE).is_file():
        raise ValueError("--verify-only requires an existing pinned archive")
    archive = obtain_archive(cache, archive)
    flat = resolve_normalized(cache)
    if flat.is_dir():
        files = walk_archive(archive, flat)
        print(f"Verified existing CEF tree: {flat} ({len(files)} official files)")
    else:
        if verify_only:
            raise ValueError("Normalized CEF tree does not exist")
        if flat.exists():
            raise ValueError("Normalized CEF path already exists and is not a directory")
        flat.parent.mkdir(parents=True, exist_ok=True)
        stage = Path(tempfile.mkdtemp(prefix=".cef-staging-", dir=flat.parent))
        try:
            files = walk_archive(archive, stage, extract=True)
            if flat.exists():
                raise ValueError("Normalized CEF destination appeared during preparation")
            stage.rename(flat)
        finally:
            if stage.exists():
                shutil.rmtree(stage)
        print(f"Prepared verified CEF tree: {flat} ({len(files)} official files)")
    print(f"CEF_PATH={cache}")
    return flat

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", required=True, type=Path, help="CEF_PATH parent")
    parser.add_argument("--archive", type=Path, help="Use an already downloaded pinned archive")
    parser.add_argument("--verify-only", action="store_true", help="Check existing archive and normalized tree without extraction/network")
    args = parser.parse_args()
    try:
        prepare(args.cache, args.archive, args.verify_only)
    except (ValueError, OSError, tarfile.TarError) as err:
        parser.exit(1, f"CEF preparation failed: {err}\n")

if __name__ == "__main__":
    main()
