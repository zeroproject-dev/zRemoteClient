//! A separate process waits for every client using this installation to exit.
//! No PID termination, elevation, shell commands or instructions from the feed.
use super::feed::Release;
#[cfg(any(windows, target_os = "macos"))]
use crate::identity;
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const APPLY: &str = "--zrc-updater-worker";
#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;
const PROBE: &str = "--zrc-updater-probe";
const LOCK: &str = ".zrc-update.lock";
static OWNER: OnceLock<File> = OnceLock::new();

fn target() -> Result<PathBuf> {
    let exe = std::env::current_exe()?.canonicalize()?;
    #[cfg(windows)]
    {
        // Do not self-update a cargo target, Store or package-manager installation.
        ensure!(
            exe.parent()
                .is_some_and(|p| p.join("zrc-adapter.dll").is_file()
                    && p.join(identity::PORTABLE_MARKER).is_file())
        );
        Ok(exe)
    }
    #[cfg(target_os = "linux")]
    {
        let mount =
            PathBuf::from(std::env::var_os("APPDIR").context("AppImage")?).canonicalize()?;
        ensure!(exe.starts_with(mount));
        let file =
            PathBuf::from(std::env::var_os("APPIMAGE").context("AppImage")?).canonicalize()?;
        ensure!(file.extension().is_some_and(|e| e == "AppImage") && file.is_file());
        Ok(file)
    }
    #[cfg(target_os = "macos")]
    {
        let app = exe.ancestors().nth(3).context("bundle")?;
        ensure!(
            app.ends_with(identity::MAC_BUNDLE)
                && exe == app.join(identity::MAC_EXECUTABLE)
                && !app.join("Contents/_MASReceipt/receipt").exists()
        );
        Ok(app.to_owned())
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = exe;
        bail!("unsupported")
    }
}
fn parent(p: &Path) -> Result<&Path> {
    p.parent().context("directory")
}
fn lock(root: &Path) -> Result<File> {
    Ok(File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join(LOCK))?)
}
pub(crate) fn enabled() -> bool {
    OWNER.get().is_some()
}

pub(crate) fn entry() -> Result<bool> {
    let mode = std::env::args_os().nth(1);
    if mode.as_deref() == Some(std::ffi::OsStr::new(PROBE)) {
        ensure!(
            std::env::args_os()
                .nth(2)
                .is_some_and(|v| v == super::VERSION)
        );
        crate::native::update_probe()?;
        return Ok(true);
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new(APPLY)) {
        let result = worker();
        if result.is_err() {
            record_failure()
        }
        result?;
        return Ok(true);
    }
    if !cfg!(any(test, feature = "test-desktop"))
        && let Ok(t) = target()
        && let Ok(file) = lock(parent(&t)?)
    {
        // Refuse to run a mixture of old code and new libraries during a swap.
        if file.try_lock_shared().is_err() {
            bail!("Installation busy")
        }
        let _ = OWNER.set(file);
    }
    Ok(false)
}

fn report() -> Option<PathBuf> {
    crate::profiles::file().map(|p| p.with_file_name("update-failed"))
}
pub(super) fn record_failure() {
    if let Some(p) = report()
        && let Some(dir) = p.parent()
    {
        let _ = fs::create_dir_all(dir);
        let _ = fs::write(p, b"1");
    }
}
pub(super) fn failed() -> bool {
    report().is_some_and(|p| fs::remove_file(p).is_ok())
}

fn quiet(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    cmd.env_remove("ZRC_ADAPTER")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd
}
fn runner() -> Result<PathBuf> {
    #[cfg(windows)]
    {
        // The worker cannot keep the old exe or the redistributable locked.
        let exe = target()?;
        let cache = identity::directories()
            .context("cache")?
            .cache_dir()
            .join("updater")
            .join(super::VERSION);
        fs::create_dir_all(&cache)?;
        for file in ["vcruntime140.dll", "zRemoteUpdater.exe"] {
            let source = if file.ends_with(".exe") {
                exe.clone()
            } else {
                parent(&exe)?.join(file)
            };
            let mut copy = tempfile::NamedTempFile::new_in(&cache)?;
            std::io::copy(&mut File::open(source)?, &mut copy)?;
            copy.persist(cache.join(file))?;
        }
        Ok(cache.join("zRemoteUpdater.exe"))
    }
    #[cfg(target_os = "linux")]
    {
        target()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Ok(std::env::current_exe()?)
    }
}

