//! Noninteractive smoke test for an isolated, NLA-required Windows guest.
//! Never reads the user's catalog, clipboard, microphone or saved credentials.
mod audio;
pub(super) static PCM_ONLY: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
mod motion;
mod network;
mod recovery;
use crate::{
    Preferences,
    paste::Direction,
    session::{self, Engine, Input, Notice, Profile},
};
use anyhow::{Result, bail, ensure};
use serde::Deserialize;
use std::{
    thread::sleep,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

#[derive(Deserialize)]
struct Lab<'a> {
    address: &'a str,
    account: String,
    password: &'a str,
    pin: [u8; 32],
    engine: Engine,
    seconds: u64,
    #[serde(default)]
    drive: bool,
    #[serde(default)]
    printer: bool,
    #[serde(default)]
    cups: bool,
    #[serde(default)]
    video: bool,
    #[serde(default)]
    audio: bool,
    #[serde(default)]
    pcm_only: bool,
    #[serde(default)]
    network_profile: Option<crate::limits::Preset>,
    #[serde(default)]
    native_clipboard: bool,
    #[serde(default)]
    monitors: bool,
    #[serde(default)]
    hotplug: bool,
    #[serde(default)]
    reconnect: bool,
    #[serde(default)]
    ssh: Option<String>,
}

