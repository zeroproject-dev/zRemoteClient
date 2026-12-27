//! Per-connection presentation and inbound transport limits.
use ironrdp_tls::flow::Observer;
use serde::{Deserialize, Serialize};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicU8, AtomicU16, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use ironrdp_pdu::gcc::ConnectionType;
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    #[default]
    Manual,
    Adaptive,
    Lan,
    Wifi,
    Slow,
}
impl std::fmt::Display for Preset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(crate::tr(match self {
            Self::Manual => "Personalizado",
            Self::Adaptive => "Automático",
            Self::Lan => "LAN",
            Self::Wifi => "Wi-Fi",
            Self::Slow => "Enlace lento",
        }))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    pub preset: Preset,
    pub fps: u16,
    pub background: u16,
    /// Decimal megabits per second. Zero disables receive pacing.
    pub mbps: u16,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            preset: Preset::Manual,
            fps: 60,
            background: 10,
            mbps: 20,
        }
    }
}
impl Limits {
    pub fn apply(self, preset: Preset) -> Self {
        let (fps, background, mbps) = match preset {
            Preset::Manual => return Self { preset, ..self },
            Preset::Adaptive => (60, 10, 20),
            Preset::Lan => (60, 15, 0),
            Preset::Wifi => (45, 10, 15),
            Preset::Slow => (24, 5, 5),
        };
        Self {
            preset,
            fps,
            background,
            mbps,
        }
    }
    pub fn validate(self) -> Result<Self, &'static str> {
        if (1..=120).contains(&self.fps)
            && (1..=self.fps).contains(&self.background)
            && self.mbps <= 1000
        {
            Ok(self)
        } else {
            Err("Límites de conexión no válidos.")
        }
    }
    pub fn display_fps(self, focused: bool) -> u16 {
        if focused { self.fps } else { self.background }
    }
}

pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Limits, D::Error> {
    Limits::deserialize(d)?
        .validate()
        .map_err(serde::de::Error::custom)
}

// A read can complete an entire RDP PDU or TLS record. Charge it once and
// carry any debt into subsequent reads. Idle time buys at most 25 ms of burst.
#[derive(Default)]
struct Budget {
    rate: u16,
    at: Option<Instant>,
    credit: f64,
}
impl Budget {
    fn tick(&mut self, now: Instant, rate: u16, bytes: u64) -> Duration {
        if rate == 0 {
            *self = Self::default();
            return Duration::ZERO;
        }
        let per_second = f64::from(rate) * 125_000.0;
        let burst = per_second * 0.025;
        let previous = self.at.replace(now);
        self.credit = match previous {
            Some(at) if self.rate == rate => (self.credit
                + now.saturating_duration_since(at).as_secs_f64() * per_second)
                .min(burst),
            _ => burst,
        } - bytes as f64;
        self.rate = rate;
        // Recheck settings and service cancellation frequently, even at 1 Mbps.
        Duration::from_secs_f64((-self.credit / per_second).clamp(0., 0.008))
    }
}

/// Only sustained pressure changes the rate. A quiet desktop is not a slow network.
#[derive(Default)]
pub struct Tuner {
    previous: Option<Limits>,
    last: Option<Instant>,
    level: u8,
    worse: u8,
    better: u8,
    latency: std::collections::VecDeque<(Instant, u64)>,
    reason: Option<&'static str>,
}
impl Tuner {
    pub fn update(&mut self, limits: Limits, now: Instant, rtt: u64, rx: Option<f64>) {
        if self.previous != Some(limits) {
            *self = Self {
                previous: Some(limits),
                ..Self::default()
            };
        }
        if limits.preset != Preset::Adaptive
            || self
                .last
                .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(950))
        {
            return;
        }
        self.last = Some(now);
        let load = rx.unwrap_or_default() / f64::from(limits.mbps.max(1));
        // A constrained path can lose capacity while the download is still
        // below the configured cap. Compare with this connection's recent
        // RTT floor, ignoring absent RTT samples and quiet desktops.
        while self
            .latency
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) >= Duration::from_secs(30))
        {
            self.latency.pop_front();
        }
        if rtt > 0 {
            self.latency.push_back((now, rtt));
        }
        let rising = rx.is_some_and(|rate| rate >= 1.)
            && self
                .latency
                .iter()
                .filter(|(_, v)| rtt.saturating_sub(*v) >= 50)
                .take(2)
                .count()
                == 2;
        let (requested, cause) = if rtt >= 200 {
            (2, "Latencia alta")
        } else if limits.mbps > 0 && load >= 0.96 {
            (2, "Tope de descarga")
        } else if rtt >= 90 || rising {
            (
                1,
                if rising {
                    "Aumento de latencia"
                } else {
                    "Latencia alta"
                },
            )
        } else if limits.mbps > 0 && load >= 0.8 {
            (1, "Carga de red")
        } else {
            (0, "Recuperación gradual")
        };
        if requested > self.level {
            self.better = 0;
            self.worse += 1;
            if self.worse >= 2 {
                self.level = requested;
                self.worse = 0;
            }
        } else {
            self.worse = 0;
            if requested < self.level && (rtt > 0 || rx.is_some_and(|r| r > 0.1)) {
                self.better += 1;
                if self.better >= 5 {
                    self.level -= 1;
                    self.better = 0;
                }
            } else {
                self.better = 0
            }
        }
        self.reason = if self.level == 0 {
            None
        } else if requested >= self.level {
            Some(cause)
        } else if self.better > 0 {
            Some("Recuperación gradual")
        } else {
            Some("Esperando actividad")
        };
    }
    pub fn reason(&self) -> Option<&'static str> {
        self.reason
    }
    pub fn fps(&self, limits: Limits, focused: bool) -> u16 {
        let cap = match self.level {
            2 => 20,
            1 => 35,
            _ => 120,
        };
        let requested = limits.display_fps(focused);
        if limits.preset == Preset::Adaptive {
            requested.min(cap)
        } else {
            requested
        }
    }
    pub fn network(&self, preset: Preset) -> ConnectionType {
        match preset {
            Preset::Manual => ConnectionType::NotUsed,
            Preset::Lan => ConnectionType::Lan,
            Preset::Wifi => ConnectionType::BroadbandHigh,
            Preset::Slow => ConnectionType::BroadbandLow,
            Preset::Adaptive => match self.level {
                2 => ConnectionType::BroadbandLow,
                1 => ConnectionType::BroadbandHigh,
                _ => ConnectionType::Autodetect,
            },
        }
    }
}

