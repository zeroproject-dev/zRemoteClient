//! Real X11 <-> GTK round trip through a disposable xrdp server.
use crate::{
    Preferences,
    paste::{Direction, native_lab::Desktop},
    session::{self, Engine, Input, Notice, Profile},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::Read,
    path::Path,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

fn credentials() -> Result<([u8; 32], Zeroizing<String>)> {
    let mut input = Zeroizing::new(String::new());
    std::io::stdin().take(200).read_to_string(&mut input)?;
    let mut lines = input.lines();
    let pin = lines.next().context("Missing fingerprint")?;
    let password = lines.next().context("Missing ephemeral key")?;
    ensure!(
        pin.len() == 64
            && password.len() == 48
            && pin
                .bytes()
                .chain(password.bytes())
                .all(|c| c.is_ascii_hexdigit()),
        "Invalid laboratory input"
    );
    let hash = std::array::from_fn(|i| u8::from_str_radix(&pin[2 * i..2 * i + 2], 16).unwrap());
    Ok((hash, Zeroizing::new(password.to_string())))
}

// Exercise the real Iced window, keyboard shortcut and monitor watcher.
// This entry point only exists in opt-in test builds in the dummy desktop.
pub fn screens(app: &mut crate::App) -> Result<()> {
    let xorg = std::env::var("XAUTHORITY").as_deref() == Ok("/tmp/zrc-xorg/authority")
        && std::env::var("DISPLAY").as_deref() == Ok(":71")
        && std::env::var_os("WAYLAND_DISPLAY").is_none();
    let sway = crate::paste::native_lab::private_sway();
    ensure!(
        crate::paste::native_lab::private_linux() && (xorg || sway),
        "Expected a dedicated Linux laboratory"
    );
    if sway {
        wayland_selection()?;
    }
    let layout = crate::monitors::Layout::local().map_err(anyhow::Error::msg)?;
    ensure!(
        layout.size() == (2048, 768)
            && layout.screens.len() == 2
            && layout.screens[1].x == if sway { 1024 } else { -1024 },
        "Invalid initial monitor placement"
    );
    let (hash, secret) = credentials()?;
    app.prefs.disable_reconnect = true;
    app.spawn(
        Profile {
            name: if sway { "Wayland" } else { "X11" }.into(),
            server: "127.0.0.1:3389".into(),
            username: "qa".into(),
            engine: Engine::FreeRDP,
            nla: false,
            all_screens: true,
            clipboard: Direction::Off,
            audio: crate::audio::Playback::Muted,
            ..Default::default()
        },
        secret,
        Some(hash),
    );
    Ok(())
}

// Read both targets from a second process, including percent-encoded paths.
// Called only after verifying the private Sway container above.
fn wayland_selection() -> Result<()> {
    let root = tempfile::tempdir()?;
    let paths = [
        root.path().join("prueba 1.txt"),
        root.path().join("año #2.txt"),
    ];
    for path in &paths {
        std::fs::write(path, b"fixture")?;
    }
    let mut clip = arboard::Clipboard::new()?;
    clip.set().file_list(&paths)?;
    let prefix = format!("file://{}", root.path().display());
    let expected = [
        format!("{prefix}/prueba%201.txt"),
        format!("{prefix}/a%C3%B1o%20%232.txt"),
    ];
    for (mime, content) in [
        ("text/uri-list", expected.join("\r\n")),
        (
            "x-special/gnome-copied-files",
            format!("copy\n{}", expected.join("\n")),
        ),
    ] {
        let data = std::process::Command::new("/usr/bin/timeout")
            .args(["5", "wl-paste", "--no-newline", "--type", mime])
            .output()?;
        ensure!(
            data.status.success() && data.stdout == content.as_bytes(),
            "Wayland file format failed for {mime}"
        );
    }
    ensure!(
        clip.get().file_list()? == paths,
        "Wayland selection read failed"
    );
    Ok(())
}

pub fn run() -> Result<()> {
    let mut clipboard = Desktop::xvfb()?;
    let engine = match std::env::args().nth(2).as_deref() {
        Some("FreeRDP") => Engine::FreeRDP,
        Some("IronRDP") => Engine::IronRDP,
        _ => bail!("Expected engine name"),
    };
    let (hash, secret) = credentials()?;
    let profile = Profile {
        server: "127.0.0.1:3389".into(),
        username: "qa".into(),
        engine,
        nla: false,
        ..Default::default()
    };
    let link = session::start_configured(
        profile,
        Some(secret),
        (1280, 720),
        Some(hash),
        &Preferences {
            disable_reconnect: true,
            ..Default::default()
        },
    );
    link.audio.use_test_sink();
    link.clip.focus(Some(Direction::Both));
    let start = Instant::now();
    let text = format!("zrc-x11-{engine}-ñ");
    let mut stage = 0;
    let mut offered = false;
    loop {
        std::thread::sleep(Duration::from_millis(20));
        if let Ok(event) = link.notices.try_recv() {
            match event {
                Notice::End(e) => bail!("xrdp session ended: {e}"),
                _ => bail!("Unexpected certificate or fallback"),
            }
        }
        if let Some(reply) = link.clip.take_incoming() {
            if stage == 0 && *reply == "zrc-x11-ready" {
                ensure!(link.frame.lock().unwrap().serial > 0, "No desktop");
                println!("{engine}: GTK desktop ready");
                stage = 1;
            } else if stage == 1 && *reply == format!("ok-{text}") {
                clipboard.verify_text(&reply)?;
                println!("{engine}: Unicode round trip OK");
                stage = 2;
                offered = false;
            }
        }
        if stage > 0 && !offered && clipboard.offer(&link.clip, &text, stage - 1, Path::new(""))? {
            link.send(Input::OfferClipboard);
            offered = true;
        }
        if stage == 2 && clipboard.receive(&link.clip)?.0 {
            println!("{engine}: GTK image round trip OK");
            return Ok(());
        }
        ensure!(
            start.elapsed() < Duration::from_secs(35),
            "xrdp clipboard timeout, stage={stage} offered={offered} ready={} warning={:?}",
            link.clip.ready(),
            link.clip.warning()
        );
    }
}
