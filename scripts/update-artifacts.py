"""Prepare updater files offline. Never upload, create a release or change keys."""
import argparse
import json
from pathlib import Path
import platform
import plistlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
workspace = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--offline", "--locked", "--no-deps", "--format-version", "1"], cwd=ROOT))
PACKAGE, = [p for p in workspace["packages"] if "desktop" in (p["metadata"] or {})]
DESKTOP = PACKAGE["metadata"]["desktop"]
VERSION = PACKAGE["version"]
PRODUCT = DESKTOP["product-name"]
BINARY = PACKAGE["name"]
ARCH = platform.machine().replace("arm64", "aarch64")
REPO = PACKAGE["repository"]
NAMESPACE, PROJECT = DESKTOP["dizt-project"].split("/")
FORMATS = {"windows": ("zip", "zip", "universal"),
           "linux": ("AppImage", "raw", "tauri"),
           "darwin": ("app.tar.gz", "tar.gz", "tauri")}
WINDOWS = [
    f"{PRODUCT}.exe", f"{PRODUCT}.portable", "zrc-adapter.dll",
    "libfreerdp-client3.dll", "libfreerdp3.dll", "libwinpr3.dll",
    "libcrypto-3-x64__.dll", "libssl-3-x64__.dll", "libgcc_s_seh-1.dll",
    "libwinpthread-1.dll", "vcruntime140.dll", "zlib1__.dll",
]


def check_identity(exe):
    # Prevent shipping a stale build (or a laboratory build) that cannot
    # authenticate the next update from this checkout.
    key = (ROOT / "app/assets/updates.pub").read_bytes().strip()
    if not key or key not in exe.read_bytes():
        raise ValueError("The executable does not embed this project's update key")


