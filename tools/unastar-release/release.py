"""Plan native builds, package each tested executable and index the release."""

import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import zipfile
from urllib.parse import quote


# The manifest requires every target scheduled by the build matrix.
RUNNERS = {
    "aarch64-apple-darwin": "macos-15",
    "x86_64-apple-darwin": "macos-15-intel",
    "x86_64-unknown-linux-gnu": "ubuntu-24.04",
    "aarch64-unknown-linux-gnu": "ubuntu-24.04-arm",
    "x86_64-pc-windows-msvc": "windows-latest",
}

NOTICES = (
    "LICENSE",
    "crates/unastar/LICENSE",
    "crates/unastar_noise/java_data/LICENSE-GEYSER-MAPPINGS",
    "deps/bleveldb/LICENSE",
    "deps/bleveldb/README.md",
    "deps/bleveldb/Cargo.toml",
    "deps/bleveldb-sys/LICENSE",
    "deps/bleveldb-sys/Cargo.toml",
    "deps/bleveldb-sys/leveldb/LICENSE",
    "deps/bleveldb-sys/leveldb/AUTHORS",
    "deps/bleveldb-sys/leveldb/NEWS",
    "crates/valentine_gen/protocolgen/LICENSE-MIT",
    "crates/valentine_gen/protocolgen/NOTICE",
    "crates/valentine_gen/protocolgen/data/NOTICE.md",
)


def release_tag(tag, draft):
    """Accept a bare version only on dispatch. Outputs must fit one line."""
    if draft and not tag.startswith("unastar-v"):
        tag = "unastar-v" + tag.removeprefix("v")
    if not re.fullmatch(r"unastar-v[A-Za-z0-9][A-Za-z0-9._+-]*", tag):
        raise ValueError("expected unastar-v<version>")
    subprocess.run(["git", "check-ref-format", f"refs/tags/{tag}"], check=True)
    return tag


def plan():
    """Emit the validated tag and native jobs as GitHub Actions step outputs."""
    draft = os.environ["GITHUB_EVENT_NAME"] == "workflow_dispatch"
    if draft:
        tag = os.environ["INPUT_TAG"] or (
            f"0.0.0-dev.{os.environ['GITHUB_RUN_ID']}.{os.environ['GITHUB_RUN_ATTEMPT']}"
        )
    else:
        tag = os.environ["GITHUB_REF_NAME"]
    jobs = [{"runner": runner, "target": target} for target, runner in RUNNERS.items()]
    print("tag=" + release_tag(tag, draft))
    print("matrix=" + json.dumps({"include": jobs}))


def names(target):
    """Return the release asset and its root executable."""
    if target.endswith("-windows-msvc"):
        return f"unastar-{target}.zip", "unastar.exe"
    return f"unastar-{target}.tar.gz", "unastar"


def capabilities(raw):
    """Reject partial or malformed output before accepting a native build."""
    data = json.loads(raw)
    if not isinstance(data, dict):
        raise ValueError("expected a capabilities object")
    if type(data.get("protocol")) is not int or data["protocol"] <= 0:
        raise ValueError("invalid protocol")
    if data.get("runtime_data") is not True:
        raise ValueError("expected a runtime-data build")
    version = data.get("game_version")
    if not isinstance(version, str) or not version.strip():
        raise ValueError("invalid game_version")
    for key in ("generators", "transports"):
        values = data.get(key)
        if not isinstance(values, list) or not values or not all(
            isinstance(value, str) and value.strip() for value in values
        ):
            raise ValueError(f"invalid {key}")
    return data["protocol"], version


def archive(path, binary, files):
    """Keep timestamps, permissions and owner IDs independent of the runner."""
    if path.suffix == ".zip":
        with zipfile.ZipFile(path, "w") as output:
            for name, data in files.items():
                output.writestr(zipfile.ZipInfo(name), data, zipfile.ZIP_DEFLATED)
        return
    with gzip.GzipFile(path, "wb", mtime=0) as stream:
        with tarfile.open(fileobj=stream, mode="w") as output:
            for name, data in files.items():
                entry = tarfile.TarInfo(name)
                entry.size = len(data)
                entry.mode = 0o755 if name == binary else 0o644
                output.addfile(entry, io.BytesIO(data))


def package(target, repo, commit):
    """Smoke-test the executable without a world or installed game data."""
    asset, binary = names(target)
    executable = Path("target/release", binary).resolve()
    bundle = Path("bundle")
    bundle.mkdir()
    raw = subprocess.check_output([executable, "--capabilities"], cwd=bundle, timeout=60)
    capabilities(raw)
    (bundle / "capabilities.json").write_bytes(raw)
    files = {binary: executable.read_bytes()}
    files.update({name: Path(name).read_bytes() for name in NOTICES})
    inputs = Path("crates/valentine_gen/protocolgen/data/source/inputs")
    for notice in sorted(inputs.glob("*/native/LICENSE")):
        files[notice.as_posix()] = notice.read_bytes()
    for codec in ("snappy", "zlib"):
        files[f"notices/{codec}.txt"] = Path("target/notices", codec).read_bytes()
    files["SOURCE.txt"] = (
        f"Source at commit {commit}\n{repo}/tree/{commit}\n\n"
        "See LICENSE for the workspace and crates/unastar/LICENSE for Unastar.\n"
        "The vendored bleveldb crates declare AGPL-3.0-only in Cargo.toml and\n"
        "include GPLv3 license files. Both are reproduced under deps/.\n"
    ).encode()
    archive(bundle / asset, binary, files)


def manifest(artifacts, dist, repo, tag, commit):
    """Index only the expected archives, hashing the bytes being published."""
    dist.mkdir()
    targets = {}
    checksums = []
    version = None
    for target in RUNNERS:
        bundle = artifacts / f"unastar-{target}"
        current = capabilities((bundle / "capabilities.json").read_bytes())
        if version is not None and current != version:
            raise ValueError(f"{target} reports {current}, expected {version}")
        version = current
        asset, binary = names(target)
        path = dist / asset
        shutil.copyfile(bundle / asset, path)
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        checksums.append(f"{digest}  {asset}\n")
        targets[target] = {
            "asset": asset,
            "url": f"{repo}/releases/download/{quote(tag, safe='')}/{asset}",
            "sha256": digest,
            "size": path.stat().st_size,
            "binary": binary,
        }
    result = {
        "schema": 1,
        "tag": tag,
        "commit": commit,
        "protocol": version[0],
        "game_version": version[1],
        "targets": targets,
    }
    (dist / "SHA256SUMS.txt").write_text("".join(checksums), encoding="utf-8")
    (dist / "unastar-release-manifest.json").write_text(
        json.dumps(result, indent=2) + "\n", encoding="utf-8"
    )


if __name__ == "__main__":
    repository = f"{os.environ['GITHUB_SERVER_URL']}/{os.environ['GITHUB_REPOSITORY']}"
    sha = os.environ["GITHUB_SHA"]
    match sys.argv[1:]:
        case ["plan"]:
            plan()
        case ["package", target] if target in RUNNERS:
            package(target, repository, sha)
        case ["manifest"]:
            manifest(Path("artifacts"), Path("dist"), repository, os.environ["TAG"], sha)
        case _:
            sys.exit("usage: release.py plan | package <target> | manifest")
