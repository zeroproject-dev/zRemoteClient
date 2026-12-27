//! Session playback follows input focus independently of keyboard capture.
use crate::{App, Tab, tr};
use ironrdp_rdpsnd::{
    client::RdpsndClientHandler,
    pdu::{AudioFormat, VolumePdu, WaveFormat},
};
use ironrdp_rdpsnd_native::cpal::{PlaybackConfig, RdpsndBackend};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, time::Duration};

pub use ironrdp_rdpsnd_native::route::Route;
pub const LATENCY: Duration = Duration::from_millis(70);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Playback {
    #[default]
    Focused,
    Always,
    Muted,
}
impl std::fmt::Display for Playback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(tr(match self {
            Self::Focused => "Con foco",
            Self::Always => "Siempre",
            Self::Muted => "Silencio",
        }))
    }
}
impl App {
    pub fn sync_audio(&self) {
        let mut windows = std::iter::once(self)
            .chain(self.windows.values())
            .filter(|w| w.focused && !w.minimized);
        let selected = windows
            .next()
            .filter(|_| windows.next().is_none())
            .and_then(App::active)
            .map(|t| t.id);
        let audible = |t: &Tab| {
            t.live()
                && match t.profile.audio {
                    Playback::Focused => Some(t.id) == selected,
                    Playback::Always => true,
                    Playback::Muted => false,
                }
        };
        // Revoke the old owner before enabling another, even across detached windows.
        for t in self.all_tabs().filter(|t| !audible(t)) {
            t.link.audio.set(false)
        }
        for t in self.all_tabs().filter(|t| audible(t)) {
            t.link.audio.set(true)
        }
    }
}

// FreeRDP supplies PCM or an encoded block accepted by the IronRDP
// decoder. Both use the same playout buffer, recovery and stream volume.
pub struct Native(RdpsndBackend);
impl Default for Native {
    fn default() -> Self {
        let config = PlaybackConfig {
            latency: LATENCY,
            ..Default::default()
        };
        Self(RdpsndBackend::with_config(config))
    }
}
impl Native {
    pub fn control(&mut self, event: u32, value: u32) {
        match event {
            0 => self.0.set_volume(VolumePdu {
                volume_left: value as u16,
                volume_right: (value >> 16) as u16,
            }),
            1 => self.0.close(),
            _ => {}
        }
    }
    pub fn pcm(&mut self, rate: u32, channels: u32, bytes: &[u8]) -> u32 {
        if !(4000..=192000).contains(&rate)
            || !(1..=8).contains(&channels)
            || bytes.is_empty()
            || !bytes.len().is_multiple_of(2 * channels as usize)
        {
            return 0;
        }
        let format = AudioFormat {
            format: WaveFormat::PCM,
            n_channels: channels as u16,
            n_samples_per_sec: rate,
            n_avg_bytes_per_sec: rate * channels * 2,
            n_block_align: channels as u16 * 2,
            bits_per_sample: 16,
            data: None,
        };
        self.wave(&format, bytes)
    }
    pub fn wave(&mut self, format: &AudioFormat, bytes: &[u8]) -> u32 {
        self.0.wave(format, 0, Cow::Borrowed(bytes));
        self.0.playback_latency().as_millis().min(2000) as u32
    }
}