pub fn run() -> Result<()> {
    let mut line = Zeroizing::new(String::new());
    std::io::stdin().read_line(&mut line)?;
    let lab: Lab<'_> =
        serde_json::from_str(&line).map_err(|_| anyhow::anyhow!("Invalid lab input"))?;
    let engine = lab.engine;
    ensure!(
        lab.account
            .split_once('\\')
            .is_some_and(|(_, name)| name.starts_with("zrclab"))
            && !lab.password.is_empty(),
        "Expected a temporary lab account"
    );
    let mut native = lab
        .native_clipboard
        .then(crate::paste::native_lab::Desktop::create)
        .transpose()?;
    let check_drive = lab.drive && engine == Engine::FreeRDP;
    let cups = lab.cups;
    let printer = (lab.printer || cups) && check_drive;
    let volume = tempfile::tempdir()?;
    let drive = if check_drive {
        std::fs::write(volume.path().join("probe.txt"), b"drive-test-only")?;
        Some(volume.path().to_string_lossy().into_owned())
    } else {
        None
    };
    let layout = lab
        .monitors
        .then(crate::monitors::Layout::local)
        .transpose()
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut profile = Profile {
        all_screens: lab.monitors,
        sharing: crate::sharing::Sharing {
            drive,
            printers: printer,
        },
        server: lab.address.to_owned(),
        route: lab
            .ssh
            .map(|via| crate::access::Route {
                method: crate::access::Method::Ssh,
                via,
                review: false,
            })
            .unwrap_or_default(),
        username: lab.account,
        engine,
        nla: true,
        ..Default::default()
    };
    #[cfg(all(target_os = "linux", not(test)))]
    let virtual_devices = lab.audio && audio::isolated_devices();
    #[cfg(not(all(target_os = "linux", not(test))))]
    let virtual_devices = false;
    if lab.audio {
        ensure!(
            (cfg!(windows) || virtual_devices)
                && !lab.native_clipboard
                && !lab.drive
                && !lab.monitors
                && !lab.printer
                && !lab.video
                && profile.route.method == crate::access::Method::Direct,
            "Audio requires a private Windows or virtual Linux client"
        );
        PCM_ONLY.store(lab.pcm_only, std::sync::atomic::Ordering::Release);
        if !virtual_devices {
            ironrdp_rdpsnd_native::cpal::diagnostic::enable();
        }
        // FreeRDP on Windows uses a separate DLL with synthetic capture.
        // In Linux both engines must go through the two virtual devices.
        profile.microphone = virtual_devices || engine == Engine::IronRDP;
    }
    let hotplug = lab.hotplug;
    let video = lab.video;
    if video {
        ensure!(
            engine == Engine::FreeRDP && !lab.drive && !lab.monitors && !lab.printer,
            "Unexpected video test settings"
        );
        profile.limits = profile
            .limits
            .apply(lab.network_profile.unwrap_or(crate::limits::Preset::Lan));
        profile.clipboard = Direction::Off;
    }
    let duration = Duration::from_secs(lab.seconds.clamp(10, 1800));
    let start = Instant::now();
    let limits = profile.limits;
    let mut disconnect = None;
    let (network, socket) = if lab.reconnect {
        ensure!(
            !video
                && !lab.audio
                && !lab.native_clipboard
                && !lab.drive
                && !lab.monitors
                && !lab.printer
                && lab.network_profile.is_none()
                && lab.seconds >= 40
                && profile.route.method == crate::access::Method::Direct,
            "Reconnect requires a dedicated direct VM test"
        );
        let socket =
            std::net::TcpStream::connect_timeout(&lab.address.parse()?, Duration::from_secs(12))?;
        disconnect = Some(socket.try_clone()?);
        (None, Some(socket))
    } else if lab.network_profile.is_some() {
        ensure!(
            video && profile.route.method == crate::access::Method::Direct && lab.seconds >= 48,
            "Network test requires a direct video session for at least 48 s"
        );
        let (network, socket) = network::Path::connect(lab.address.parse()?)?;
        (Some(network), Some(socket))
    } else {
        (None, None)
    };
    let link = session::start_inner(
        profile,
        Some(Zeroizing::new(lab.password.to_owned())),
        (1280, 720),
        Some(lab.pin),
        &Preferences {
            disable_reconnect: !lab.reconnect,
            ..Default::default()
        },
        socket,
    );
    let check_audio = lab.audio;
    drop(line);
    if !virtual_devices {
        link.audio.use_test_sink();
    }
    if video {
        return motion::run(link, duration, limits, network);
    }
    link.audio.set(true);
    link.clip.focus(Some(Direction::Both));
    if let Some(socket) = disconnect {
        return recovery::run(link, duration, engine, socket);
    }
    if check_audio {
        return audio::run(link, duration, engine, virtual_devices);
    }
    let mut topology = 0;
    let mut requested_at = Duration::ZERO;
    let mut first = None;
    let mut resize = None;
    let mut resized = None;
    let mut offered = false;
    let mut echoed = false;
    let mut image = false;
    let mut files = false;
    let mut stage = 0;
    let fixture = tempfile::tempdir()?;
    let path = fixture.path().join("zrc-request.txt");
    std::fs::write(&path, b"zrc-request-2026")?;
    let mut since = Duration::ZERO;
    let mut rejected = false;
    let test_data = format!("zrc-{engine}-clipboard-ñ");
    let expected = format!("ok-{test_data}");
    let mut next = Duration::from_secs(10);
    loop {
        sleep(Duration::from_millis(20));
        while let Ok(event) = link.notices.try_recv() {
            match event {
                Notice::Certificate(..) => bail!("Unverified certificate"),
                Notice::Fallback => rejected = true,
                Notice::End(reason) => bail!("{engine}: {reason}"),
            }
        }
        let elapsed = start.elapsed();
        let (size, serial, gfx, rtt) = {
            let frame = link.frame.lock().unwrap();
            (frame.size, frame.serial, frame.gfx, frame.rtt)
        };
        if serial == 0 {
            ensure!(
                elapsed < Duration::from_secs(55),
                "{engine}: no desktop after 55 seconds"
            );
            continue;
        }
        if first.is_none() {
            println!(
                "{engine} first_frame_ms={} size={}x{}",
                elapsed.as_millis(),
                size[0],
                size[1]
            );
        }
        let live = elapsed - *first.get_or_insert(elapsed);
        if hotplug
            && let Some(initial) = &layout
            && topology < 3
            && live >= Duration::from_secs(7)
            && live.saturating_sub(requested_at) >= Duration::from_secs(2)
        {
            let one = crate::monitors::Layout::checked(vec![initial.screens[0]])
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            let wanted = if topology == 1 { &one } else { initial };
            let count = std::fs::read_to_string(volume.path().join("screens.txt"))
                .ok()
                .and_then(|s| s.trim().parse::<usize>().ok());
            let (w, h) = wanted.size();
            if count == Some(wanted.screens.len()) && size == [u32::from(w), u32::from(h)] {
                println!(
                    "Display step={} screens={} size={}x{} at_ms={}",
                    topology,
                    wanted.screens.len(),
                    w,
                    h,
                    live.as_millis()
                );
                topology += 1;
                requested_at = live;
                link.frame.lock().unwrap().lab_layout =
                    if topology == 1 { Some(one) } else { None };
            }
        }
        if layout.is_none() && live >= Duration::from_secs(3) && resize.is_none() {
            link.send(Input::Resize(1440, 900));
            resize = Some(live);
        }
        if let Some(t) = resize
            && size == [1440, 900]
            && resized.is_none()
        {
            resized = Some((live - t).as_millis());
        }
        if !offered
            && live >= Duration::from_secs(2)
            && match &mut native {
                Some(desktop) => desktop.offer(&link.clip, &test_data, stage, &path)?,
                None => link.clip.lab_offer(&test_data, stage, &path),
            }
        {
            since = live;
            link.send(Input::OfferClipboard);
            offered = true;
        }
        if let Some(reply) = link.clip.take_incoming()
            && *reply == expected
        {
            if let Some(desktop) = &mut native {
                desktop.verify_text(&reply)?;
            }
            echoed = true;
        }
        let result = match &mut native {
            Some(desktop) => desktop.receive(&link.clip)?,
            None => link.clip.lab_media(),
        };
        image |= result.0;
        files |= result.1;
        if offered
            && stage < 2
            && ((stage == 0 && echoed)
                || (stage == 1 && image)
                || live.saturating_sub(since) >= Duration::from_secs(12))
        {
            stage += 1;
            offered = false;
        }
        if live >= next || live >= duration {
            let (rx, tx) = link.traffic.totals();
            let audio = link.audio.counters().0;
            let returned =
                std::fs::read(volume.path().join("reply.txt")).is_ok_and(|v| v == b"drive-reply");
            let printed = std::fs::read(volume.path().join("printer.txt")).is_ok_and(|v| {
                if cups {
                    v == b"virtual-cups-sent"
                } else {
                    v == b"virtual-pdf-found"
                }
            });
            if check_drive {
                println!("drive_roundtrip={returned}");
            }
            if printer {
                println!("virtual_printer={printed}");
            }
            if !files {
                println!(
                    "clip stream={} progress={:?} warning={:?}",
                    link.clip.files_enabled(),
                    link.clip.progress(),
                    link.clip.warning()
                );
            }
            println!(
                "{engine} live_s={} updates={serial} rx={rx} tx={tx} rtt_ms={rtt} gfx={gfx} resize_ms={resized:?} rejected={rejected} clip_offered={offered} echo={echoed} image={image} files={files} audio_packets={audio}",
                live.as_secs()
            );
            next += Duration::from_secs(10);
            if live >= duration {
                link.finish_lab()?;
                ensure!(
                    !check_drive || returned,
                    "{engine}: redirected test folder not confirmed"
                );
                ensure!(
                    !printer || printed,
                    "{engine}: redirected virtual printer not detected"
                );
                ensure!(
                    !hotplug || topology == 3,
                    "Guest did not confirm all three display layouts (stage {topology})"
                );
                if let Some(layout) = &layout {
                    let dimensions = layout.size();
                    let guest = std::fs::read_to_string(volume.path().join("screens.txt"))?;
                    let count = guest.trim().parse::<usize>()?;
                    println!(
                        "monitors={} guest={count} size={size:?}",
                        layout.screens.len()
                    );
                    ensure!(
                        count == layout.screens.len()
                            && size == [u32::from(dimensions.0), u32::from(dimensions.1)],
                        "Wrong monitor layout"
                    );
                } else {
                    ensure!(resized.is_some(), "{engine}: display control unconfirmed");
                }
                ensure!(
                    echoed && image && files && audio > 0,
                    "{engine}: check clipboard or audio"
                );
                if native.is_some() {
                    #[cfg(windows)]
                    println!("{engine} private Windows clipboard round trip OK");
                    #[cfg(target_os = "linux")]
                    println!("{engine} private Thunar clipboard round trip OK");
                }
                return Ok(());
            }
        }
    }
}