// The path is generated by this client, not taken from an update manifest.
// Staging stays outside the installation until the signature is checked again.
pub(super) fn queue(package: TempDir, r: &Release) -> Result<()> {
    ensure!(enabled());
    let target = target()?;
    let mut child = quiet(&runner()?)
        .arg(APPLY)
        .current_dir(parent(&target)?)
        .stdin(Stdio::piped())
        .spawn()?;
    let mut pipe = child.stdin.take().context("worker")?;
    serde_json::to_writer(&mut pipe, &(&target, package.path(), r))?;
    pipe.flush()?;
    let _ = package.keep();
    drop(pipe);
    Ok(())
}

fn worker() -> Result<()> {
    let (dest, stage, r): (PathBuf, PathBuf, Release) =
        serde_json::from_reader(std::io::stdin().take(128 * 1024))?;
    ensure!(dest.is_absolute() && dest.canonicalize()? == dest);
    #[cfg(windows)]
    ensure!(
        dest.file_name().is_some_and(|s| s
            .to_string_lossy()
            .eq_ignore_ascii_case(identity::WINDOWS_EXE))
            && parent(&dest)?.join(identity::PORTABLE_MARKER).is_file()
    );
    #[cfg(not(windows))]
    ensure!(target()? == dest);
    ensure!(
        stage
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("zrc-package-"))
    );
    ensure!(stage.canonicalize()?.parent() == Some(std::env::temp_dir().canonicalize()?.as_path()));
    let payload = stage.join("payload");
    // Verify precisely the bytes handed to the decoder, even if the original
    // staged file has been replaced since the download finished.
    let mut bytes = Vec::new();
    File::open(&payload)?
        .take(256 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    let verification = r.verify(&bytes[..]);
    let _ = fs::remove_file(&payload);
    let _ = fs::remove_dir(&stage);
    verification?;
    let root = parent(&dest)?;
    let guard = lock(root)?;
    let deadline = Instant::now() + Duration::from_secs(25);
    while guard.try_lock().is_err() {
        if Instant::now() > deadline {
            bail!("Another client is still running")
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    // All files are first extracted to the same filesystem as their target.
    let scratch = tempfile::Builder::new()
        .prefix(".zrc-swap-")
        .tempdir_in(root)?;
    let files = extract(&bytes, &dest, scratch.path(), &r.version)?;
    drop(bytes);
    swap(root, scratch, &files, || probe(&dest, &r.version))
}

fn probe(dest: &Path, version: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let dest = &dest.join(identity::MAC_EXECUTABLE);
    let mut child = quiet(dest).args([PROBE, version]).spawn()?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "startup probe");
            return Ok(());
        }
        if Instant::now() > deadline {
            // This is our own headless version probe, never an interactive session.
            child.kill()?;
            child.wait()?;
            bail!("startup timeout")
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn swap(
    root: &Path,
    scratch: TempDir,
    names: &[PathBuf],
    probe: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let backup = scratch.path().join("previous");
    fs::create_dir(&backup)?;
    let mut moved = Vec::new();
    let mut installed = Vec::new();
    let result = (|| -> Result<()> {
        for name in names {
            let current = root.join(name);
            ensure!(name.components().count() == 1 && !current.is_symlink());
            if current.try_exists()? {
                ensure!(current.is_file() == scratch.path().join(name).is_file());
                fs::rename(&current, backup.join(name))?;
                moved.push(name);
            }
            fs::rename(scratch.path().join(name), &current)?;
            installed.push(name);
        }
        probe()
    })();
    if result.is_err() {
        let mut failed = false;
        for name in installed.into_iter().rev() {
            failed |= fs::rename(root.join(name), scratch.path().join(name)).is_err();
        }
        for name in moved.into_iter().rev() {
            failed |= fs::rename(backup.join(name), root.join(name)).is_err();
        }
        if failed {
            let _ = scratch.keep(); // Preserve originals for manual recovery.
            bail!("rollback")
        }
    }
    result
}

#[cfg(windows)]
fn extract(bytes: &[u8], _: &Path, dir: &Path, _: &str) -> Result<Vec<PathBuf>> {
    const FILES: &[&str] = &[
        "libcrypto-3-x64__.dll",
        "libssl-3-x64__.dll",
        "libwinpthread-1.dll",
        "libgcc_s_seh-1.dll",
        "libfreerdp3.dll",
        "libfreerdp-client3.dll",
        "libwinpr3.dll",
        "zlib1__.dll",
        "vcruntime140.dll",
        "zrc-adapter.dll",
        identity::PORTABLE_MARKER,
        identity::WINDOWS_EXE,
    ];
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    ensure!(zip.len() <= 16);
    let mut left = 512 * 1024 * 1024u64;
    let mut names = Vec::new();
    for i in 0..zip.len() {
        let f = zip.by_index(i)?;
        ensure!(f.is_file() && !f.is_symlink());
        let name = f.name().to_owned();
        ensure!(
            FILES.contains(&name.as_str())
                || matches!(
                    name.as_str(),
                    "LEEME-README.txt" | "THIRD-PARTY-NOTICES.txt"
                )
        );
        let path = dir.join(&name);
        let mut file = File::create_new(&path)?;
        let written = std::io::copy(&mut f.take(left + 1), &mut file)?;
        ensure!(written > 0 && written <= left);
        left -= written;
        file.sync_all()?;
        names.push(PathBuf::from(name));
    }
    ensure!(FILES.iter().all(|s| dir.join(s).is_file()));
    names.sort_by_key(|x| x.ends_with(identity::WINDOWS_EXE));
    Ok(names)
}

#[cfg(target_os = "linux")]
fn extract(bytes: &[u8], dest: &Path, dir: &Path, _: &str) -> Result<Vec<PathBuf>> {
    use std::os::unix::fs::PermissionsExt;
    ensure!(bytes.starts_with(b"\x7fELF") && bytes.get(8..11) == Some(&b"AI\x02"[..]));
    let name = PathBuf::from(dest.file_name().context("filename")?);
    let path = dir.join(&name);
    let mut f = File::create_new(&path)?;
    f.write_all(bytes)?;
    f.set_permissions(fs::Permissions::from_mode(0o755))?;
    f.sync_all()?;
    Ok(vec![name])
}
#[cfg(target_os = "macos")]
fn extract(bytes: &[u8], _: &Path, dir: &Path, version: &str) -> Result<Vec<PathBuf>> {
    use std::os::unix::fs::PermissionsExt;
    let name = PathBuf::from(identity::MAC_BUNDLE);
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(bytes).take(1024 * 1024 * 1024));
    let mut left = 768 * 1024 * 1024u64;
    for (i, entry) in tar.entries()?.enumerate() {
        let entry = entry?;
        let path = entry.path()?.into_owned();
        ensure!(
            i < 20000
                && path.starts_with(&name)
                && path
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
        );
        let out = dir.join(path);
        if entry.header().entry_type().is_dir() {
            fs::create_dir_all(out)?;
            continue;
        }
        ensure!(entry.header().entry_type().is_file());
        fs::create_dir_all(parent(&out)?)?;
        let mode = entry.header().mode()?;
        let mut f = File::create_new(out)?;
        let n = std::io::copy(&mut entry.take(left + 1), &mut f)?;
        ensure!(n <= left);
        left -= n;
        f.set_permissions(fs::Permissions::from_mode(if mode & 0o111 != 0 {
            0o755
        } else {
            0o644
        }))?;
    }
    verify_bundle(&dir.join(&name), version)?;
    Ok(vec![name])
}

// The signed archive authenticates the publisher. macOS also needs an intact
// code signature, which can be ad hoc. Leave launch policy to the OS.
#[cfg(target_os = "macos")]
fn verify_bundle(bundle: &Path, version: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let binary = fs::metadata(bundle.join(identity::MAC_EXECUTABLE))?;
    ensure!(binary.is_file() && binary.permissions().mode() & 0o111 != 0);
    ensure!(!bundle.join("Contents/_MASReceipt").try_exists()?);
    let v = semver::Version::parse(version)?;
    let numeric = format!("{}.{}.{}", v.major, v.minor, v.patch);
    let info = bundle.join("Contents/Info.plist");
    ensure!(fs::metadata(&info)?.len() <= 256 * 1024);
    for (key, expected) in [
        ("CFBundleIdentifier", identity::ID),
        ("CFBundleExecutable", env!("CARGO_PKG_NAME")),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", &numeric),
        ("CFBundleVersion", &numeric),
    ] {
        let value = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(&info)
            .output()?;
        ensure!(
            value.status.success()
                && std::str::from_utf8(&value.stdout)?.trim_end_matches('\n') == expected,
            "Invalid {key}"
        );
    }
    ensure!(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(bundle)
            .status()?
            .success()
    );
    Ok(())
}
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn extract(_: &[u8], _: &Path, _: &Path, _: &str) -> Result<Vec<PathBuf>> {
    bail!("unsupported")
}
