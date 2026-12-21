"""Assemble only explicit release inputs. Never copy a workspace or user profile."""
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
import tomllib

HERE = Path(__file__).resolve().parent
CORE = Path("input-core")
CRATE = CORE / "crates/herdr-core"
ARCHES = {"x86_64": 62, "aarch64": 183}


def require(condition, error):
    if not condition:
        raise SystemExit(error)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def encode(obj):
    return (json.dumps(obj, indent=2, sort_keys=True) + "\n").encode()


def version(directory):
    value = tomllib.loads((directory / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    require(re.fullmatch(r"\d+\.\d+\.\d+", value), "Unexpected version")
    return value


def archive(path, files):
    path.parent.mkdir(exist_ok=True, parents=True)
    with tarfile.open(path, "w:gz", format=tarfile.USTAR_FORMAT) as tar:
        for name, data in files.items():
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            entry.mode = 0o755 if name == "herdr-core" else 0o644
            tar.addfile(entry, io.BytesIO(data))
    with tarfile.open(path) as tar:
        require(tar.getnames() == list(files), f"Unexpected archive members in {path}")
        for entry in tar:
            require(entry.isfile() and tar.extractfile(entry).read() == files[entry.name],
                    f"Archive check failed for {entry.name}")


def check_core(src, revision, expected):
    require((src / "core-revision").read_text().strip() == revision, f"Wrong core revision in {src}")
    require((src / "core-version").read_text().strip() == expected, f"Wrong version in {src}")


def check_artwork(exe):
    require(Path("assets/icons/herdport.png").read_bytes() in exe, "HerdPort window artwork missing")
    for old in ("assets/icons/herdr-ui-icon-clean.png", "defaults/frame/welcome/herdr.png",
                "defaults/mods/win98/img/splash.png"):
        require(Path(old).read_bytes() not in exe, f"Unexpected upstream artwork from {old}")


def assemble(windows, revision, core_revision, run):
    root = Path("stage")
    root.mkdir()
    payload = root if windows else root / "Applications/HerdPort.app/Contents/Resources"
    payload.mkdir(parents=True, exist_ok=True)
    app_version, core_version = version(Path(".")), version(CRATE)
    generation = int(re.search(r"pub const GENERATION: u32 = (\d+);",
                               (CRATE / "src/api.rs").read_text(encoding="utf-8"))[1])
    build = {"app": {"version": app_version, "revision": revision},
             "core": {"version": core_version + "-herdport", "revision": core_revision, "linux": {}},
             "build": run}
    if windows:
        exe = Path("inputs/native-windows-x86_64/herdr-app.exe").read_bytes()
        require(exe[:2] == b"MZ" and b"HERDPORT_HOME" in exe and b"HERDPORT_LOOP_TEST" not in exe
                and b"HERDPORT_TEST_BRIDGE" not in exe, "Wrong Windows build")
        require(exe[int.from_bytes(exe[60:64], "little"):][:6] == b"PE\0\0\x64\x86", "Expected x64 PE")
        check_artwork(exe)
        (payload / "HerdPort.exe").write_bytes(exe)
        build["app"]["sha256"] = sha(exe)
    else:
        for arch in ARCHES:
            src = Path("inputs/native-macos-" + arch)
            check_core(src, core_revision, core_version)
            check_artwork((src / "herdr-app").read_bytes())

    core = payload / "core"
    core.mkdir()
    notices = {"LICENSE": (CORE / "LICENSE").read_bytes(),
               "THIRD-PARTY-NOTICES": (CRATE / "THIRD-PARTY-NOTICES").read_bytes()}
    for name, notice in notices.items():
        require(notice and Path(name).stat().st_size, f"Empty {name}")
        (core / name).write_bytes(notice)
        shutil.copyfile(name, payload / name)
    shutil.copyfile(HERE / "HERDPORT.txt", payload / "HERDPORT.txt")

    releases = payload / "releases"
    targets = {}
    for arch, machine in ARCHES.items():
        target = "linux-" + arch
        src = Path("inputs/native-" + target)
        check_core(src, core_revision, core_version)
        elf = (src / "herdr-core").read_bytes()
        require(elf[:6] == b"\x7fELF\x02\x01" and int.from_bytes(elf[18:20], "little") == machine,
                f"Expected a 64-bit {arch} ELF")
        build["core"]["linux"][target] = sha(elf)
        if windows:
            (core / target).mkdir()
            (core / target / "herdr-core").write_bytes(elf)
            (core / target / "herdr-core.sha256").write_bytes((sha(elf) + "  herdr-core\n").encode())
        key = f"core/{core_version}/herdr-core-{target}.tar.gz"
        archive(releases / key, {"herdr-core": elf, **notices})
        # The cache installer replaces the placeholder with the local user's path.
        targets[target] = {"url": "file:///herdport/releases/" + key, "sha256": sha((releases / key).read_bytes())}

    spec = encode({"version": core_version, "generation": generation, "notes": "HerdPort core", "targets": targets})
    (releases / "core" / core_version / "manifest.json").write_bytes(spec)
    (releases / "core/latest.json").write_bytes(spec)
    installer = releases / "install-releases.py"
    shutil.copyfile(HERE / installer.name, installer)
    files = sorted((p.relative_to(releases).as_posix(), p) for p in releases.rglob("*") if p.is_file())
    (releases / "SHA256SUMS").write_bytes("".join(f"{sha(p.read_bytes())}  {k}\n" for k, p in files).encode())
    subprocess.run([sys.executable, "-B", str(installer), "--check"], check=True)
    (payload / "BUILD.json").write_bytes(encode(build))
    return app_version, core_version


if __name__ == "__main__":
    os_name = os.environ["RUNNER_OS"]
    require(os_name in ("Windows", "macOS"), "Expected an installer runner")
    run = int(os.environ["GITHUB_RUN_NUMBER"])
    app, core = assemble(os_name == "Windows", os.environ["GITHUB_SHA"], os.environ["CORE_SHA"], run)
    with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as f:
        print(f"APP_VERSION={app}\nCORE_VERSION={core}\nPACKAGE_NAME=HerdPort-{app}-r{run}", file=f)
    Path("dist").mkdir()
