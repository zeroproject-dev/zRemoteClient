//! Local extension for independent sessions within a single desktop process.
//! An RDP worker runs its own current-thread executor. Both static and dynamic
//! backends inherit its route at construction. Device callbacks keep an Arc.
use std::cell::RefCell;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

/// Last format delivered to the decoder and cumulative payload bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signal {
    pub codec: &'static str,
    pub rate: u32,
    pub channels: u16,
    pub bytes: u64,
}

#[derive(Debug, Default)]
struct State {
    signal: Mutex<Option<Signal>>,
    // Bit zero authorizes playout. Each focus change invalidates the old buffer.
    epoch: AtomicU64,
    failed: AtomicBool,
    #[cfg(feature = "loopback-test")]
    probe: AtomicBool,
    #[cfg(feature = "loopback-test")]
    received: AtomicU64,
    #[cfg(feature = "loopback-test")]
    audible: AtomicU64,
    #[cfg(feature = "loopback-test")]
    rendered: AtomicU64,
}

#[derive(Debug, Default, Clone)]
pub struct Route(Arc<State>);

thread_local! {
    static WORKER: RefCell<Option<Route>> = const { RefCell::new(None) };
}

impl Route {
    pub fn bind(&self) {
        WORKER.with(|slot| slot.replace(Some(self.clone())));
    }

    pub(crate) fn current() -> Self {
        WORKER.with(|slot| slot.borrow().clone().unwrap_or_default())
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.0.epoch.load(Ordering::Acquire)
    }

    pub fn enabled(&self) -> bool {
        self.epoch() & 1 != 0
    }

    pub fn set(&self, play: bool) {
        if self.enabled() != play {
            let _ = self.0.epoch.try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                ((n & 1 != 0) != play).then_some(n.wrapping_add(1))
            });
        }
    }

    pub fn signal(&self) -> Option<Signal> {
        *self.0.signal.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn reset_signal(&self) {
        *self.0.signal.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.failure(false);
    }

    pub(crate) fn received(&self, format: &ironrdp_rdpsnd::pdu::AudioFormat, n: usize) {
        use ironrdp_rdpsnd::pdu::WaveFormat;
        if n == 0 {
            return;
        }
        let codec = match format.format {
            WaveFormat::PCM => "PCM",
            WaveFormat::AAC_MS => "AAC",
            WaveFormat::DVI_ADPCM => "IMA ADPCM",
            WaveFormat::ADPCM => "MS ADPCM",
            WaveFormat::OPUS => "Opus",
            WaveFormat::ALAW | WaveFormat::MULAW => "G.711",
            WaveFormat::GSM610 => "GSM",
            _ => "RDPSND",
        };
        let mut last = self.0.signal.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = last.map_or(0, |s| s.bytes).saturating_add(n as u64);
        *last = Some(Signal {
            codec, rate: format.n_samples_per_sec, channels: format.n_channels, bytes,
        });
    }

    pub fn failed(&self) -> bool {
        self.0.failed.load(Ordering::Relaxed)
    }

    pub(crate) fn failure(&self, value: bool) {
        self.0.failed.store(value, Ordering::Relaxed);
    }

    #[cfg(feature = "loopback-test")]
    pub fn use_test_sink(&self) {
        self.0.probe.store(true, Ordering::Release);
    }

    #[cfg(feature = "loopback-test")]
    pub fn counters(&self) -> (u64, u64) {
        (self.0.received.load(Ordering::Acquire), self.0.audible.load(Ordering::Acquire))
    }

    #[cfg(feature = "loopback-test")]
    pub fn rendered(&self) -> u64 {
        self.0.rendered.load(Ordering::Acquire)
    }

    #[cfg(feature = "loopback-test")]
    pub(crate) fn rendered_frames(&self, n: usize) {
        self.0.rendered.fetch_add(n as u64, Ordering::Release);
    }

    pub(crate) fn accept(&self) -> bool {
        #[cfg(feature = "loopback-test")]
        if self.0.probe.load(Ordering::Acquire) {
            if self.enabled() {
                self.0.audible.fetch_add(1, Ordering::Release);
            }
            self.0.received.fetch_add(1, Ordering::Release);
            return false;
        }
        self.enabled()
    }
}
