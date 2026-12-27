//! Local device grants are deliberately excluded from templates and portable catalogs.
use crate::{App, Engine, Job, Message, Task, tr};
use serde::{Deserialize, Serialize};
use std::path::Path;
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sharing {
    pub drive: Option<String>,
    pub printers: bool,
}
pub const INVALID: &str = "Elige una carpeta local existente con una ruta absoluta.";
pub const UNAVAILABLE: &str =
    "Este adaptador no incluye impresión. Desactiva la redirección de impresoras.";
impl Sharing {
    pub fn empty(&self) -> bool {
        self.drive.is_none() && !self.printers
    }
    pub fn validate(&self, engine: Engine) -> Result<(), &'static str> {
        if self.empty() {
            return Ok(());
        }
        if engine != Engine::FreeRDP {
            return Err("Los recursos locales requieren FreeRDP.");
        }
        if let Some(path) = &self.drive {
            let p = Path::new(path);
            #[cfg(windows)]
            if !matches!(p.components().next(),Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(),std::path::Prefix::Disk(_)))
            {
                return Err(INVALID);
            }
            if !p.is_absolute() || path.chars().any(char::is_control) || !p.is_dir() {
                return Err(INVALID);
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub enum Action {
    Expand,
    Drive(bool),
    Path(String),
    Printers(bool),
    Pick,
    Chosen(u64, Result<Option<String>, &'static str>),
}
impl App {
    pub fn sharing(&mut self, action: Action) -> Job {
        use Action::*;
        if !self.form_open || self.account_busy || self.form.engine != Engine::FreeRDP {
            return Task::none();
        }
        let share = &mut self.form.sharing;
        match action {
            Expand => self.desk.resources = !self.desk.resources,
            Drive(yes) => share.drive = yes.then(String::new),
            Path(path) => {
                if share.drive.is_some() {
                    share.drive = Some(path)
                }
            }
            Printers(on) => share.printers = on,
            Pick => {
                self.desk.pick_folder = self.desk.pick_folder.wrapping_add(1);
                let ticket = self.desk.pick_folder;
                return Task::perform(
                    async {
                        tokio::task::spawn_blocking(|| {
                            select("Elige la carpeta que podrá modificar el remoto")
                        })
                        .await
                        .unwrap_or(Err(INVALID))
                    },
                    move |selection| Message::Resources(Chosen(ticket, selection)),
                );
            }
            Chosen(ticket, result) if ticket == self.desk.pick_folder && share.drive.is_some() => {
                match result {
                    Ok(Some(path)) => share.drive = Some(path),
                    Err(error) => self.feedback = Some((error.into(), true)),
                    _ => {}
                }
            }
            Chosen(..) => {}
        }
        Task::none()
    }
}

#[cfg(windows)]
pub fn select(title: &'static str) -> Result<Option<String>, &'static str> {
    use windows_sys::Win32::{System::Com::*, UI::Shell::*};
    let label: Vec<u16> = tr(title).encode_utf16().chain([0]).collect();
    let mut name = [0u16; 260];
    let mut path = [0u16; 260];
    // SAFETY: the picker runs synchronously in a fresh STA on this worker.
    // Both buffers hold MAX_PATH wide characters. Release the returned PIDL here.
    unsafe {
        let hr = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        if hr < 0 {
            return Err(INVALID);
        }
        let info = BROWSEINFOW {
            pszDisplayName: name.as_mut_ptr(),
            lpszTitle: label.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
            ..Default::default()
        };
        let pidl = SHBrowseForFolderW(&info);
        let result = if pidl.is_null() {
            Ok(None)
        } else {
            let ok = SHGetPathFromIDListW(pidl, path.as_mut_ptr());
            CoTaskMemFree(pidl.cast());
            if ok != 0 {
                let len = path.iter().position(|&c| c == 0).unwrap_or(0);
                String::from_utf16(&path[..len])
                    .map(Some)
                    .map_err(|_| INVALID)
            } else {
                Err(INVALID)
            }
        };
        CoUninitialize();
        result
    }
}
#[cfg(not(windows))]
pub fn select(title: &'static str) -> Result<Option<String>, &'static str> {
    use std::process::Command;
    let label = tr(title);
    #[cfg(target_os = "macos")]
    let result = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            &format!(r#"POSIX path of (choose folder with prompt "{label}")"#),
        ])
        .output();
    #[cfg(not(target_os = "macos"))]
    let result = Command::new("/usr/bin/zenity")
        .args(["--file-selection", "--directory", "--title", label])
        .output()
        .or_else(|_| {
            Command::new("/usr/bin/kdialog")
                .args(["--getexistingdirectory", "."])
                .output()
        });
    match result {
        Ok(out) if out.status.success() => String::from_utf8(out.stdout)
            .map(|s| Some(s.trim_end_matches(['\r', '\n']).to_string()))
            .map_err(|_| INVALID),
        Ok(out) if out.status.code() == Some(1) => Ok(None),
        _ => Err(INVALID),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Preferences, Profile, templates};
    #[test]
    fn validate_and_cancel_local_grants_on_account_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut share = Sharing {
            drive: Some(dir.path().to_string_lossy().into()),
            printers: true,
        };
        assert!(share.validate(Engine::FreeRDP).is_ok());
        assert!(share.validate(Engine::IronRDP).is_err());
        for s in ["", "*", "%", "subdir"] {
            share.drive = Some(s.into());
            assert!(share.validate(Engine::FreeRDP).is_err())
        }
        let mut app = App::empty(Preferences::default());
        let p = Profile {
            server: "local.invalid".into(),
            sharing: share.clone(),
            ..Default::default()
        };
        let _ = app.open_form(p, None);
        let _ = app.update(Message::Host("second.invalid".into()));
        assert!(app.form.sharing.empty());
        app.form.sharing = share.clone();
        let _ = app.update(Message::User("other".into()));
        assert!(app.form.sharing.empty());
        app.form.sharing = share.clone();
        let _ = app.update(Message::SetNla(true));
        assert!(app.form.sharing.empty());
        app.form.sharing = share;
        let _ = app.update(Message::Choose(Engine::IronRDP));
        assert!(app.form.sharing.empty());
        let _ = app.update(Message::Template(templates::Action::Select(
            templates::Choice::Custom,
        )));
        assert!(app.form.sharing.empty());
    }
}
