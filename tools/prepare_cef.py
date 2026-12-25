#!/usr/bin/env python3
"""Verify and normalize the exact official CEF Windows distribution for x86 or x64."""
import argparse
from dataclasses import dataclass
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
@dataclass(frozen=True)
class Distribution:
    architecture: str
    cdn_arch: str
    cache_arch: str
    rust_target: str
    archive_size: int
    archive_sha1: str
    archive_sha256: str
    machine: int
    pe_magic: int

    @property
    def archive(self):
        return f"cef_binary_{CEF_VERSION}_{self.cdn_arch}_minimal.tar.bz2"

    @property
    def root(self):
        return self.archive.removesuffix(".tar.bz2")

    @property
    def url(self):
        return "https://cef-builds.spotifycdn.com/" + quote(self.archive)

    @property
    def archive_meta(self):
        return {"type": "minimal", "name": self.archive, "sha1": self.archive_sha1}

DISTRIBUTIONS = {
    "x64": Distribution("x64", "windows64", "cef_windows_x86_64", "x86_64-pc-windows-msvc",
        181219954, "2b5634cb982bdac9463a161e009240fcb2601726",
        "023833365c59078555fc083642083dfdd047213bc91f2fbf54074089bfc3e9af", 0x8664, 0x20b),
    # Published stable windows32 minimal archive from official Spotify CEF index;
    # full archive streamed and verified against its published SHA-1 before pinning SHA-256.
    "x86": Distribution("x86", "windows32", "cef_windows_x86", "i686-pc-windows-msvc",
        159212571, "4f98021859fadd4f649e563e9779fb674981ed65",
        "490853c442a2008a9e88c33ea05fbfa55d716a54254f2b526e3371961b65adcb", 0x014c, 0x10b),
}

def distribution(arch="x64"):
    try:
        return DISTRIBUTIONS[arch]
    except KeyError:
        raise ValueError(f"Unsupported CEF architecture: {arch}") from None

# Preserve historical/default x64 constants for existing tools and users.
ARCHIVE = DISTRIBUTIONS["x64"].archive
ARCHIVE_ROOT = DISTRIBUTIONS["x64"].root
URL = DISTRIBUTIONS["x64"].url
ARCHIVE_SIZE = DISTRIBUTIONS["x64"].archive_size
ARCHIVE_SHA1 = DISTRIBUTIONS["x64"].archive_sha1
ARCHIVE_SHA256 = DISTRIBUTIONS["x64"].archive_sha256
ARCHIVE_META = DISTRIBUTIONS["x64"].archive_meta
# Actual pinned distribution names; include all locale packs, not a subset.
RUNTIME_FILES = (
    "bootstrap.exe", "chrome_elf.dll", "d3dcompiler_47.dll", "dxcompiler.dll",
    "libcef.dll", "vk_swiftshader.dll", "vk_swiftshader_icd.json", "vulkan-1.dll",
    "v8_context_snapshot.bin", "chrome_100_percent.pak", "chrome_200_percent.pak",
    "icudtl.dat", "resources.pak", "LICENSE.txt", "CREDITS.html",
)
def runtime_files(arch="x64"):
    # The pinned windows32 distribution does not ship dxcompiler.dll.
    # Do not silently substitute the AMD64 binary or download one elsewhere.
    dist = distribution(arch)
    return RUNTIME_FILES if dist.architecture == "x64" else tuple(
        p for p in RUNTIME_FILES if p != "dxcompiler.dll")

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

def verify_archive(path, arch="x64"):
    dist = distribution(arch)
    if not path.is_file() or path.stat().st_size != dist.archive_size:
        raise ValueError(f"Incorrect CEF archive size: {path}")
    sha1, sha256 = hashlib.sha1(), hashlib.sha256()
    with path.open("rb") as file:
        for chunk in iter(lambda: file.read(CHUNK), b""):
            sha1.update(chunk); sha256.update(chunk)
    if sha1.hexdigest() != dist.archive_sha1 or sha256.hexdigest() != dist.archive_sha256:
        raise ValueError("CEF archive checksum mismatch; refusing extraction")
    return path

def obtain_archive(cache, local=None, arch="x64"):
    dist = distribution(arch)
    if local is not None:
        return verify_archive(Path(local).resolve(strict=True), arch)
    archive = cache / dist.archive
    if archive.exists():
        return verify_archive(archive, arch)
    cache.mkdir(parents=True, exist_ok=True)
    fd, partial = tempfile.mkstemp(prefix=".cef-download-", dir=cache)
    os.close(fd)
    partial = Path(partial)
    try:
        size = 0
        with urlopen(dist.url, timeout=90) as response, partial.open("wb") as file:
            if urlsplit(response.geturl()).hostname != "cef-builds.spotifycdn.com":
                raise ValueError("Unexpected CEF CDN response origin")
            for chunk in iter(lambda: response.read(CHUNK), b""):
                size += len(chunk)
                if size > dist.archive_size:
                    raise ValueError("CEF archive exceeds pinned size")
                file.write(chunk)
        verify_archive(partial, arch)
        if archive.exists():
            return verify_archive(archive, arch)
        partial.replace(archive)
        return archive
    finally:
        if partial.exists():
            partial.unlink()

