//! Drop only the first, authenticated lab transport. Verify that the normal
//! reconnect path resumes the same guest process and accepts new input.
use super::{Duration, Engine, Input, Instant, Notice, Result, bail, ensure, session, sleep};
use std::net::{Shutdown, TcpStream};

pub(super) fn run(
    link: session::Link,
    duration: Duration,
    engine: Engine,
    socket: TcpStream,
) -> Result<()> {
    let start = Instant::now();
    let mut cut = Some(socket);
    let mut instance = String::new();
    let mut down = Duration::ZERO;
    let mut audio = 0;
    for pass in 0..=1 {
        let mut desktop = None;
        let mut resized = false;
        let mut offered = false;
        let mut confirmed = false;
        let mut retry = false;
        let text = format!("zrc-reconnect-{pass}");
        let prefix = format!("ok-{text}-");
        let initial = if pass == 0 { [1280, 720] } else { [1440, 900] };
        let target = if pass == 0 { [1440, 900] } else { [1280, 800] };
        loop {
            sleep(Duration::from_millis(20));
            if let Ok(event) = link.notices.try_recv() {
                match event {
                    Notice::Certificate(..) => bail!("Unverified certificate"),
                    Notice::End(reason) => bail!("{engine}: {reason}"),
                    Notice::Fallback => bail!("Unexpected resize rejection"),
                }
            }
            let (size, serial, attempt) = {
                let frame = link.frame.lock().unwrap();
                (frame.size, frame.serial, frame.retry)
            };
            ensure!(
                start.elapsed() < duration,
                "{engine} timeout pass={pass} retry={retry} size={size:?} offered={offered} echo={confirmed} audio={}",
                link.audio.counters().0 > audio
            );
            if attempt != 0 {
                ensure!(
                    pass == 1 && desktop.is_none(),
                    "Unexpected additional disconnect"
                );
                retry = true;
            }
            if serial == 0 || (pass == 1 && !retry) {
                continue;
            }
            if desktop.is_none() {
                let now = start.elapsed();
                ensure!(size == initial, "Unexpected initial display size {size:?}");
                println!(
                    "{engine} pass={pass} first_frame_ms={} size={size:?}",
                    (now - down).as_millis()
                );
                desktop = Some(now);
                audio = link.audio.counters().0;
            }
            let live = start.elapsed() - desktop.unwrap_or_default();
            if !resized && live >= Duration::from_secs(2) {
                link.send(Input::Resize(target[0] as u16, target[1] as u16));
                resized = true;
            }
            if !offered
                && live >= Duration::from_secs(3)
                && link.clip.lab_offer(&text, 0, std::path::Path::new(""))
            {
                offered = true;
                link.send(Input::OfferClipboard);
            }
            if offered
                && let Some(reply) = link.clip.take_incoming()
                && let Some(id) = reply.strip_prefix(&prefix)
            {
                ensure!(
                    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
                    "Invalid guest marker"
                );
                if pass == 0 {
                    instance = id.to_owned();
                } else {
                    ensure!(id == instance, "The guest app was restarted");
                }
                confirmed = true;
            }
            if confirmed && resized && size == target && link.audio.counters().0 > audio {
                println!("{engine} pass={pass} resized={size:?} audio=ok clipboard=ok");
                break;
            }
        }
        if let Some(socket) = cut.take() {
            down = start.elapsed();
            socket.shutdown(Shutdown::Both)?;
        }
    }
    println!("{engine} resumed original guest process");
    link.finish_lab()
}
