#!/usr/bin/env python3
"""Check a HerdPort release set, or cache it for this user's Linux/macOS core."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import tempfile

SOURCE = Path(__file__).resolve().parent
TARGETS = ("linux-x86_64", "linux-aarch64")


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def encode(obj):
    return (json.dumps(obj, indent=2, sort_keys=True) + "\n").encode()


def sha(data):
    return hashlib.sha256(data).hexdigest()


def load():
    latest = (SOURCE / "core/latest.json").read_bytes()
    spec = json.loads(latest)
    version = spec["version"]
    require(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version), "Unexpected version")
    require(isinstance(spec["generation"], int) and spec["generation"] > 0, "Bad generation")
    require(sorted(spec["targets"]) == sorted(TARGETS), "Expected Linux x86_64 and aarch64")
    versioned = "core/" + version + "/manifest.json"
    require(latest == (SOURCE / versioned).read_bytes(), "Release manifests disagree")
    data = {versioned: latest, "core/latest.json": latest}
    archives = {}
    for target in TARGETS:
        name = "herdr-core-" + target + ".tar.gz"
        key = "core/" + version + "/" + name
        block = spec["targets"][target]
        body = (SOURCE / key).read_bytes()
        require(sha(body) == block["sha256"], "Bad archive checksum for " + target)
        require(block["url"].startswith("file:///") and block["url"].endswith("/" + key),
                "Expected a local file URL for " + target)
        data[key] = body
        archives[target] = key
    data[Path(__file__).name] = Path(__file__).read_bytes()
    expected = "".join(sha(data[k]) + "  " + k + "\n" for k in sorted(data))
    require(expected == (SOURCE / "SHA256SUMS").read_text(encoding="ascii"),
            "Release file list or SHA-256 mismatch")
    return spec, data, archives, versioned


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check", action="store_true", help="only verify this distribution")
    mode.add_argument("--install", action="store_true", help="install the private release cache")
    parser.add_argument("--replace", action="store_true",
                        help="permit replacing the corresponding cached packages and manifests")
    args = parser.parse_args()
    spec, data, archives, versioned = load()
    print("Verified HerdPort core", spec["version"], "for", ", ".join(TARGETS))
    if args.check:
        return
    require(os.name == "posix", "Run in the Ubuntu or macOS account that will use HerdPort")
    base = Path.home()
    require(base.is_absolute() and base.is_dir(), "Invalid HOME")
    os.umask(0o077)
    for segment in (".local", "share", "herdport", "releases"):
        base /= segment
        require(not base.is_symlink(), "Unexpected symlink at " + str(base))
        base.mkdir(mode=0o700, exist_ok=True)
    require(base.resolve() != SOURCE, "Use the original bundle, separate from the private cache")
    for folder in (base / "core", base / "core" / spec["version"]):
        require(not folder.is_symlink(), "Unexpected symlink at " + str(folder))
        folder.mkdir(mode=0o700, exist_ok=True)
    # The core's file:// resolver uses native, absolute paths, without percent decoding.
    for target, key in archives.items():
        spec["targets"][target]["url"] = "file://" + str(base / key)
    data[versioned] = data["core/latest.json"] = encode(spec)
    write = []
    for key in [*archives.values(), versioned, "core/latest.json"]:
        dest = base / key
        require(not dest.is_symlink(), "Unexpected symlink at " + str(dest))
        if dest.exists():
            if dest.read_bytes() == data[key]:
                continue
            require(args.replace, "Cache already differs at " + str(dest) + ". Review before --replace.")
        write.append((dest, data[key]))
    # Verify everything before the first write. Publish manifests last.
    for dest, body in write:
        with tempfile.NamedTemporaryFile(dir=dest.parent, delete=False) as f:
            tmp = Path(f.name)
            try:
                f.write(body)
                f.flush()
                os.fsync(f.fileno())
                f.close()
                os.replace(tmp, dest)
            finally:
                if tmp.exists():
                    tmp.unlink()
    for key in [*archives.values(), versioned, "core/latest.json"]:
        require((base / key).read_bytes() == data[key], "Post-write check failed at " + key)
    print("Private release cache ready at", base, "- files changed", len(write))


if __name__ == "__main__":
    main()
