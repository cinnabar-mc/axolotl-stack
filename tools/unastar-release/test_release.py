"""Exercise the release contract without building a server."""

from contextlib import chdir
import hashlib
import json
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
    "generators": ["super_flat"],
    "transports": ["raknet"],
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
            for name in (*release.NOTICES, "target/notices/snappy", "target/notices/zlib"):
                path = Path(name)
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"notice")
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
            ("transports", "raknet"), ("runtime_data", False),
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
