//! Opt-in digital audio probe for one isolated test session per process.
//! Only aggregate counts are exported. No playback or recording devices.
use super::{AudioFormat, Decoder};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(false);
static WINDOWS: AtomicU64 = AtomicU64::new(0);
static HITS: AtomicU64 = AtomicU64::new(0);

pub fn enable() {
    ENABLED.store(true, Ordering::Release);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

/// Count decoded 40 ms windows and windows dominated by the guest's 1531 Hz signal.
pub fn counts() -> (u64, u64) {
    (
        WINDOWS.load(Ordering::Relaxed),
        HITS.load(Ordering::Relaxed),
    )
}

#[derive(Default)]
pub(super) struct Probe {
    state: Option<(AudioFormat, Decoder)>,
    decoded: Vec<i16>,
    block: Vec<i16>,
}

impl core::fmt::Debug for Probe {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Digital audio probe")
    }
}

impl Probe {
    pub(super) fn observe(&mut self, format: &AudioFormat, data: &[u8]) {
        if self
            .state
            .as_ref()
            .is_none_or(|(last, _)| !last.matches_for_negotiation(format))
        {
            self.state = Decoder::new(format)
                .ok()
                .map(|decoder| (format.clone(), decoder));
            self.block.clear();
        }
        let Some((_, decoder)) = &mut self.state else {
            return;
        };
        self.decoded.clear();
        decoder.decode(data, &mut self.decoded);
        let rate = format.n_samples_per_sec;
        for frame in self.decoded.chunks_exact(usize::from(format.n_channels)) {
            self.block.push(frame[0]);
            if self.block.len() == (rate / 25) as usize {
                WINDOWS.fetch_add(1, Ordering::Relaxed);
                if has_tone(&self.block, rate) {
                    HITS.fetch_add(1, Ordering::Relaxed);
                }
                self.block.clear();
            }
        }
    }
}

fn has_tone(block: &[i16], rate: u32) -> bool {
    let mut energy = 0.0;
    let (mut i, mut q) = (0.0, 0.0);
    let step = std::f64::consts::TAU * 1531.0 / f64::from(rate);
    for (k, &x) in block.iter().enumerate() {
        let (sin, cos) = (step * k as f64).sin_cos();
        let x = f64::from(x);
        i += x * cos;
        q += x * sin;
        energy += x * x;
    }
    let n = block.len() as f64;
    energy > n * 100.0 && 2.0 * (i * i + q * q) > 0.4 * n * energy
}
