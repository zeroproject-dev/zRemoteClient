//! Closed, one-session test link. Inject timing below TLS without parsing,
//! logging, dropping or editing the authenticated RDP stream.
use anyhow::Result;
use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
struct Conditions {
    name: &'static str,
    mbps: u32,
    delay_ms: u64,
    stall_ms: u64,
}
const FAST: Conditions = Conditions {
    name: "fast",
    mbps: 100,
    delay_ms: 0,
    stall_ms: 0,
};
const STAGES: [Conditions; 4] = [
    FAST,
    Conditions {
        name: "constrained",
        mbps: 12,
        delay_ms: 35,
        stall_ms: 0,
    },
    Conditions {
        name: "jitter",
        mbps: 4,
        delay_ms: 110,
        stall_ms: 180,
    },
    Conditions {
        name: "recovery",
        ..FAST
    },
];

struct Clock {
    due: Instant,
    stall: Instant,
    stage: usize,
}
impl Clock {
    fn new(now: Instant) -> Self {
        Self {
            due: now,
            stall: now,
            stage: 0,
        }
    }
    fn schedule(
        &mut self,
        now: Instant,
        stage: usize,
        bytes: usize,
        download: bool,
    ) -> (Instant, bool) {
        let timing = STAGES[stage];
        if self.stage != stage {
            self.stage = stage;
            self.stall = now + Duration::from_secs(3);
        }
        // Propagation is pipelined. Only serialization time is additive.
        // A stalled TCP stream eventually delivers all bytes in order.
        self.due = self.due.max(now + Duration::from_millis(timing.delay_ms));
        let stalled = download && timing.stall_ms != 0 && now >= self.stall;
        if stalled {
            self.due += Duration::from_millis(timing.stall_ms);
            self.stall = now + Duration::from_secs(3);
        }
        self.due += Duration::from_secs_f64(bytes as f64 * 8.0 / 1e6 / f64::from(timing.mbps));
        (self.due, stalled)
    }
}

