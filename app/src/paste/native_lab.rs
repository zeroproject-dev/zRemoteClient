//! Opt-in integration probe for isolated Windows, Xvfb and Sway labs.
//! No clipboard object is created until Windows confirms a fresh private
//! noninteractive station. The process never switches back to WinSta0.
use super::{Channel, Direction, Media, Payload, Shortcut, encode, host};
use anyhow::{Result, anyhow, ensure};
use std::{path::Path, sync::Arc, time::Instant};

pub struct Desktop {
    peer: arboard::Clipboard,
    rt: tokio::runtime::Runtime,
    retained: host::Retained,
}

#[cfg(windows)]
fn isolate() -> Result<()> {
    use std::ptr::null;
    use windows_sys::Win32::{
        Foundation::GENERIC_ALL,
        System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
        UI::WindowsAndMessaging::{CWF_CREATE_ONLY, WSF_VISIBLE},
    };
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let name: Vec<_> = format!("zrcLab_{}_{nonce}", std::process::id())
        .encode_utf16()
        .chain([0])
        .collect();
    let mut actual = [0u16; 128];
    let mut flags = USEROBJECTFLAGS::default();
    let mut written = 0;
    // SAFETY: All strings are NUL terminated, pointers refer to local buffers
    // of the indicated size. Station and desktop must outlive every worker,
    // including the clipboard owner, so the OS closes them on process exit.
    unsafe {
        let original = GetProcessWindowStation();
        let station = CreateWindowStationW(name.as_ptr(), CWF_CREATE_ONLY, GENERIC_ALL, null());
        ensure!(
            !station.is_null() && station != original,
            "Creating private window station failed: {}",
            std::io::Error::last_os_error()
        );
        ensure!(
            SetProcessWindowStation(station) != 0 && GetProcessWindowStation() == station,
            "Private window station unavailable"
        );
        ensure!(
            GetUserObjectInformationW(
                station,
                UOI_FLAGS,
                std::ptr::from_mut(&mut flags).cast(),
                size_of_val(&flags) as u32,
                &mut written
            ) != 0
                && flags.dwFlags & WSF_VISIBLE as u32 == 0,
            "Refusing an interactive station"
        );
        ensure!(
            GetUserObjectInformationW(
                station,
                UOI_NAME,
                actual.as_mut_ptr().cast(),
                size_of_val(&actual) as u32,
                &mut written
            ) != 0
                && actual.get(..name.len()) == Some(&name[..]),
            "Unverified window station"
        );
        let desk = CreateDesktopW(
            windows_sys::w!("Default"),
            null(),
            null(),
            0,
            GENERIC_ALL,
            null(),
        );
        ensure!(
            !desk.is_null()
                && SetThreadDesktop(desk) != 0
                && GetThreadDesktop(GetCurrentThreadId()) == desk
                && GetProcessWindowStation() == station,
            "Desktop isolation failed"
        );
    }
    Ok(())
}
#[cfg(not(windows))]
fn isolate() -> Result<()> {
    anyhow::bail!("Windows private station required")
}

#[cfg(all(target_os = "linux", not(test)))]
pub(crate) fn private_linux() -> bool {
    Path::new("/.dockerenv").is_file()
        && std::fs::read_dir("/sys/class/net").is_ok_and(|entries| entries.count() == 1)
        && Path::new("/sys/class/net/lo").exists()
}

#[cfg(all(target_os = "linux", not(test)))]
pub(crate) fn private_sway() -> bool {
    use std::os::unix::fs::FileTypeExt;
    let root = Path::new("/tmp/zrc-wayland");
    let socket = |p: &Path| {
        p.parent() == Some(root)
            && p.symlink_metadata()
                .is_ok_and(|m| m.file_type().is_socket())
    };
    std::env::var("XDG_RUNTIME_DIR").as_deref() == Ok("/tmp/zrc-wayland")
        && std::env::var_os("DISPLAY").is_none()
        && std::env::var("WAYLAND_DISPLAY")
            .is_ok_and(|s| s.starts_with("wayland-") && socket(&root.join(s)))
        && std::env::var("SWAYSOCK")
            .is_ok_and(|s| s.starts_with("/tmp/zrc-wayland/sway-ipc.") && socket(Path::new(&s)))
}

impl Desktop {
    pub fn create() -> Result<Self> {
        #[cfg(all(target_os = "linux", not(test)))]
        if let Some(mode) = std::env::var_os("ZRC_TEST_THUNAR") {
            if mode == "wayland" {
                ensure!(
                    private_linux() && private_sway(),
                    "Private Sway laboratory required"
                );
                return Self::open();
            }
            return Self::xvfb();
        }
        isolate()?;
        Self::open()
    }

