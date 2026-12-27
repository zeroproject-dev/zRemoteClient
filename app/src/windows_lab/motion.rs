//! Real RDP, synthetic full-screen motion and pointer-to-decoder timing.
//! Never read host input or the OS clipboard. Only move inside the marker fixture.
use super::*;
use crate::video::Totals;

#[cfg(windows)]
fn usage() -> Result<(u64, u64)> {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
            Threading::{GetCurrentProcess, GetProcessTimes},
        },
    };
    let mut info = PROCESS_MEMORY_COUNTERS_EX2::default();
    let len = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    info.cb = len;
    let mut create = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: current process pseudo-handle, all outputs live for this call.
    unsafe {
        let me = GetCurrentProcess();
        ensure!(
            K32GetProcessMemoryInfo(me, std::ptr::from_mut(&mut info).cast(), len) != 0,
            "memory counters unavailable"
        );
        ensure!(
            GetProcessTimes(me, &mut create, &mut exit, &mut kernel, &mut user) != 0,
            "CPU counters unavailable"
        );
    }
    let ticks = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    Ok((ticks(kernel) + ticks(user), info.WorkingSetSize as u64))
}
#[cfg(target_os = "linux")]
fn usage() -> Result<(u64, u64)> {
    // procfs fields 14 and 15 count process CPU ticks. Convert to the same
    // 100 ns units as GetProcessTimes and return resident bytes, not pages.
    static HZ: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    if HZ.get().is_none() {
        let result = std::process::Command::new("/usr/bin/getconf")
            .arg("CLK_TCK")
            .output()?;
        let value = std::str::from_utf8(&result.stdout)?.trim().parse::<u64>()?;
        ensure!(
            result.status.success() && value > 0,
            "Invalid clock frequency"
        );
        let _ = HZ.set(value);
    }
    let stat = std::fs::read_to_string("/proc/self/stat")?;
    let (_, fields) = stat
        .rsplit_once(") ")
        .ok_or_else(|| anyhow::anyhow!("Missing process counters"))?;
    let mut ticks = fields.split_ascii_whitespace().skip(11);
    let user = ticks.next().unwrap_or_default().parse::<u64>()?;
    let system = ticks.next().unwrap_or_default().parse::<u64>()?;
    let status = std::fs::read_to_string("/proc/self/status")?;
    let kb = status
        .lines()
        .find_map(|s| s.strip_prefix("VmRSS:"))
        .and_then(|s| s.split_ascii_whitespace().next())
        .unwrap_or_default()
        .parse::<u64>()?;
    Ok(((user + system) * 10_000_000 / HZ.get().unwrap(), kb * 1024))
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn linux_resource_units() {
    let (cpu, resident) = usage().unwrap();
    assert!(resident >= 1024 * 1024);
    assert!(usage().unwrap().0 >= cpu);
}

#[cfg(not(any(windows, target_os = "linux")))]
fn usage() -> Result<(u64, u64)> {
    bail!("Resource counters require Windows or Linux")
}

fn marker(frame: &crate::screen::Frame) -> Option<(bool, i16)> {
    let [w, h] = frame.size;
    if w < 176 || h < 48 {
        return None;
    }
    let pixels = frame.pixels();
    let pixel = |x: usize| -> Option<[u8; 3]> {
        let i = 4 * (24 * w as usize + x);
        let [b, g, r] = pixels.get(i..i + 3)?.try_into().ok()?;
        Some([r, g, b])
    };
    if !matches!(pixel(22)?, [170..=255, 0..=90, 0..=90])
        || !matches!(pixel(66)?, [0..=90, 170..=255, 0..=90])
    {
        return None;
    }
    let right = match pixel(110)?[1] {
        0..=55 => false,
        195.. => true,
        _ => return None,
    };
    Some((right, i16::from(pixel(154)?[1])))
}
pub(super) fn percentile(values: &mut [f64], percent: usize) -> f64 {
    values.sort_by(f64::total_cmp);
    values
        .get((values.len() * percent).div_ceil(100).saturating_sub(1))
        .copied()
        .unwrap_or_default()
}
fn describe(early: Totals, late: Totals) {
    println!(
        "gfx_frames={} pending={} avc_commands={} avc_bytes={} avc420={} avc444={} errors={} buffered={} mean_decode_ms={:?} planar_bytes={} progressive_bytes={}",
        late.frames.saturating_sub(early.frames),
        late.pending,
        late.avc_commands.saturating_sub(early.avc_commands),
        late.avc_bytes.saturating_sub(early.avc_bytes),
        late.avc420.saturating_sub(early.avc420),
        late.avc444.saturating_sub(early.avc444),
        late.errors.saturating_sub(early.errors),
        late.buffered.saturating_sub(early.buffered),
        late.decode_ms(early),
        late.planar_bytes.saturating_sub(early.planar_bytes),
        late.progressive_bytes
            .saturating_sub(early.progressive_bytes)
    );
}

pub(super) fn run(
    link: session::Link,
    duration: Duration,
    limits: crate::limits::Limits,
    mut path: Option<super::network::Path>,
) -> Result<()> {
    let mut trace = None;
    let opened = Instant::now();
    let mut last = 0;
    let mut first = None;
    let mut pending = None::<(bool, Instant)>;
    let mut gaps = vec![];
    let mut probes = vec![];
    let mut missed = 0;
    let mut next = Instant::now();
    let mut stamp = None::<(i16, Instant)>;
    let mut peak = 0;
    let mut sample_at = opened;
    let mut status = Duration::from_secs(10);
    loop {
        sleep(Duration::from_millis(3));
        if let Ok(event) = link.notices.try_recv() {
            match event {
                Notice::End(err) => bail!("{err}"),
                Notice::Certificate(..) => bail!("unexpected certificate"),
                Notice::Fallback => bail!("unexpected display fallback"),
            }
        }
        let now = Instant::now();
        let (signal, totals, rtt) = {
            let mut frame = link.frame.lock().unwrap();
            frame.sample(now, link.traffic.totals());
            frame.update_pacing(limits, &link.traffic, true, now);
            if first.is_none() {
                ensure!(
                    opened.elapsed() < Duration::from_secs(50),
                    "No motion marker"
                );
            }
            let signal = if frame.serial != last {
                last = frame.serial;
                marker(&frame)
            } else {
                None
            };
            (signal, frame.video.totals, frame.rtt)
        };
        if let Some((right, level)) = signal {
            if first.is_none() {
                let (cpu, rss) = usage()?;
                println!(
                    "Motion fixture ready after {} ms",
                    opened.elapsed().as_millis()
                );
                let rx = link.traffic.totals().0;
                first = Some((now, totals, rx, cpu, rss));
                trace = path.take().map(|p| super::network::Trace::new(p, now, rx));
                next = now + Duration::from_millis(500);
            }
            if stamp.is_none_or(|(old, _)| (level - old).abs() > 15) {
                if let Some((_, at)) = stamp {
                    gaps.push((now - at).as_secs_f64() * 1000.)
                }
                stamp = Some((level, now));
            }
            if let Some((wanted, at)) = pending {
                if wanted == right {
                    probes.push(now.duration_since(at).as_secs_f64() * 1000.);
                    pending = None;
                } else if now.duration_since(at) > Duration::from_secs(3) {
                    missed += 1;
                    pending = None;
                }
            }
            if pending.is_none() && now >= next {
                pending = Some((!right, now));
                next = now + Duration::from_millis(810);
                link.send(Input::Mouse(0x0800, if right { 255 } else { 1015 }, 360));
            }
        }
        let Some((start, early, bytes, cpu, rss)) = first else {
            continue;
        };
        let elapsed = now - start;
        ensure!(
            stamp.is_some_and(|(_, at)| now.duration_since(at) < Duration::from_secs(5)),
            "Motion stalled for five seconds"
        );
        if now >= sample_at {
            peak = peak.max(usage()?.1);
            sample_at = now + Duration::from_secs(1);
        }
        if let Some(t) = trace.as_mut() {
            t.sample(now, elapsed, duration, &link, (gaps.len(), &probes, missed));
        }
        if elapsed >= status || elapsed >= duration {
            let (end, mem) = usage()?;
            peak = peak.max(mem).max(rss);
            let seconds = elapsed.as_secs_f64();
            let rx = link.traffic.totals().0.saturating_sub(bytes);
            let mut ordered = probes.clone();
            println!(
                "measured_s={seconds:.2} marker_hz={:.2} gap_p95_ms={:.2} samples={} missed={missed} input_p50_ms={:.2} input_p95_ms={:.2} rtt_ms={rtt} rx_mbps={:.3} cpu_one_core_pct={:.2} rss_mib={:.2} sampled_peak_mib={:.2}",
                gaps.len() as f64 / seconds,
                percentile(&mut gaps, 95),
                probes.len(),
                percentile(&mut ordered, 50),
                percentile(&mut ordered, 95),
                rx as f64 * 8. / 1e6 / seconds,
                end.saturating_sub(cpu) as f64 / 1e5 / seconds,
                mem as f64 / 1048576.,
                peak as f64 / 1048576.
            );
            describe(early, totals);
            status += Duration::from_secs(10);
            if elapsed >= duration {
                ensure!(
                    probes.len() >= 3 && gaps.len() >= 15,
                    "Insufficient response samples"
                );
                ensure!(
                    trace.is_some()
                        || (totals.pictures() > early.pictures()
                            && totals.avc_bytes > early.avc_bytes),
                    "The server did not send decodable H.264 in this interval"
                );
                ensure!(totals.errors == early.errors, "H.264 decoder error");
                return Ok(());
            }
        }
    }
}
