"""Prepare the pinned Linux CEF SDK or package a sandboxed x86_64 preview.
No system installation, setuid changes, downloaded scripts or automatic launch.
Run on Linux. Keys are read from the official archive on every pass; a cached
SDK must match each byte before any of it enters the package.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import struct
import tarfile
import tempfile
from urllib.request import urlopen
from urllib.parse import quote

VERSION = "158.0.7+g8900448+chromium-158.0.8127.108"
ROOT = f"cef_binary_{VERSION}_linux64_minimal"
ARCHIVE = f"{ROOT}.tar.bz2"
URL = "https://cef-builds.spotifycdn.com/" + quote(ARCHIVE)
SIZE = 339832832
SHA1 = "8254a68ce46a6eff19c76ad964dcab5f5d50b02d"
SHA256 = "c3000d1c405d083ecc8607908a1c211a1ea069c208a129de32d1fdf462381085"
RUNTIME = set("chrome-sandbox libcef.so libvk_swiftshader.so libvulkan.so.1 vk_swiftshader_icd.json v8_context_snapshot.bin chrome_100_percent.pak chrome_200_percent.pak resources.pak icudtl.dat LICENSE.txt CREDITS.html".split())
# SHA-256 of canonical name->SHA256 JSON for all 941 SDK files mapped
# from the official SHA-256-pinned archive (not itself a vendor signature).
SDK_MAP = "9901ad1a67258847a43dbdeb36f65332d345135ca6c2b2ef30eb074dcf9688c6"
META = {"type": "minimal", "name": ARCHIVE, "sha1": SHA1}
CHUNK = 1024 * 1024

def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()

def verified_archive(cache):
    cache.mkdir(parents=True, exist_ok=True)
    file = cache / ARCHIVE
    if not file.exists():
        with tempfile.NamedTemporaryFile(dir=cache, delete=False) as out:
            tmp = Path(out.name)
            try:
                with urlopen(URL, timeout=90) as response:
                    if response.geturl() != URL:
                        raise ValueError("unexpected archive redirect")
                    for chunk in iter(lambda: response.read(CHUNK), b""):
                        out.write(chunk)
                        if out.tell() > SIZE:
                            raise ValueError("archive exceeds pinned size")
                out.close()
                if tmp.stat().st_size != SIZE or digest(tmp) != SHA256:
                    raise ValueError("archive size/hash mismatch")
                tmp.replace(file)
            finally:
                tmp.unlink(missing_ok=True)
    if file.is_symlink() or file.stat().st_size != SIZE or digest(file) != SHA256:
        raise ValueError("invalid archive")
    return file

def verified_map(hashes):
    raw = json.dumps(hashes,sort_keys=True,separators=(",",":")).encode()
    if len(hashes)!=941 or hashlib.sha256(raw).hexdigest()!=SDK_MAP:
        raise ValueError("normalized SDK differs from official archive manifest")

def process_sdk(cache):
    file = verified_archive(cache)
    final = cache / "158.0.7" / "cef_linux_x86_64"
    final.parent.mkdir(parents=True, exist_ok=True)
    if final.is_symlink():
        raise ValueError("symlinked SDK")
    fresh = not final.exists()
    if not fresh:
        if not final.is_dir():
            raise ValueError("expected an SDK directory")
        hashes = {}
        for p in final.rglob("*"):
            if p.is_symlink() or not (p.is_dir() or p.is_file()):
                raise ValueError("unexpected SDK entry type")
            if p.is_file() and p != final / "archive.json":
                hashes[p.relative_to(final).as_posix()]=digest(p)
        if json.loads((final / "archive.json").read_text()) != META:
            raise ValueError("unexpected SDK metadata")
        verified_map(hashes)
        return final, hashes
    stage = Path(tempfile.mkdtemp(dir=final.parent))
    hashes = {}
    try:
        # A moderately large decompressor buffer avoids slow tiny-block inflation.
        with tarfile.open(file, "r|bz2", bufsize=256*1024) as archive:
            for m in archive:
                p = PurePosixPath(m.name)
                if p.parts[:1] != (ROOT,) or ".." in p.parts or not (m.isfile() or m.isdir()):
                    raise ValueError(f"unsafe archive member: {m.name}")
                if m.isdir():
                    continue
                rel = p.parts[1:]
                if rel[:1] in (("Resources",), ("Release",)):
                    rel = rel[1:]
                elif rel[0] not in {"include","cmake","libcef_dll","CMakeLists.txt","README.txt","CREDITS.html","LICENSE.txt"}:
                    continue
                key = "/".join(rel)
                dest = stage.joinpath(*rel)
                if not dest.resolve().is_relative_to(stage.resolve()) or dest.is_symlink() or key in hashes:
                    raise ValueError(f"unsafe/duplicate SDK entry: {key}")
                dest.parent.mkdir(parents=True, exist_ok=True)
                h = hashlib.sha256()
                src = archive.extractfile(m)
                with src, dest.open("xb") as out:
                    for chunk in iter(lambda: src.read(CHUNK), b""):
                        h.update(chunk)
                        out.write(chunk)
                hashes[key] = h.hexdigest()
        verified_map(hashes)
        if not (RUNTIME | {"locales/en-US.pak", "locales/ru.pak", "include/cef_config.h"}).issubset(hashes):
            raise ValueError("runtime incomplete")
        (stage / "archive.json").write_text(json.dumps(META), encoding="utf-8")
        (stage / "chrome-sandbox").chmod(0o755)
        stage.rename(final)
        return final, hashes
    finally:
        if stage.exists():
            shutil.rmtree(stage)

def elf64(path):
    with path.open("rb") as f:
        h = f.read(64)
    if len(h) != 64 or h[:6] != b"\x7fELF\x02\x01" or struct.unpack_from("<H",h,18)[0] != 62:
        raise ValueError(f"not an x86-64 ELF: {path.name}")

def rust_notices(repo, stage):
    """Preserve notices for every normal Rust dependency linked on Linux, not only CEF."""
    meta = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--offline", "--locked", "--format-version", "1",
         "--features", "linux-desktop", "--filter-platform", "x86_64-unknown-linux-gnu"], cwd=repo))
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {p["id"]: p for p in meta["resolve"]["nodes"]}
    root = meta["resolve"]["root"]
    seen, todo, index = set(), [root], []
    cef_notice = repo / "vendor/cef-i686/LICENSE-MIT"
    if digest(cef_notice) != "968a067d2458015543add393bbde51ef3f330ea122cf7b3380ea62e5a8945aee":
        raise ValueError("unexpected upstream CEF-rs MIT notice")
    while todo:
        key = todo.pop()
        if key in seen:
            continue
        seen.add(key)
        todo.extend(d["pkg"] for d in nodes[key]["deps"] if any(k["kind"] is None for k in d["dep_kinds"]))
        if key == root:
            continue
        pkg = packages[key]
        source = Path(pkg["manifest_path"]).parent
        names = [x for x in sorted(source.iterdir()) if x.is_file()
                 and (x.name.startswith(("LICENSE","COPYING","NOTICE")) or x.name == pkg["license_file"])]
        if not names and pkg["name"] in ("cef", "cef-dll-sys"):
            names = [cef_notice]
        if not names:
            raise ValueError(f"No notice for linked dependency: {pkg['name']}")
        target = stage / "licenses" / (pkg["name"] + "-" + pkg["version"])
        target.mkdir(parents=True)
        for f in names:
            shutil.copyfile(f,target/f.name)
        index.append({"name":pkg["name"],"version":pkg["version"],"license":pkg["license"],"source":pkg["repository"]})
    (stage / "licenses" / "dependencies.json").write_text(json.dumps(sorted(index,key=lambda x:(x["name"],x["version"])),indent=2)+"\n")

def package(sdk, hashes, executable, dest):
    if dest.exists() or dest.is_symlink():
        raise ValueError("output exists; choose a fresh path")
    repo = Path(__file__).resolve().parents[1]
    elf64(executable)
    dest.parent.mkdir(parents=True, exist_ok=True)
    stage = Path(tempfile.mkdtemp(dir=dest.parent))
    try:
        files = sorted(RUNTIME | {p for p in hashes if p.startswith("locales/") and p.endswith(".pak")})
        for rel in files:
            to = stage / ("LICENSE-CEF.txt" if rel == "LICENSE.txt" else rel)
            to.parent.mkdir(exist_ok=True, parents=True)
            shutil.copyfile(sdk/rel,to)
            if digest(to) != hashes[rel]:
                raise ValueError(f"copy mismatch: {rel}")
        for rel in ("libcef.so","libvk_swiftshader.so","libvulkan.so.1","chrome-sandbox"):
            elf64(stage/rel)
        shutil.copyfile(executable,stage/"chrome-rust")
        (stage/"chrome-rust").chmod(0o755)
        (stage/"chrome-sandbox").chmod(0o755)  # never install a privileged helper
        shutil.copyfile(repo/"LICENSE",stage/"LICENSE-CHROME-RUST.txt")
        shutil.copyfile(repo/"vendor/cef-i686/LICENSE-MIT",stage/"LICENSE-CEF-RS-MIT.txt")
        shutil.copyfile(repo/"LINUX-PREVIEW.md",stage/"README-Linux.md")
        rust_notices(repo,stage)
        manifest = {"preview":True, "target":"x86_64-unknown-linux-gnu","cef":VERSION,"archive":ARCHIVE,
                    "archive_sha256":SHA256, "files":{p.relative_to(stage).as_posix():digest(p)
                    for p in sorted(stage.rglob("*")) if p.is_file()}}
        (stage/"SHA256SUMS.json").write_text(json.dumps(manifest,indent=2)+"\n")
        stage.chmod(0o755)
        stage.rename(dest)
    finally:
        if stage.exists():
            shutil.rmtree(stage)

def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--cache",required=True,type=Path)
    ap.add_argument("--binary", type=Path)
    ap.add_argument("--output", type=Path)
    a = ap.parse_args()
    if bool(a.binary) != bool(a.output):
        ap.error("--binary and --output must be supplied together")
    sdk, hashes = process_sdk(a.cache.resolve())
    if a.binary:
        package(sdk,hashes,a.binary,a.output)
    print(f"Verified {VERSION} Linux x86_64 ({len(hashes)} files): {sdk}")

if __name__ == "__main__":
    main()