    #[cfg(all(target_os = "linux", not(test)))]
    pub fn xvfb() -> Result<Self> {
        let auth = std::env::var("XAUTHORITY").unwrap_or_default();
        let display = std::env::var("DISPLAY").unwrap_or_default();
        ensure!(
            private_linux()
                && auth.starts_with("/tmp/xvfb-run.")
                && auth.ends_with("/Xauthority")
                && display
                    .strip_prefix(':')
                    .is_some_and(|s| s.parse::<u16>().is_ok())
                && std::env::var_os("WAYLAND_DISPLAY").is_none(),
            "Requires the private Xvfb and loopback Docker laboratory"
        );
        Self::open()
    }

    fn open() -> Result<Self> {
        Ok(Self {
            peer: arboard::Clipboard::new()?,
            rt: tokio::runtime::Builder::new_current_thread().build()?,
            retained: Default::default(),
        })
    }

    pub fn offer(&mut self, clip: &Channel, text: &str, stage: u8, path: &Path) -> Result<bool> {
        let generation = {
            let mut s = clip.0.lock().unwrap();
            if !s.ready || s.waiting.is_some() || s.access != Some(Direction::Both) {
                return Ok(false);
            }
            s.cancel();
            s.chord = Some(Shortcut {
                key: 47,
                ctrl: true,
                shift: false,
            });
            s.generation
        };
        match stage {
            0 => self.peer.set_text(text.to_owned())?,
            1 => self.peer.set_image(arboard::ImageData {
                width: 32,
                height: 20,
                bytes: std::borrow::Cow::Owned([145, 93, 27, 255].repeat(32 * 20)),
            })?,
            _ => {
                #[cfg(all(target_os = "linux", not(test)))]
                if std::env::var_os("ZRC_TEST_THUNAR").is_some() {
                    thunar("copy", Some(path))?;
                } else {
                    self.peer.set().file_list(&[path])?;
                }
                #[cfg(not(all(target_os = "linux", not(test))))]
                self.peer.set().file_list(&[path])?;
                ensure!(
                    self.peer.get().file_list()? == [path],
                    "Unexpected native file list"
                );
            }
        }
        let loaded = self
            .rt
            .block_on(host::read(clip.clone(), generation))
            .map_err(|e| anyhow!(e))?;
        let payload = match (stage, loaded.as_deref()) {
            (0, None) => {
                let value = self.peer.get_text()?;
                ensure!(value == text, "Invalid outgoing Unicode text");
                Arc::new(Payload::Text(
                    encode(&value).ok_or_else(|| anyhow!("Cannot encode test value"))?,
                ))
            }
            (1, Some(Payload::Image { .. })) | (2, Some(Payload::Files(_))) => loaded.unwrap(),
            _ => anyhow::bail!("Native clipboard format mismatch at stage {stage}"),
        };
        let mut s = clip.0.lock().unwrap();
        if s.generation != generation || s.access != Some(Direction::Both) {
            return Ok(false);
        }
        s.offer = Some((Instant::now(), payload));
        Ok(true)
    }

    pub fn verify_text(&mut self, reply: &str) -> Result<()> {
        self.peer.set_text(reply.to_owned())?;
        ensure!(
            self.peer.get_text()? == reply,
            "Native Unicode round trip failed"
        );
        Ok(())
    }

    pub fn receive(&mut self, clip: &Channel) -> Result<(bool, bool)> {
        let Some((ticket, media)) = clip.take_media() else {
            return Ok((false, false));
        };
        let is_image = matches!(media, Media::Image(..));
        self.rt.block_on(host::publish(
            clip.clone(),
            ticket,
            media,
            self.retained.clone(),
        ));
        ensure!(clip.warning().is_none(), "Unable to publish native media");
        if is_image {
            let img = self.peer.get_image()?;
            ensure!(
                img.width == 32
                    && img.height == 20
                    && img
                        .bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|p| p[..3] == [27, 93, 145]),
                "Native image mismatch"
            );
            return Ok((true, false));
        }
        let files = self.peer.get().file_list()?;
        let root = self.retained.lock().unwrap();
        ensure!(
            files.len() == 1
                && root
                    .as_ref()
                    .is_some_and(|dir| files[0] == dir.path().join("zrc-response.txt")),
            "Native file list mismatch"
        );
        ensure!(
            std::fs::read(&files[0])? == b"zrc-reply-2026",
            "Native file content mismatch"
        );
        drop(root);
        #[cfg(all(target_os = "linux", not(test)))]
        if std::env::var_os("ZRC_TEST_THUNAR").is_some() {
            thunar("paste", None)?;
        }
        Ok((false, true))
    }
}

#[cfg(all(target_os = "linux", not(test)))]
fn thunar(action: &str, path: Option<&Path>) -> Result<()> {
    let result = std::process::Command::new("/usr/bin/timeout")
        .args(["15", "/bin/bash", "/opt/probe/thunar.sh", action])
        .args(path)
        .stdin(std::process::Stdio::null())
        .status()?;
    ensure!(result.success(), "Thunar {action} failed");
    Ok(())
}
