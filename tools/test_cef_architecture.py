"""Portable architecture metadata/PE parser regression tests. No code execution."""
import struct
import tarfile
import tempfile
import unittest
from pathlib import Path

from prepare_cef import (
    ARCHIVE, ARCHIVE_SHA1, ARCHIVE_SHA256, ARCHIVE_SIZE,
    distribution, mapped_member, resolve_normalized, runtime_files, verify_archive,
)
from package_cef import inspect_pe, validate_brand_icon, APP_EXPORT


def fixture(arch, *, dll=True, export=APP_EXPORT):
    """Minimal synthetic section/export table for parser tests, not a valid program."""
    dist = distribution(arch)
    data = bytearray(0x600)
    pe = 0x80
    coff = pe + 4
    optional = coff + 20
    optional_size = 0xe0 if arch == "x86" else 0xf0
    count, directory = (92, 96) if arch == "x86" else (108, 112)
    def h(off, value): struct.pack_into("<H", data, off, value)
    def w(off, value): struct.pack_into("<I", data, off, value)
    data[:2] = b"MZ"
    w(0x3c, pe)
    data[pe:pe + 4] = b"PE\0\0"
    h(coff, dist.machine)
    h(coff + 2, 1)
    h(coff + 16, optional_size)
    h(coff + 18, 2 | (0x2000 if dll else 0))
    h(optional, dist.pe_magic)
    w(optional + count, 16)
    if export is not None:
        w(optional + directory, 0x1000)
        w(optional + directory + 4, 0x80)
    sect = optional + optional_size
    data[sect:sect+8] = b".text\0\0\0"
    struct.pack_into("<IIII", data, sect + 8, 0x200, 0x1000, 0x200, 0x400)
    w(sect + 36, 0x60000020)
    if export is not None:
        ep = 0x400
        struct.pack_into("<IIIII", data, ep + 20, 1, 1, 0x1040, 0x1044, 0x1048)
        w(ep + 0x40, 0x1100)
        w(ep + 0x44, 0x1050)
        h(ep + 0x48, 0)
        name = export.encode("ascii") + b"\0"
        data[ep + 0x50:ep + 0x50 + len(name)] = name
    return data, coff, optional, sect