def resolve_normalized(cache, arch="x64"):
    cache = Path(cache).resolve()
    # Matches download-cef 3.0.1 and cef-dll-sys 158.1.1+158.0.7.
    return cache / CEF_SHORT_VERSION / distribution(arch).cache_arch

def mapped_member(member, arch="x64"):
    name = member.name
    path = PurePosixPath(name)
    if (path.is_absolute() or "\\" in name or ":" in name or ".." in path.parts
            or not path.parts or path.parts[0] != distribution(arch).root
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

def validate_flat(root, arch="x64"):
    dist = distribution(arch)
    root = Path(root)
    expected = (*runtime_files(arch), *BUILD_FILES, "locales/en-US.pak", "locales/ru.pak")
    for rel in expected:
        p = root / rel
        if not p.is_file() or p.is_symlink() or p.stat().st_size == 0:
            raise ValueError(f"CEF required file missing/unsafe: {rel}")
    if arch == "x86" and (root / "dxcompiler.dll").exists():
        raise ValueError("Unexpected dxcompiler.dll in x86 CEF tree")
    for directory in ("cmake", "include", "libcef_dll", "locales"):
        p = root / directory
        if not p.is_dir() or p.is_symlink():
            raise ValueError(f"CEF directory missing/unsafe: {directory}")
    if json.loads((root / "archive.json").read_text(encoding="utf-8")) != dist.archive_meta:
        raise ValueError("CEF archive.json does not match pinned distribution")
    version = (root / "include/cef_version.h").read_text(encoding="utf-8")
    if f'#define CEF_VERSION "{CEF_VERSION}"' not in version:
        raise ValueError("CEF version header mismatch")
    if len(list((root / "locales").glob("*.pak"))) != 220:
        raise ValueError("CEF locale pack count mismatch")

def walk_archive(archive, flat, *, extract=False, arch="x64"):
    """Read trusted archive once. Verify exact normalized file bytes or write fresh staging."""
    dist = distribution(arch)
    verify_archive(archive, arch)
    flat = Path(flat)
    if not extract:
        validate_flat(flat, arch)
    files, seen = {}, set()
    expanded = 0
    with tarfile.open(archive, "r|bz2") as tar:
        for member in tar:
            mapped = mapped_member(member, arch)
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
        (flat / "archive.json").write_text(json.dumps(dist.archive_meta, indent=2), encoding="utf-8")
    validate_flat(flat, arch)
    if not set(runtime_files(arch) + BUILD_FILES).issubset(files):
        raise ValueError("Archive missing pinned required component")
    # Reject unexpected files in runtime directories to prevent accidental packaging.
    locale_set = {"locales/" + f.name for f in (flat / "locales").iterdir()}
    if locale_set != {p for p in files if p.startswith("locales/")}:
        raise ValueError("Unexpected locale files in normalized directory")
    return files

def prepare(cache, archive=None, verify_only=False, arch="x64"):
    dist = distribution(arch)
    cache = Path(cache).resolve()
    if verify_only and archive is None and not (cache / dist.archive).is_file():
        raise ValueError("--verify-only requires an existing pinned archive")
    archive = obtain_archive(cache, archive, arch)
    flat = resolve_normalized(cache, arch)
    if flat.is_dir():
        files = walk_archive(archive, flat, arch=arch)
        print(f"Verified existing CEF tree: {flat} ({len(files)} official files)")
    else:
        if verify_only:
            raise ValueError("Normalized CEF tree does not exist")
        if flat.exists():
            raise ValueError("Normalized CEF path already exists and is not a directory")
        flat.parent.mkdir(parents=True, exist_ok=True)
        stage = Path(tempfile.mkdtemp(prefix=".cef-staging-", dir=flat.parent))
        try:
            files = walk_archive(archive, stage, extract=True, arch=arch)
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
    parser.add_argument("--arch", choices=DISTRIBUTIONS, default="x64")
    parser.add_argument("--archive", type=Path, help="Use an already downloaded pinned archive")
    parser.add_argument("--verify-only", action="store_true", help="Check existing archive and normalized tree without extraction/network")
    args = parser.parse_args()
    try:
        prepare(args.cache, args.archive, args.verify_only, args.arch)
    except (ValueError, OSError, tarfile.TarError) as err:
        parser.exit(1, f"CEF preparation failed: {err}\n")

if __name__ == "__main__":
    main()