def package(source, directory):
    """Flat archive. Never glob a running installation or ship local settings."""
    files = WINDOWS + [name for name in ["LEEME-README.txt", "THIRD-PARTY-NOTICES.txt"]
                       if (source / name).is_file()]
    for name in files:
        path = source / name
        if not path.is_file() or path.is_symlink() or not path.stat().st_size:
            raise ValueError(name)
    check_identity(source / f"{PRODUCT}.exe")
    directory.mkdir(parents=True, exist_ok=True)
    result = directory / f"{PRODUCT}-{VERSION}-windows-x86_64.zip"
    with zipfile.ZipFile(result, "x", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for name in files:
            archive.write(source / name, name)
    print(result)


def check_arch(header):
    machine = {"x86_64": 62, "aarch64": 183}
    if (ARCH not in machine or header[:6] != b"\x7fELF\x02\x01"
            or int.from_bytes(header[18:20], "little") != machine[ARCH]):
        raise ValueError("Expected a native 64-bit Linux binary")


def linux_libraries(libdir):
    # WinPR may link to a specific ICU major version that is missing on the
    # user's distribution. Keep these libraries private to this AppImage.
    deps = subprocess.check_output(["ldd", str(libdir / "libwinpr3.so.3")], text=True)
    if "not found" in deps:
        raise ValueError("Unresolved WinPR dependency")
    for line in deps.splitlines():
        match = re.match(r"\s*(lib(?:icu\w+|json-c)\.so\.[\d.]+) => (/\S+)", line)
        if match:
            name, path = match.groups()
            dest = libdir / name
            shutil.copyfile(path, dest)
            if name.startswith("libicu") and not name.startswith("libicudata"):
                subprocess.run(["patchelf", "--set-rpath", "$ORIGIN", str(dest)], check=True)


def linux_package(source, runtime, directory):
    """Create a type 2 image from the staged files and a trusted local runtime."""
    if sys.platform != "linux" or runtime is None:
        raise ValueError("Build on Linux with --runtime /path/to/type2-runtime")
    loader = runtime.read_bytes()
    check_arch(loader)
    if loader[8:11] != b"AI\x02":
        raise ValueError("Expected a type 2 AppImage runtime")
    check_identity(source / "usr/bin" / BINARY)
    with (source / "usr/bin" / BINARY).open("rb") as f:
        check_arch(f.read(20))
    directory.mkdir(parents=True, exist_ok=True)
    dest = directory / f"{PRODUCT}-{VERSION}-linux-{ARCH}.AppImage"
    app_id = DESKTOP["identifier"]
    with tempfile.TemporaryDirectory() as tmp:
        app = Path(tmp) / "AppDir"
        entry = f"usr/share/applications/{app_id}.desktop"
        icon = f"usr/share/icons/hicolor/scalable/apps/{app_id}.svg"
        for name in (entry, icon, f"usr/bin/{BINARY}", "usr/bin/zrc-adapter.so",
                     "usr/lib/libfreerdp-client3.so.3", "usr/lib/libfreerdp3.so.3", "usr/lib/libwinpr3.so.3"):
            (app / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source / name, app / name)
        linux_libraries(app / "usr/lib")
        notices = source / "THIRD-PARTY-NOTICES.txt"
        if notices.is_file():
            docs = app / "usr/share/doc" / BINARY
            docs.mkdir(parents=True)
            shutil.copyfile(notices, docs / notices.name)
        (app / "AppRun").symlink_to(f"usr/bin/{BINARY}")
        (app / Path(entry).name).symlink_to(entry)
        (app / Path(icon).name).symlink_to(icon)
        (app / ".DirIcon").symlink_to(icon)
        image = Path(tmp) / "payload.squashfs"
        subprocess.run(["mksquashfs", str(app), str(image), "-noappend", "-all-root",
                        "-no-xattrs", "-no-progress", "-quiet"], check=True)
        with dest.open("xb") as out, image.open("rb") as data:
            out.write(loader)
            shutil.copyfileobj(data, out)
    dest.chmod(0o755)
    print(dest)


def mac_libraries(bindir, executable):
    """Resolve the staged adapter's Homebrew dependencies inside the bundle."""
    libs = bindir / "lib"
    pending = [executable, bindir / "zrc-adapter.dylib", *libs.glob("*.dylib")]
    located = {}
    while pending:
        path = pending.pop()
        deps = subprocess.check_output(["/usr/bin/otool", "-L", str(path)], text=True).splitlines()[1:]
        edits = []
        if path.suffix == ".dylib":
            edits.extend(["-id", f"@rpath/{path.name}"])
            deps = deps[1:]  # LC_ID_DYLIB
        for line in deps:
            dep = line.strip().split(" (compatibility version", 1)[0]
            if dep.startswith(("/usr/lib/", "/System/Library/")):
                continue
            name = Path(dep).name
            bundled = libs / name
            if dep.startswith(("/opt/homebrew/", "/usr/local/")):
                real = Path(dep).resolve(strict=True)
                if located.setdefault(name, real) != real:
                    raise ValueError(f"Conflicting dependencies for {name}")
                if not bundled.exists():
                    shutil.copyfile(real, bundled)
                    bundled.chmod(0o755)
                    pending.append(bundled)
            elif not (dep.startswith(("@rpath/", "@loader_path/")) and bundled.is_file()):
                raise ValueError(f"Unbundled dependency: {dep}")
            prefix = "@loader_path/lib/" if path.parent == bindir else "@loader_path/"
            edits.extend(["-change", dep, prefix + name])
        if edits:
            subprocess.run(["/usr/bin/install_name_tool", *edits, str(path)], check=True)


def mac_package(source, directory):
    """Seal a self-contained copy ad hoc before signing the final archive."""
    if sys.platform != "darwin" or ARCH not in ("x86_64", "aarch64"):
        raise ValueError("Run --macos on the target Mac")
    directory.mkdir(parents=True, exist_ok=True)
    dest = directory / f"{PRODUCT}-{VERSION}-darwin-{ARCH}.app.tar.gz"
    contents = source / "Contents"
    check_identity(contents / "MacOS" / BINARY)
    with (contents / "Info.plist").open("rb") as stream:
        info = plistlib.load(stream)
    if (info["CFBundleIdentifier"] != DESKTOP["identifier"] or info["CFBundleExecutable"] != BINARY
            or info["CFBundleShortVersionString"] != VERSION.split("-")[0]):
        raise ValueError("Unexpected bundle identity or version")
    with tempfile.TemporaryDirectory() as tmp:
        app = Path(tmp) / f"{PRODUCT}.app"
        bindir = app / "Contents/MacOS"
        for name in ("Info.plist", "Resources/AppIcon.icns", f"MacOS/{BINARY}",
                     "MacOS/zrc-adapter.dylib", "MacOS/lib/libfreerdp-client3.3.dylib",
                     "MacOS/lib/libfreerdp3.3.dylib", "MacOS/lib/libwinpr3.3.dylib"):
            out = app / "Contents" / name
            out.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(contents / name, out)
            out.chmod(0o755 if name.startswith("MacOS/") else 0o644)
        exe = bindir / BINARY
        mac_libraries(bindir, exe)
        notices = source.parent / "THIRD-PARTY-NOTICES.txt"
        if notices.is_file():
            shutil.copyfile(notices, app / "Contents/Resources" / notices.name)
        for item in [*bindir.rglob("*.dylib"), app]:
            subprocess.run(["/usr/bin/codesign", "--force", "--sign", "-", "--timestamp=none", str(item)], check=True)
        subprocess.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", str(app)], check=True)
        subprocess.run([str(exe), "--zrc-updater-probe", VERSION], check=True,
                       env={"PATH": "/usr/bin:/bin"}, timeout=20)
        with tarfile.open(dest, "x:gz", format=tarfile.GNU_FORMAT) as tar:
            tar.add(app, arcname=app.name)
    print(dest)


def manifests(directory, notes):
    platforms, files = {}, []
    paths = [directory / f"{PRODUCT}-{VERSION}-{os_name}-{arch}.{suffix}"
             for os_name, (suffix, _, _) in FORMATS.items() for arch in ("x86_64", "aarch64")]
    packages = [str(p.resolve()) for p in paths if p.is_file() and not p.is_symlink()]
    if not packages or any(p.is_symlink() for p in paths):
        raise ValueError("Expected regular update packages for " + VERSION)
    verified = json.loads(subprocess.check_output([
        "cargo", "run", "--offline", "--locked", "--profile", "lab", "-p", BINARY,
        "--example", "verify_update", "--", *packages], cwd=ROOT))
    for os_name, (suffix, fmt, kind) in FORMATS.items():
        for arch in ["x86_64", "aarch64"]:
            target = f"{os_name}-{arch}"
            name = f"{PRODUCT}-{VERSION}-{target}.{suffix}"
            path = directory / name
            if not path.is_file():
                continue
            item = verified[name]
            sig = item["signature"]
            platforms[target] = {"url": f"{REPO}/releases/download/v{VERSION}/{name}",
                                 "signature": sig}
            files.append({"filename": name, "os": "macos" if os_name == "darwin" else os_name,
                          "arch": arch, "format": fmt, "update_only": True, "kind": kind,
                          "signature_path": name + ".sig", "size_bytes": item["size_bytes"],
                          "digest": item["digest"]})
    if not files:
        raise ValueError("No signed files for " + VERSION)
    def save(filename, obj):
        (directory / filename).write_text(json.dumps(obj, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    save("dizt-updates.json", {"namespace": NAMESPACE, "project": PROJECT,
                               "version": VERSION, "artifacts": files})
    if re.fullmatch(r"\d+\.\d+\.\d+", VERSION):
        save("latest.json", {"version": VERSION, "notes": notes, "platforms": platforms})
    (directory / "SHA256SUMS").write_bytes("".join(
        f"{item['digest'].split(':')[1]}  {item['filename']}\n" for item in files).encode("ascii"))
    print(", ".join(platforms))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--windows", type=Path, help="Build the portable ZIP from a staged directory")
    group.add_argument("--macos", type=Path, help="Build a .app.tar.gz from the staged .app")
    group.add_argument("--linux", type=Path, help="Build an AppImage from the staged Linux tree")
    parser.add_argument("--runtime", type=Path, help="Trusted local type 2 AppImage runtime for --linux")
    parser.add_argument("--notes", default="")
    args = parser.parse_args()
    if args.windows:
        package(args.windows, args.directory)
    elif args.macos:
        mac_package(args.macos, args.directory)
    elif args.linux:
        linux_package(args.linux, args.runtime, args.directory)
    else:
        manifests(args.directory, args.notes)