class ArchitectureTests(unittest.TestCase):
    def assert_pe(self, data, *, arch, dll=True, export=APP_EXPORT, ok=True):
        with tempfile.TemporaryDirectory() as td:
            p = Path(td)/"test.bin"
            p.write_bytes(data)
            if ok:
                inspect_pe(p, arch=arch, dll=dll, export=export)
            else:
                with self.assertRaises((ValueError, struct.error)):
                    inspect_pe(p, arch=arch, dll=dll, export=export)

    def test_pins_and_normalized_target_are_distinct(self):
        x86, x64 = distribution("x86"), distribution()
        self.assertEqual((x64.archive, x64.archive_size, x64.archive_sha1, x64.archive_sha256),
                         (ARCHIVE, ARCHIVE_SIZE, ARCHIVE_SHA1, ARCHIVE_SHA256))
        self.assertEqual(x86.archive_size, 159212571)
        self.assertEqual(x86.archive_sha1, "4f98021859fadd4f649e563e9779fb674981ed65")
        self.assertEqual(x86.archive_sha256, "490853c442a2008a9e88c33ea05fbfa55d716a54254f2b526e3371961b65adcb")
        self.assertEqual(x86.rust_target, "i686-pc-windows-msvc")
        self.assertEqual(x64.rust_target, "x86_64-pc-windows-msvc")
        self.assertEqual(resolve_normalized(".cache", "x86").name, "cef_windows_x86")
        self.assertEqual(resolve_normalized(".cache").name, "cef_windows_x86_64")
        self.assertEqual(set(runtime_files("x64")) - set(runtime_files("x86")), {"dxcompiler.dll"})
        self.assertEqual(len(runtime_files("x64")) + 220 + 2, 237)
        self.assertEqual(len(runtime_files("x86")) + 220 + 2, 236)
        self.assertEqual(len(runtime_files("x64")) + 220 + 4, 239) # beta.4 icon + CEF-rs MIT license
        self.assertEqual(len(runtime_files("x86")) + 220 + 4, 238)
        with self.assertRaises(ValueError):
            distribution("arm64")

    def test_architecture_specific_member_root(self):
        for arch, other in [("x86", "x64"), ("x64", "x86")]:
            member = tarfile.TarInfo(distribution(arch).root + "/Release/bootstrap.exe")
            self.assertEqual(mapped_member(member, arch), "bootstrap.exe")
            with self.assertRaises(ValueError):
                mapped_member(member, other)
            unsafe = tarfile.TarInfo(distribution(arch).root + "/Release/../escape.dll")
            with self.assertRaises(ValueError):
                mapped_member(unsafe, arch)

    def test_archive_size_rejects_mismatch_before_hashing(self):
        with tempfile.TemporaryDirectory() as td:
            p = Path(td)/"bad.tar.bz2"
            p.write_bytes(b"not the archive")
            for arch in ("x86", "x64"):
                with self.assertRaisesRegex(ValueError, "size"):
                    verify_archive(p, arch)

    def test_pe32_and_pe32plus_named_export(self):
        for arch, other in [("x86", "x64"), ("x64", "x86")]:
            data, _, _, _ = fixture(arch)
            self.assert_pe(data, arch=arch)
            self.assert_pe(data, arch=other, ok=False)
            boot, _, _, _ = fixture(arch, dll=False, export=None)
            self.assert_pe(boot, arch=arch, dll=False, export=None)
            self.assert_pe(boot, arch=arch, dll=True, export=None, ok=False)

    def test_wrong_magic_or_dll_flag(self):
        for arch, other in [("x86", "x64"), ("x64", "x86")]:
            data, _, optional, _ = fixture(arch)
            struct.pack_into("<H", data, optional, distribution(other).pe_magic)
            self.assert_pe(data, arch=arch, ok=False)
            data, _, _, _ = fixture(arch, dll=False)
            self.assert_pe(data, arch=arch, ok=False)

    def test_missing_and_decorated_exports_rejected(self):
        for arch in ("x86", "x64"):
            for name in (None, "_RunWinMain", "RunWinMain@20", "Other"):
                data, _, _, _ = fixture(arch, export=name)
                self.assert_pe(data, arch=arch, ok=False)

    def test_forwarder_and_noncode_exports_rejected(self):
        for arch in ("x86", "x64"):
            data, _, _, _ = fixture(arch)
            struct.pack_into("<I", data, 0x440, 0x1060)
            self.assert_pe(data, arch=arch, ok=False)
            data, _, _, sect = fixture(arch)
            struct.pack_into("<I", data, sect + 36, 0x40000040)
            self.assert_pe(data, arch=arch, ok=False)

    def test_upstream_cef_rs_mit_notice_unchanged(self):
        import hashlib
        license = Path(__file__).resolve().parents[1] / "vendor/cef-i686/LICENSE-MIT"
        data = license.read_bytes()
        self.assertIn(b"Copyright (c) 2023 Wu Yuwei", data)
        self.assertEqual(hashlib.sha256(data).hexdigest(),
                         "968a067d2458015543add393bbde51ef3f330ea122cf7b3380ea62e5a8945aee")

    def test_host_icon_bounds_validation(self):
        with tempfile.TemporaryDirectory() as td:
            p = Path(td)/"brand.ico"
            raw = bytearray(26)
            struct.pack_into("<HHH", raw, 0, 0, 1, 1)
            struct.pack_into("<II", raw, 14, 4, 22)
            p.write_bytes(raw)
            self.assertEqual(validate_brand_icon(p)["size"], len(raw))
            struct.pack_into("<I", raw, 18, 30)
            p.write_bytes(raw)
            with self.assertRaises(ValueError):
                validate_brand_icon(p)

    def test_unterminated_name_truncation_and_invalid_ordinal(self):
        for arch in ("x86", "x64"):
            data, _, _, _ = fixture(arch)
            struct.pack_into("<I", data, 0x444, 0x11f6)
            data[0x5f6:] = b"RunWinMain" # no terminator at end of backed section
            self.assert_pe(data, arch=arch, ok=False)
            data, _, _, _ = fixture(arch)
            self.assert_pe(data[:-1], arch=arch, ok=False)
            data, _, _, _ = fixture(arch)
            struct.pack_into("<H", data, 0x448, 1)
            self.assert_pe(data, arch=arch, ok=False)


if __name__ == "__main__":
    unittest.main(verbosity=2)
