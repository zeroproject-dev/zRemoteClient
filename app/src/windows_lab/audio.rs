//! Trigger a short tone in the disposable RDP session. The client clipboard is
//! in memory. Only the guest task can report detection of the synthetic input.
use super::{Duration, Engine, Input, Instant, Notice, Result, bail, ensure, session, sleep};
use ironrdp_rdpsnd_native::cpal::diagnostic::counts;

#[cfg(all(target_os = "linux", not(test)))]
pub(super) fn isolated_devices() -> bool {
    use std::{env, os::unix::fs::FileTypeExt, path::Path};
    crate::paste::native_lab::private_linux()
        && Path::new("/dev/snd")
            .try_exists()
            .is_ok_and(|exists| !exists)
        && Path::new("/dev/dsp")
            .try_exists()
            .is_ok_and(|exists| !exists)
        && env::var("ALSA_CONFIG_PATH").as_deref() == Ok("/tmp/zrc-pulse/asound.conf")
        && env::var("PULSE_SERVER").as_deref() == Ok("unix:/tmp/zrc-pulse/native")
        && env::var("PULSE_SOURCE").as_deref() == Ok("synthetic.monitor")
        && env::var("PULSE_SINK").as_deref() == Ok("render")
        && std::fs::symlink_metadata("/tmp/zrc-pulse/native")
            .is_ok_and(|s| s.file_type().is_socket())
        && device_counts().is_ok()
}

// The isolated monitor publishes only aggregate observations of the output
// signal. No audio from the guest is saved to disk.
fn device_counts() -> Result<(u64, u64)> {
    let text = std::fs::read_to_string("/tmp/zrc-pulse/counts")?;
    let (windows, hits) = text
        .split_once(' ')
        .ok_or_else(|| anyhow::anyhow!("Missing device counters"))?;
    Ok((windows.parse()?, hits.parse()?))
}

pub(super) fn run(
    link: session::Link,
    duration: Duration,
    engine: Engine,
    virtual_devices: bool,
) -> Result<()> {
    let start = Instant::now();
    let mut ready = None;
    let mut code = -1;
    let mut next = start;
    let mut pending: Option<(Instant, u64)> = None;
    let mut sent = 0;
    let mut baseline = (0, 0);
    let metrics = || {
        (
            link.audio.signal().map_or(0, |s| s.bytes),
            link.audio.rendered(),
        )
    };
    let mut long_start = None;
    let mut long_bytes = 0;
    let mut replies = Vec::new();
    let mut connected = false;
    loop {
        sleep(Duration::from_millis(5));
        if let Ok(event) = link.notices.try_recv() {
            match event {
                Notice::Certificate(..) => bail!("Unverified certificate"),
                Notice::End(reason) => bail!("{engine}: {reason}"),
                Notice::Fallback => bail!("Unexpected engine fallback"),
            }
        }
        if !connected && link.frame.lock().unwrap().serial > 0 {
            println!("{engine} audio desktop ready");
            connected = true;
        }
        if let Some(reply) = link.clip.take_incoming()
            && let Some(value) = reply.strip_prefix("zrc-audio-ready-")
            && let Ok(value) = value.parse::<i32>()
        {
            code = value;
            if ready.is_none() {
                ready = Some(Instant::now());
                println!("{engine} guest input result={code}");
            }
        }
        let Some(begin) = ready else {
            ensure!(
                start.elapsed() < Duration::from_secs(55),
                "Guest audio setup timed out"
            );
            continue;
        };
        let (windows, hits) = if virtual_devices {
            device_counts()?
        } else {
            counts()
        };
        if let Some((at, previous)) = pending
            && hits > previous
        {
            replies.push(at.elapsed().as_millis());
            pending = None;
        }
        if Instant::now() >= next && sent < 9 {
            let signal = format!("zrc-test-tone-{sent}");
            if link.clip.lab_offer(&signal, 0, std::path::Path::new("")) {
                let now = metrics();
                if sent > 0 && virtual_devices {
                    println!(
                        "{engine} pulse={sent} detected={} bytes={} rendered_frames={}",
                        pending.is_none(),
                        now.0.saturating_sub(baseline.0),
                        now.1.saturating_sub(baseline.1)
                    );
                }
                baseline = now;
                link.send(Input::OfferClipboard);
                sent += 1;
                if sent == 9 {
                    // The first block of the long tone must never count as
                    // a response to a missing eighth pulse.
                    pending = None;
                    long_start = Some(hits);
                    long_bytes = link.audio.signal().map_or(0, |s| s.bytes);
                    next = Instant::now() + Duration::from_secs(6);
                } else {
                    pending = Some((Instant::now(), hits));
                    next = Instant::now() + Duration::from_millis(1600);
                }
            }
        }
        if begin.elapsed() >= duration || (sent == 9 && Instant::now() >= next) {
            replies.sort_unstable();
            if let Some(s) = link.audio.signal() {
                println!(
                    "Audio format={} rate={} channels={}",
                    s.codec, s.rate, s.channels
                );
            }
            let long_bytes = link
                .audio
                .signal()
                .map_or(0, |s| s.bytes)
                .saturating_sub(long_bytes);
            let long_hits = hits.saturating_sub(long_start.unwrap_or(hits));
            println!(
                "{engine} virtual_devices={virtual_devices} observed_blocks={windows} signal_blocks={hits} capture_code={code} short_responses={} sustained_blocks={long_hits} sustained_bytes={long_bytes} trigger_p50_ms={:?}",
                replies.len(),
                replies.get(replies.len().saturating_sub(1) / 2)
            );
            let failed = link.frame.lock().unwrap().microphone_failed;
            if virtual_devices && std::env::var("ZRC_TEST_MISSING_MIC").as_deref() == Ok("1") {
                ensure!(
                    failed && matches!(code, 15 | 16),
                    "Missing input not reported ({code})"
                );
                println!("{engine} local microphone failure reported without disconnect");
            } else {
                ensure!(!failed && code == 0, "{engine} input test failed ({code})");
            }
            ensure!(
                sent == 9 && replies.len() == 8 && hits - long_hits >= 24 && long_hits >= 85,
                "{engine} output test failed"
            );
            return link.finish_lab();
        }
    }
}