#[derive(Default)]
pub struct Traffic {
    network: AtomicU8,
    rx: AtomicU64,
    tx: AtomicU64,
    mbps: AtomicU16,
    // None until connection setup completes. No throttling of authentication.
    budget: Mutex<Option<Budget>>,
}
impl Traffic {
    pub fn set_network(&self, network: ConnectionType) {
        self.network.store(network as u8, Relaxed);
    }
    pub fn network(&self) -> ConnectionType {
        match self.network.load(Relaxed) {
            2 => ConnectionType::BroadbandLow,
            4 => ConnectionType::BroadbandHigh,
            6 => ConnectionType::Lan,
            7 => ConnectionType::Autodetect,
            _ => ConnectionType::NotUsed,
        }
    }
    pub fn configure(&self, mbps: u16) {
        self.mbps.store(mbps, Relaxed);
    }
    pub fn reset(&self) {
        *self.budget.lock().unwrap() = None;
        self.rx.store(0, Relaxed);
        self.tx.store(0, Relaxed);
    }
    pub fn connected(&self) {
        *self.budget.lock().unwrap() = Some(Budget::default());
    }
    pub fn totals(&self) -> (u64, u64) {
        (self.rx.load(Relaxed), self.tx.load(Relaxed))
    }
    pub fn native(&self, rx: u64, tx: u64) -> u32 {
        let delta = rx.saturating_sub(self.rx.swap(rx, Relaxed));
        self.tx.store(tx, Relaxed);
        let mut budget = self.budget.lock().unwrap();
        // The first FreeRDP callback contains negotiation and login bytes.
        let bytes = if budget.is_some() { delta } else { 0 };
        let delay = budget.get_or_insert_with(Budget::default).tick(
            Instant::now(),
            self.mbps.load(Relaxed),
            bytes,
        );
        delay.as_micros().div_ceil(1000) as u32
    }
    fn tick(&self, bytes: u64) -> Duration {
        self.budget
            .lock()
            .unwrap()
            .as_mut()
            .map_or(Duration::ZERO, |b| {
                b.tick(Instant::now(), self.mbps.load(Relaxed), bytes)
            })
    }
}
impl Observer for Traffic {
    fn delay(&self) -> Duration {
        self.tick(0)
    }
    fn received(&self, bytes: usize) {
        self.rx.fetch_add(bytes as u64, Relaxed);
        self.tick(bytes as u64);
    }
    fn sent(&self, bytes: usize) {
        self.tx.fetch_add(bytes as u64, Relaxed);
    }
}

impl crate::screen::Frame {
    pub(crate) fn update_pacing(
        &mut self,
        limits: Limits,
        traffic: &Traffic,
        focused: bool,
        now: Instant,
    ) -> Option<Instant> {
        self.tuner
            .update(limits, now, self.rtt, self.mbps.map(|v| v.0));
        traffic.set_network(self.tuner.network(limits.preset));
        self.pace(self.tuner.fps(limits, focused), now)
    }
}