#[derive(Default)]
struct State {
    stage: AtomicUsize,
    stopping: AtomicBool,
    stalls: AtomicUsize,
}
pub(super) struct Path {
    client: TcpStream,
    server: TcpStream,
    workers: Vec<JoinHandle<()>>,
    state: Arc<State>,
}
impl Drop for Path {
    fn drop(&mut self) {
        self.state.stopping.store(true, Relaxed);
        let _ = self.client.shutdown(Shutdown::Both);
        let _ = self.server.shutdown(Shutdown::Both);
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
impl Path {
    pub fn connect(endpoint: SocketAddr) -> Result<(Self, TcpStream)> {
        let (socket, client) = crate::access::pair()?;
        let server = TcpStream::connect_timeout(&endpoint, Duration::from_secs(8))?;
        for s in [&client, &server, &socket] {
            s.set_nodelay(true)?;
        }
        let mut link = Self {
            client,
            server,
            workers: vec![],
            state: Default::default(),
        };
        link.pump(link.server.try_clone()?, link.client.try_clone()?, true)?;
        link.pump(link.client.try_clone()?, link.server.try_clone()?, false)?;
        Ok((link, socket))
    }

    fn pump(
        &mut self,
        mut read: TcpStream,
        mut write: TcpStream,
        download: bool,
    ) -> io::Result<()> {
        // No listener remains open. Bound memory regardless of downstream speed.
        let (tx, rx) = mpsc::sync_channel::<(Instant, Vec<u8>)>(12);
        let state = self.state.clone();
        self.workers.push(thread::Builder::new().spawn(move || {
            for (due, buf) in rx {
                while !state.stopping.load(Relaxed) {
                    let pause = due.saturating_duration_since(Instant::now());
                    if pause.is_zero() {
                        break;
                    }
                    thread::sleep(pause.min(Duration::from_millis(15)));
                }
                if state.stopping.load(Relaxed) || write.write_all(&buf).is_err() {
                    break;
                }
            }
            let _ = write.shutdown(Shutdown::Write);
        })?);
        let state = self.state.clone();
        self.workers.push(thread::Builder::new().spawn(move || {
            let mut clock = Clock::new(Instant::now());
            let mut block = [0u8; 32768];
            while let Ok(n) = read.read(&mut block) {
                if n == 0 || state.stopping.load(Relaxed) {
                    break;
                }
                let (due, stall) =
                    clock.schedule(Instant::now(), state.stage.load(Relaxed), n, download);
                if stall {
                    state.stalls.fetch_add(1, Relaxed);
                }
                if tx.send((due, block[..n].to_vec())).is_err() {
                    break;
                }
            }
        })?);
        Ok(())
    }
}

pub(super) struct Trace {
    path: Path,
    since: Instant,
    rx: u64,
    changes: usize,
    probes: usize,
    missed: usize,
    stage: usize,
}
impl Trace {
    pub fn new(path: Path, now: Instant, rx: u64) -> Self {
        Self {
            path,
            since: now,
            rx,
            changes: 0,
            probes: 0,
            missed: 0,
            stage: 0,
        }
    }
    pub fn sample(
        &mut self,
        now: Instant,
        elapsed: Duration,
        duration: Duration,
        link: &crate::session::Link,
        results: (usize, &[f64], usize),
    ) {
        if self.stage >= STAGES.len() || elapsed < duration * (self.stage + 1) as u32 / 4 {
            return;
        }
        let (changes, probes, missed) = results;
        let mut values = probes[self.probes..].to_vec();
        let rx = link.traffic.totals().0;
        let frame = link.frame.lock().unwrap();
        let seconds = (now - self.since).as_secs_f64();
        let timing = STAGES[self.stage];
        let percentile = |v: &mut [f64], percent| {
            if v.is_empty() {
                "n/a".to_string()
            } else {
                format!("{:.1}", super::motion::percentile(v, percent))
            }
        };
        println!(
            "path={} link_mbps={} added_rtt_ms={} stalls={} seconds={seconds:.2} rx_mbps={:.2} marker_hz={:.2} fps_target={} rdp_rtt={} replies={} missed={} p50_ms={} p95_ms={}",
            timing.name,
            timing.mbps,
            timing.delay_ms * 2,
            self.path.state.stalls.swap(0, Relaxed),
            rx.saturating_sub(self.rx) as f64 * 8.0 / 1e6 / seconds,
            changes.saturating_sub(self.changes) as f64 / seconds,
            frame.target_fps(),
            frame.rtt,
            values.len(),
            missed - self.missed,
            percentile(&mut values, 50),
            percentile(&mut values, 95)
        );
        self.rx = rx;
        self.since = now;
        self.changes = changes;
        self.probes = probes.len();
        self.missed = missed;
        self.stage += 1;
        if self.stage < STAGES.len() {
            self.path.state.stage.store(self.stage, Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn link_pipelines_delay_keeps_order_and_recovers() {
        let now = Instant::now();
        let mut c = Clock::new(now);
        let (first, _) = c.schedule(now, 1, 1500, true);
        let (second, _) = c.schedule(now, 1, 1500, true);
        assert_eq!(first - now, Duration::from_millis(36));
        assert_eq!(second - first, Duration::from_millis(1));
        c.schedule(now, 2, 1000, true);
        let (stalled, once) = c.schedule(now + Duration::from_secs(3), 2, 1000, true);
        assert!(once);
        assert_eq!(stalled - now, Duration::from_millis(3292));
        let (last, again) = c.schedule(now + Duration::from_secs(3), 3, 1000, true);
        assert!(last > stalled && !again);
        let (recovered, _) = c.schedule(now + Duration::from_secs(4), 3, 1000, true);
        assert_eq!(recovered - now, Duration::from_micros(4000080));
    }
}
