"""Prepare updater files offline. Never upload, create a release or change keys."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import re
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT / "app/Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
REPO = "zeroproject-dev/zRemoteClient"
FORMATS = {"windows": ("zip", "zip", "universal"),
           "linux": ("AppImage", "raw", "tauri"),
           "darwin": ("app.tar.gz", "tar.gz", "tauri")}
WINDOWS = [
    "zRemoteClient.exe", "zRemoteClient.portable", "zrc-adapter.dll",
    "libfreerdp-client3.dll", "libfreerdp3.dll", "libwinpr3.dll",
    "libcrypto-3-x64__.dll", "libssl-3-x64__.dll", "libgcc_s_seh-1.dll",
    "libwinpthread-1.dll", "vcruntime140.dll", "zlib1__.dll",
]


def package(source, directory):
    """Flat archive. Never glob a running installation or ship local settings."""
    files = WINDOWS + [name for name in ["LEEME-README.txt", "THIRD-PARTY-NOTICES.txt"]
                       if (source / name).is_file()]
    for name in files:
        path = source / name
        if not path.is_file() or path.is_symlink() or not path.stat().st_size:
            raise ValueError(name)
    directory.mkdir(parents=True, exist_ok=True)
    result = directory / f"zRemoteClient-{VERSION}-windows-x86_64.zip"
    with zipfile.ZipFile(result, "x", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for name in files:
            archive.write(source / name, name)
    print(result)


def manifests(directory, notes):
    platforms, files = {}, []
    for os_name, (suffix, fmt, kind) in FORMATS.items():
        for arch in ["x86_64", "aarch64"]:
            target = f"{os_name}-{arch}"
            name = f"zRemoteClient-{VERSION}-{target}.{suffix}"
            path = directory / name
            if not path.is_file():
                continue
            size = path.stat().st_size
            if not 0 < size <= 256 * 1024**2 or path.is_symlink():
                raise ValueError(name)
            sig = (directory / (name + ".sig")).read_text(encoding="ascii").strip()
            lines = base64.b64decode(sig, validate=True).decode().splitlines()
            if len(lines) != 4 or not lines[2].startswith("trusted comment: "):
                raise ValueError(name)
            fields = lines[2].split("\t")
            if "version:" + VERSION not in fields or "file:" + name not in fields:
                raise ValueError("Invalid signed version or target: " + name)
            # Cryptographic verification is performed by Dizt and by the app.
            platforms[target] = {"url": f"https://github.com/{REPO}/releases/download/v{VERSION}/{name}",
                                 "signature": sig}
            files.append({"filename": name, "os": "macos" if os_name == "darwin" else os_name,
                          "arch": arch, "format": fmt, "update_only": True, "kind": kind,
                          "signature_path": name + ".sig", "size_bytes": size,
                          "digest": "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest()})
    if not files:
        raise ValueError("No signed files for " + VERSION)
    def save(filename, obj):
        (directory / filename).write_text(json.dumps(obj, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    save("dizt-updates.json", {"namespace": "zero", "project": "zremoteclient",
                               "version": VERSION, "artifacts": files})
    if re.fullmatch(r"\d+\.\d+\.\d+", VERSION):
        save("latest.json", {"version": VERSION, "notes": notes, "platforms": platforms})
    print(", ".join(platforms))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--windows", type=Path, help="Build the unsigned portable ZIP from this staged directory")
    parser.add_argument("--notes", default="")
    args = parser.parse_args()
    if args.windows:
        package(args.windows, args.directory)
    else:
        manifests(args.directory, args.notes)
