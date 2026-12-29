"""Plan native builds, package each tested executable and index the release."""

import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tomllib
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

LICENSES = ("AGPL-3.0-only.txt", "Apache-2.0.txt")
GENERATED = (
    "SOURCE.txt", "notices/snappy.txt", "notices/zlib.txt", "notices/rust-crates.txt",
    *(f"notices/{name}" for name in LICENSES),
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
    if "bedrock" not in data["generators"]:
        raise ValueError("runtime Bedrock generation is missing")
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


def crate_notices(messages):
    """Index crates Cargo actually compiled for this runner, including their notices."""
    manifests = set()
    with messages.open(encoding="utf-8") as stream:
        for line in stream:
            event = json.loads(line)
            if event["reason"] == "compiler-artifact" and not event["package_id"].startswith("path+"):
                manifests.add(Path(event["manifest_path"]))
    if not manifests:
        raise ValueError("missing third-party Cargo artifacts")

    summary = []
    texts = {}
    for manifest in sorted(manifests):
        root = manifest.parent
        package = tomllib.loads(manifest.read_text(encoding="utf-8"))["package"]
        crate = f"{package['name']} {package['version']}"
        prefixes = ("license", "licence", "copying", "notice", "copyright")
        names = set()
        for entry in root.iterdir():
            if entry.is_file() and entry.name.lower().startswith(prefixes):
                names.add(entry)
            elif entry.is_dir() and entry.name.lower() == "licenses":
                names.update(p for p in entry.rglob("*") if p.is_file())
        if "license-file" in package:
            names.add(root / package["license-file"])
        if not names and not package.get("license"):
            raise ValueError(f"{crate} has no license information")
        summary.append(f"{crate}: {package.get('license') or 'see included license'}")
        for path in sorted(names):
            if not path.resolve().is_relative_to(root.resolve()):
                raise ValueError(f"{crate} notice outside crate")
            text = path.read_bytes().strip()
            if text:
                texts.setdefault(text, []).append(f"{crate}/{path.relative_to(root).as_posix()}")
    result = ["Third-party Rust crates", *sorted(summary)]
    for text, sources in sorted(texts.items(), key=lambda pair: pair[1]):
        result.append("\n" + "\n".join(sources) + "\n\n" + text.decode("utf-8", errors="replace"))
    return ("\n".join(result) + "\n").encode()


def validate_archive(path, binary, expected):
    """Check names, file types and original build payloads without extracting files."""
    required = {binary, *NOTICES, *GENERATED}
    if not isinstance(expected, dict) or not required <= expected.keys():
        raise ValueError("incomplete archive inventory")
    native = expected.keys() - required
    if not native or not all(re.fullmatch(
        r"crates/valentine_gen/protocolgen/data/source/inputs/[0-9]+(?:\.[0-9]+)+/native/LICENSE", name
    ) for name in native):
        raise ValueError("invalid native license inventory")
    pending = expected.copy()

    def verify(name, stream):
        """Compare uncompressed bytes to the build input exactly once."""
        with stream:
            if name not in pending:
                raise ValueError(f"unexpected or duplicate archive member: {name}")
            if hashlib.file_digest(stream, "sha256").hexdigest() != pending.pop(name):
                raise ValueError(f"changed archive member: {name}")

    if path.suffix == ".zip":
        with zipfile.ZipFile(path) as archive:
            for entry in archive.infolist():
                kind = stat.S_IFMT(entry.external_attr >> 16)
                if (kind not in (0, stat.S_IFREG) or entry.is_dir() or not entry.file_size
                        or entry.orig_filename != entry.filename):
                    raise ValueError(f"invalid archive member: {entry.filename}")
                verify(entry.filename, archive.open(entry))
    else:
        with gzip.open(path) as stream, tarfile.open(fileobj=stream, mode="r:") as archive:
            for entry in archive:
                if (entry.type not in (tarfile.REGTYPE, tarfile.AREGTYPE) or not entry.size
                        or (entry.name == binary and not entry.mode & 0o100)):
                    raise ValueError(f"invalid archive member: {entry.name}")
                verify(entry.name, archive.extractfile(entry))
            # Consume the second tar end block, padding and gzip trailer (including CRC).
            tail = stream.read(tarfile.RECORDSIZE + 1)
            if not tarfile.BLOCKSIZE <= len(tail) <= tarfile.RECORDSIZE or any(tail):
                raise ValueError("invalid tar trailer")
    if pending:
        raise ValueError(f"missing archive members: {sorted(pending)}")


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
    for name in LICENSES:
        files[f"notices/{name}"] = (Path(__file__).parent / "licenses" / name).read_bytes()
    files["notices/rust-crates.txt"] = crate_notices(Path("target/messages.jsonl"))
    for codec in ("snappy", "zlib"):
        files[f"notices/{codec}.txt"] = Path("target/notices", codec).read_bytes()
    files["SOURCE.txt"] = (
        f"Source at commit {commit}\n{repo}/tree/{commit}\n\n"
        "See LICENSE for the workspace and crates/unastar/LICENSE for Unastar.\n"
        "bleveldb and bleveldb-sys declare AGPL-3.0-only (notices/AGPL-3.0-only.txt).\n"
        "Their bundled GPLv3 files are preserved under deps/.\n"
        "See notices/Apache-2.0.txt and crates/valentine_gen/protocolgen/data/NOTICE.md\n"
        "for the embedded CloudburstMC/Data shapes. See notices/rust-crates.txt for Rust dependencies.\n"
    ).encode()
    inventory = {name: hashlib.sha256(data).hexdigest() for name, data in files.items()}
    (bundle / "contents.json").write_text(json.dumps(inventory), encoding="utf-8")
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
        validate_archive(path, binary, json.loads((bundle / "contents.json").read_bytes()))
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