impl crate::App {
    pub fn sync_limits(&mut self) {
        let now = Instant::now();
        self.paint_at = std::iter::once(&*self)
            .chain(self.windows.values())
            .flat_map(|w| {
                w.tabs.iter().filter_map(move |t| {
                    let limits = t.profile.limits;
                    t.link.traffic.configure(limits.mbps);
                    let focused = w.focused && !w.minimized && w.active == t.id;
                    match t.link.frame.try_lock() {
                        Ok(mut frame) => frame.update_pacing(limits, &t.link.traffic, focused, now),
                        // Do not block input behind another desktop's pixel copy.
                        Err(std::sync::TryLockError::WouldBlock) => {
                            Some(now + Duration::from_millis(8))
                        }
                        Err(std::sync::TryLockError::Poisoned(_)) => None,
                    }
                })
            })
            .min();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_waits_for_pressure_recovers_and_respects_manual_caps() {
        let mut tuner = Tuner::default();
        let limits = Limits::default().apply(Preset::Adaptive);
        let start = Instant::now();
        let tick = |t: &mut Tuner, n, rtt, rx| {
            t.update(limits, start + Duration::from_secs(n), rtt, Some(rx))
        };
        for _ in 0..500 {
            tick(&mut tuner, 0, 280, 1.0)
        }
        assert_eq!(tuner.fps(limits, true), 60);
        tick(&mut tuner, 1, 230, 1.);
        assert_eq!(tuner.fps(limits, true), 20);
        assert_eq!(tuner.fps(limits, false), 10);
        assert_eq!(tuner.network(limits.preset), ConnectionType::BroadbandLow);
        for i in 2..12 {
            tick(&mut tuner, i, 0, 0.)
        }
        assert_eq!(tuner.fps(limits, true), 20);
        for i in 12..17 {
            tick(&mut tuner, i, 40, 2.)
        }
        assert_eq!(tuner.fps(limits, true), 35);
        for i in 17..22 {
            tick(&mut tuner, i, 40, 2.)
        }
        assert_eq!(tuner.fps(limits, true), 60);
        for i in 22..24 {
            tick(&mut tuner, i, 0, 19.9)
        }
        assert_eq!(tuner.fps(limits, true), 20);
        let slow = limits.apply(Preset::Slow);
        tuner.update(slow, start + Duration::from_secs(24), 280, Some(5.));
        assert_eq!(tuner.fps(slow, true), 24);
        for preset in [
            Preset::Manual,
            Preset::Adaptive,
            Preset::Wifi,
            Preset::Slow,
            Preset::Lan,
        ] {
            let v = limits.apply(preset);
            assert_eq!(v.validate().unwrap(), v);
            let json = serde_json::to_string(&v).unwrap();
            assert_eq!(serde_json::from_str::<Limits>(&json).unwrap(), v);
        }
    }
    #[test]
    fn adaptive_detects_delayed_active_paths_below_the_bandwidth_cap() {
        let limits = Limits::default().apply(Preset::Adaptive);
        let mut t = Tuner::default();
        let start = Instant::now();
        let sample = |t: &mut Tuner, n: u64, delay, load| {
            t.update(limits, start + Duration::from_secs(n), delay, Some(load))
        };
        for n in 0..4 {
            sample(&mut t, n, 5, 19.9);
        }
        assert_eq!(t.reason(), Some("Tope de descarga"));
        for n in 4..17 {
            sample(&mut t, n, 73, 8.3);
        }
        assert_eq!(t.fps(limits, true), 35);
        assert_eq!(t.reason(), Some("Aumento de latencia"));
        for n in 17..21 {
            sample(&mut t, n, 221, 3.1);
        }
        assert_eq!(t.fps(limits, true), 20);
        assert_eq!(t.reason(), Some("Latencia alta"));
        for n in 21..31 {
            sample(&mut t, n, 6, 7.5);
        }
        assert_eq!(t.fps(limits, true), 60);
        assert_eq!(t.reason(), None);
        for n in 31..35 {
            sample(&mut t, n, 72, 0.01);
        }
        assert_eq!(t.fps(limits, true), 60);
        for n in 66..71 {
            sample(&mut t, n, 73, 8.3);
        }
        assert_eq!(t.fps(limits, true), 60);
        assert!(t.latency.len() <= 32);
    }

    #[test]
    fn budget_caps_long_term_rate_and_bounds_idle_credit() {
        let start = Instant::now();
        for rate in [1, 2, 20, 100, 1000] {
            let mut b = Budget::default();
            let packet = 16384;
            let mut total = 0;
            for ms in 0..10_000 {
                let now = start + Duration::from_millis(ms);
                while b.tick(now, rate, 0).is_zero() {
                    b.tick(now, rate, packet);
                    total += packet;
                }
            }
            let expected = u64::from(rate) * 125_000 * 10;
            assert!((expected..=expected + expected / 400 + packet).contains(&total));
            assert!(
                !b.tick(start + Duration::from_secs(60), rate, expected / 100)
                    .is_zero()
            );
        }
    }

    #[test]
    fn traffic_is_independent_changes_live_and_resets_on_reconnect() {
        let t = Traffic::default();
        t.configure(1);
        t.received(2_000_000);
        assert!(t.delay().is_zero());
        t.connected();
        t.received(1_000_000);
        t.sent(5_000);
        assert!(!t.delay().is_zero());
        let second = Traffic::default();
        assert_eq!(second.native(10, 20), 0);
        assert_eq!(t.totals(), (3_000_000, 5000));
        t.configure(0);
        assert!(t.delay().is_zero());
        t.reset();
        assert_eq!(t.totals(), (0, 0));
        t.configure(20);
        assert_eq!(t.native(2_000_000, 10), 0);
        assert!(t.native(4_000_000, 20) > 0);
        t.configure(0);
        assert_eq!(t.native(4_000_000, 20), 0);
    }
}
