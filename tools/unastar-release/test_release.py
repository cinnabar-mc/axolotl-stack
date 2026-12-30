"""Exercise the release contract without building a server."""

from contextlib import chdir
import hashlib
import io
import json
import shutil
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import release


REPO = "https://github.com/example/server"
TAG = "unastar-v1.2.3"
COMMIT = "a" * 40
CAPABILITIES = {
    "protocol": 123,
    "game_version": "1.2.3",
    "generators": ["super_flat", "bedrock"],
    "transports": ["nethernet"],
    "runtime_data": True,
}


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.artifacts = Path(tmp.name)
        self.dist = self.artifacts / "dist"

    def build(self):
        """Stage a tiny archive and native smoke result for every runner."""
        with chdir(self.artifacts):
            native = "crates/valentine_gen/protocolgen/data/source/inputs/1.2.3/native/LICENSE"
            for name in (*release.NOTICES, native, "target/notices/snappy", "target/notices/zlib"):
                path = Path(name)
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"notice")
            crate = Path("demo")
            crate.mkdir()
            (crate / "NOTICE").write_bytes(b"Demo copyright")
            (crate / "terms").write_bytes(b"Custom terms")
            (crate / "Licenses").mkdir()
            (crate / "Licenses" / "MIT").write_bytes(b"Nested license")
            (crate / "Cargo.toml").write_text(
                '[package]\nname="demo"\nversion="1.0.0"\nlicense="MIT"\nlicense-file="terms"\n'
            )
            Path("target/messages.jsonl").write_text(json.dumps({
                "reason": "compiler-artifact", "package_id": "registry+test#demo@1.0.0",
                "manifest_path": str(crate.resolve() / "Cargo.toml"),
            }))
            Path("target/release").mkdir()
            for target in release.RUNNERS:
                _, binary = release.names(target)
                executable = Path("target/release", binary)
                executable.write_bytes(target.encode())
                with patch("subprocess.check_output", return_value=json.dumps(CAPABILITIES).encode()):
                    release.package(target, REPO, COMMIT)
                Path("bundle").rename(f"unastar-{target}")

    def test_downloader_contract(self):
        self.build()
        release.manifest(self.artifacts, self.dist, REPO, TAG, COMMIT)
        manifest = json.loads((self.dist / "unastar-release-manifest.json").read_bytes())
        targets = manifest.pop("targets")
        self.assertEqual(manifest, {
            "schema": 1,
            "commit": COMMIT,
            "tag": TAG,
            "protocol": CAPABILITIES["protocol"],
            "game_version": CAPABILITIES["game_version"],
        })
        self.assertEqual(targets.keys(), release.RUNNERS.keys())
        sums = set((self.dist / "SHA256SUMS.txt").read_text().splitlines())
        for target, entry in targets.items():
            path = self.dist / entry["asset"]
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            sums.remove(f"{digest}  {path.name}")
            self.assertEqual(entry["url"], f"{REPO}/releases/download/{TAG}/{path.name}")
            self.assertEqual(entry["sha256"], digest)
            self.assertEqual(entry["size"], path.stat().st_size)
            if "windows" in target:
                self.assertEqual(entry["binary"], "unastar.exe")
                with zipfile.ZipFile(path) as archive:
                    self.assertEqual(archive.read("unastar.exe"), target.encode())
                    self.assertEqual(archive.read("LICENSE"), b"notice")
                    self.assertIn(COMMIT.encode(), archive.read("SOURCE.txt"))
            else:
                self.assertEqual(entry["binary"], "unastar")
                with tarfile.open(path, "r:gz") as archive:
                    self.assertEqual(archive.getmember("unastar").mode, 0o755)
                    self.assertEqual(archive.extractfile("unastar").read(), target.encode())
                    self.assertEqual(archive.extractfile("LICENSE").read(), b"notice")
                    self.assertIn(COMMIT.encode(), archive.extractfile("SOURCE.txt").read())
        self.assertFalse(sums)

    def test_notices_are_in_both_formats(self):
        self.build()
        for glob in ("*/*.zip", "*/*.tar.gz"):
            path = next(self.artifacts.glob(glob))
            files = self.contents(path)
            self.assertIn(b"GNU AFFERO GENERAL PUBLIC LICENSE", files["notices/AGPL-3.0-only.txt"])
            self.assertIn(b"END OF TERMS AND CONDITIONS", files["notices/AGPL-3.0-only.txt"])
            self.assertIn(b"Apache License", files["notices/Apache-2.0.txt"])
            self.assertIn(b"END OF TERMS AND CONDITIONS", files["notices/Apache-2.0.txt"])
            self.assertIn(b"demo 1.0.0: MIT", files["notices/rust-crates.txt"])
            self.assertIn(b"Demo copyright", files["notices/rust-crates.txt"])
            self.assertIn(b"Custom terms", files["notices/rust-crates.txt"])
            self.assertEqual(files["notices/rust-crates.txt"].count(b"demo 1.0.0/Licenses/MIT"), 1)

    @staticmethod
    def contents(path):
        """Read the known-good fixture before mutating it."""
        if path.suffix == ".zip":
            with zipfile.ZipFile(path) as archive:
                return {name: archive.read(name) for name in archive.namelist()}
        with tarfile.open(path, "r:gz") as archive:
            return {entry.name: archive.extractfile(entry).read() for entry in archive}

    def reject(self, path):
        """A rejected build must never produce release metadata."""
        dist = path.parent / "rejected"
        target = path.parent.name.removeprefix("unastar-")
        with patch.dict(release.RUNNERS, {target: "test"}, clear=True):
            with self.assertRaises((ValueError, tarfile.TarError, zipfile.BadZipFile, OSError, EOFError)):
                release.manifest(self.artifacts, dist, REPO, TAG, COMMIT)
        self.assertFalse((dist / "unastar-release-manifest.json").exists())
        self.assertFalse((dist / "SHA256SUMS.txt").exists())
        shutil.rmtree(dist)

    def test_reject_corrupt_archives(self):
        self.build()
        for glob in ("*/*.zip", "*/*.tar.gz"):
            path = next(self.artifacts.glob(glob))
            data = path.read_bytes()
            for damaged in (b"invalid", data[:-8]):
                with self.subTest(glob=glob, size=len(damaged)):
                    path.write_bytes(damaged)
                    self.reject(path)

    def test_reject_changed_or_unsafe_members(self):
        self.build()
        for glob, binary in (("*/*.zip", "unastar.exe"), ("*/*.tar.gz", "unastar")):
            path = next(self.artifacts.glob(glob))
            original = self.contents(path)
            for key, value in [
                (binary, None), (binary, b""), (binary, b"replaced"),
                ("LICENSE", None), ("notices/AGPL-3.0-only.txt", None),
                ("notices/Apache-2.0.txt", None), ("notices/rust-crates.txt", None),
                ("notices/snappy.txt", b"changed"), ("extra", b"x"),
                ("../unastar", b"x"), ("/tmp/file", b"x"), ("..\\file", b"x"),
            ]:
                with self.subTest(glob=glob, key=key, value=value):
                    files = original.copy()
                    if value is None:
                        del files[key]
                    else:
                        files[key] = value
                    release.archive(path, binary, files)
                    self.reject(path)

    def test_reject_links_duplicates_and_non_executables(self):
        self.build()
        path = next(self.artifacts.glob("*/*.zip"))
        files = self.contents(path)
        with zipfile.ZipFile(path, "w") as archive:
            for name, data in files.items():
                info = zipfile.ZipInfo(name)
                if name == "LICENSE":
                    info.external_attr = 0o120777 << 16
                archive.writestr(info, data)
        self.reject(path)
        release.archive(path, "unastar.exe", files)
        with zipfile.ZipFile(path, "a") as archive, self.assertWarns(UserWarning):
            archive.writestr("LICENSE", files["LICENSE"])
        self.reject(path)
        path = next(self.artifacts.glob("*/*.tar.gz"))
        files = self.contents(path)
        release.archive(path, "wrong-name", files)
        self.reject(path)
        with tarfile.open(path, "w:gz") as archive:
            for name, data in files.items():
                entry = tarfile.TarInfo(name)
                entry.size = len(data)
                entry.mode = 0o755
                if name == "unastar":
                    entry.type = tarfile.SYMTYPE
                    entry.linkname = "LICENSE"
                archive.addfile(entry, io.BytesIO(data))
        self.reject(path)

    def test_incomplete_matrix(self):
        self.build()
        next(self.artifacts.glob("*/*.zip")).unlink()
        with self.assertRaises(FileNotFoundError):
            release.manifest(self.artifacts, self.dist, REPO, TAG, COMMIT)

    def test_version_mismatch(self):
        self.build()
        metadata = next(self.artifacts.glob("*/capabilities.json"))
        metadata.write_text(json.dumps(dict(CAPABILITIES, protocol=456)))
        with self.assertRaisesRegex(ValueError, "reports"):
            release.manifest(self.artifacts, self.dist, REPO, TAG, COMMIT)

    def test_invalid_smoke_output(self):
        for key, invalid in [
            ("protocol", True), ("game_version", ""), ("generators", []),
            ("transports", "nethernet"), ("runtime_data", False), ("generators", ["super_flat"]),
        ]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                release.capabilities(json.dumps({**CAPABILITIES, key: invalid}))
        with self.assertRaises(ValueError):
            release.capabilities("logging before JSON")

    def test_tags(self):
        self.assertEqual(release.release_tag(TAG, False), TAG)
        for tag in (TAG, "1.2.3", "v1.2.3"):
            self.assertEqual(release.release_tag(tag, True), TAG)
        for tag in ("1\nmatrix={}", "--draft", "$(false)", "x/y", "unastar-v"):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                release.release_tag(tag, True)
