//! Native file selection stays off the Iced event thread. The selected file
//! is only a path. The workspace reviews imports and confirms exports separately.
use crate::{Job, Message, profiles::Format, workspace::Action};
use iced::{Task, window};
pub type Selection = Result<Option<String>, &'static str>;
const FAILED: &str = "No se pudo abrir el selector. Puedes pegar la ruta completa.";

pub fn open(id: window::Id, generation: u64, save: Option<Format>) -> Job {
    #[cfg(windows)]
    let parent = window::run(id, |w| {
        use window::raw_window_handle::RawWindowHandle;
        match w.window_handle().ok().map(|h| h.as_raw()) {
            Some(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => 0,
        }
    });
    #[cfg(not(windows))]
    let parent = {
        let _ = id;
        Task::done(0isize)
    };
    parent.then(move |owner| {
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || choose(owner, save))
                    .await
                    .unwrap_or(Err(FAILED))
            },
            move |selection| Message::Work(Action::Picked(generation, selection)),
        )
    })
}

#[cfg(windows)]
fn choose(owner: isize, save: Option<Format>) -> Selection {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let filter: Vec<_> = match save {
        Some(Format::Json) => crate::tr("Catálogo de perfiles (*.json)\0*.json\0\0"),
        Some(Format::Rdp) => crate::tr("Escritorio remoto (*.rdp)\0*.rdp\0\0"),
        None => crate::tr("Conexiones (*.rdp, *.json)\0*.rdp;*.json\0Escritorio remoto (*.rdp)\0*.rdp\0Perfiles (*.json)\0*.json\0\0"),
    }.encode_utf16().collect();
    let title: Vec<_> = if save.is_some() {
        crate::tr("Exportar conexiones\0")
    } else {
        crate::tr("Importar conexiones\0")
    }
    .encode_utf16()
    .collect();
    let mut buf = vec![0u16; 32768];
    let mut extension = Vec::new();
    if let Some(format) = save {
        for (unit, c) in buf.iter_mut().zip(format.filename().encode_utf16()) {
            *unit = c;
        }
        extension.extend(format.extension().encode_utf16().chain([0]));
    }
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner as _,
        lpstrTitle: title.as_ptr(),
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        lpstrFile: buf.as_mut_ptr(),
        nMaxFile: buf.len() as u32,
        lpstrDefExt: if save.is_some() {
            extension.as_ptr()
        } else {
            std::ptr::null()
        },
        Flags: OFN_EXPLORER
            | if save.is_some() {
                OFN_NOREADONLYRETURN
            } else {
                OFN_FILEMUSTEXIST
            }
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    // SAFETY: all backing buffers remain alive until the native dialog returns.
    let accepted = unsafe {
        if save.is_some() {
            GetSaveFileNameW(&mut dialog)
        } else {
            GetOpenFileNameW(&mut dialog)
        }
    };
    if accepted == 0 {
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(None)
        } else {
            Err(FAILED)
        };
    }
    let end = buf.iter().position(|c| *c == 0).ok_or(FAILED)?;
    String::from_utf16(&buf[..end])
        .map(Some)
        .map_err(|_| FAILED)
}

#[cfg(not(windows))]
fn choose(_: isize, save: Option<Format>) -> Selection {
    use std::process::Command;
    #[cfg(target_os = "macos")]
    let output = {
        let script = match save {
            Some(format) => format!(
                r#"POSIX path of (choose file name with prompt "{}" default name "{}")"#,
                crate::tr("Exportar conexiones"),
                format.filename()
            ),
            None => format!(
                r#"POSIX path of (choose file with prompt "{}" of type {{"rdp", "json"}})"#,
                crate::tr("Importar conexiones")
            ),
        };
        Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .output()
    };
    #[cfg(not(target_os = "macos"))]
    let output = {
        let mut zenity = Command::new("/usr/bin/zenity");
        let mut kdialog = Command::new("/usr/bin/kdialog");
        zenity.arg("--file-selection");
        if let Some(format) = save {
            zenity
                .args(["--save", crate::tr("--title=Exportar conexiones")])
                .arg(format!("--filename={}", format.filename()))
                .arg(localized_format!(
                    "--file-filter=Conexiones | *.{}",
                    "--file-filter=Connections | *.{}",
                    format.extension()
                ));
            kdialog
                .args(["--getsavefilename", format.filename()])
                .arg(localized_format!(
                    "*.{}|Conexiones",
                    "*.{}|Connections",
                    format.extension()
                ));
        } else {
            zenity.args([
                crate::tr("--title=Importar conexiones"),
                crate::tr("--file-filter=Conexiones | *.rdp *.RDP *.json *.JSON"),
            ]);
            kdialog.args([
                "--getopenfilename",
                ".",
                crate::tr("*.rdp *.RDP *.json *.JSON|Conexiones"),
            ]);
        }
        zenity.output().or_else(|_| kdialog.output())
    };
    match output {
        Ok(out) if out.status.success() => String::from_utf8(out.stdout)
            .map(|s| Some(s.trim_end_matches('\n').to_owned()))
            .map_err(|_| FAILED),
        Ok(out) if out.status.code() == Some(1) => Ok(None),
        _ => Err(FAILED),
    }
}
