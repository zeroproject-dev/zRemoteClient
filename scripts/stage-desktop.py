"""Stage a local Linux desktop tree or macOS .app from Cargo's JSON build stream."""
import json
from pathlib import Path
import platform
import plistlib
import shutil
import subprocess
import sys


def outputs(messages):
    builds, binaries = {}, {}
    finished = False
    for line in messages:
        event = json.loads(line)
        kind = event["reason"]
        if kind == "build-script-executed":
            metadata = dict(event["env"])
            if "ZRC_IDENTIFIER" in metadata:
                builds[event["package_id"]] = (metadata, Path(event["out_dir"]))
        elif kind == "compiler-artifact" and event.get("executable"):
            binaries[event["package_id"]] = Path(event["executable"])
        elif kind == "build-finished":
            finished = event["success"]
    if not finished or len(builds) != 1:
        raise SystemExit("Expected one successful desktop build")
    package, (metadata, assets) = next(iter(builds.items()))
    return binaries[package], metadata, assets


def copy(source, dest):
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, dest)


def stage(adapter):
    exe, meta, assets = outputs(sys.stdin)
    product = meta["ZRC_PRODUCT"]
    app_id = meta["ZRC_IDENTIFIER"]
    arch = platform.machine().replace("arm64", "aarch64")
    if sys.platform == "darwin":
        root = Path("dist", f"macos-{arch}-next", f"{product}.app")
        bindir = root / "Contents/MacOS"
        info = assets / "Info.plist"
        with info.open("rb") as stream:
            plist = plistlib.load(stream)
        if plist["CFBundleIdentifier"] != app_id or plist["CFBundleExecutable"] != exe.name:
            raise SystemExit("Bundle identity does not match the executable")
        copy(info, root / "Contents/Info.plist")
        copy(assets / "AppIcon.icns", root / "Contents/Resources/AppIcon.icns")
        libdir = bindir / "lib"
        suffix = ".3.dylib"
    elif sys.platform == "linux":
        root = Path("dist", f"linux-{arch}-next")
        bindir = root / "usr/bin"
        libdir = root / "usr/lib"
        suffix = ".so.3"
        share = root / "usr/share"
        entry = f"{app_id}.desktop"
        copy(assets / entry, share / "applications" / entry)
        copy(assets / "icon.svg", share / "icons/hicolor/scalable/apps" / f"{app_id}.svg")
    else:
        raise SystemExit("Use desktop.ps1 on Windows")
    # Use the loader names from the pinned FreeRDP 3 ABI, without symlinks.
    for library in ("libfreerdp-client3", "libfreerdp3", "libwinpr3"):
        name = library + suffix
        copy(adapter.parent / "lib" / name, libdir / name)
    copy(exe, bindir / exe.name)
    copy(adapter, bindir / adapter.name)
    if sys.platform == "darwin":
        # Local testing only. No certificate, notarization or updater signing key.
        subprocess.run(["codesign", "--force", "--sign", "-", str(root)], check=True)
    print(root)


if __name__ == "__main__":
    stage(Path(sys.argv[1]))
