//! Loopback RDPSND server. A memory sink replaces the speakers for this test.
use super::{Duration, Engine, Notice, Profile, Zeroizing, fixture, native, session};
use ironrdp_rdpsnd::{
    pdu::{AudioFormat, WaveFormat},
    server::{NegotiatedFormat, RdpsndError},
};
use ironrdp_server::{
    RdpServer, RdpsndServerHandler, RdpsndServerMessage, RdpsndTransport, ServerEvent,
    ServerEventSender, SoundServerFactory,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Debug, Default)]
struct State {
    compressed: bool,
    ready: AtomicBool,
    confirmations: AtomicUsize,
    sender: Mutex<Option<UnboundedSender<ServerEvent>>>,
}
#[derive(Debug, Clone)]
struct Server(Arc<State>, RdpsndTransport);
impl ServerEventSender for Server {
    fn set_sender(&mut self, sender: UnboundedSender<ServerEvent>) {
        *self.0.sender.lock().unwrap() = Some(sender);
    }
}
impl SoundServerFactory for Server {
    fn build_backend(&self) -> Box<dyn RdpsndServerHandler> {
        Box::new(self.clone())
    }
    fn transport(&self) -> RdpsndTransport {
        self.1
    }
}
impl RdpsndServerHandler for Server {
    fn get_formats(&self) -> &[AudioFormat] {
        static PCM: [AudioFormat; 1] = [AudioFormat {
            format: WaveFormat::PCM,
            n_channels: 2,
            n_samples_per_sec: 48000,
            n_avg_bytes_per_sec: 192000,
            n_block_align: 4,
            bits_per_sample: 16,
            data: None,
        }];
        static IMA: std::sync::OnceLock<[AudioFormat; 1]> = std::sync::OnceLock::new();
        if self.0.compressed {
            IMA.get_or_init(|| [ironrdp_rdpsnd::codec::ima_adpcm_format(1, 22050, 256)])
        } else {
            &PCM
        }
    }
    fn choose_format<'a>(
        &mut self,
        formats: &'a [NegotiatedFormat],
    ) -> Option<&'a NegotiatedFormat> {
        formats.first()
    }
    fn start(&mut self, _: &NegotiatedFormat) -> Result<(), Box<dyn RdpsndError>> {
        self.0.ready.store(true, Ordering::Release);
        Ok(())
    }
    fn stop(&mut self) {
        self.0.ready.store(false, Ordering::Release);
    }
    fn wave_confirm(&mut self, _: u8, _: u16) {
        self.0.confirmations.fetch_add(1, Ordering::Relaxed);
    }
}

async fn probe(engine: Engine, transport: RdpsndTransport) {
    probe_format(engine, transport, false).await;
}
async fn probe_format(engine: Engine, transport: RdpsndTransport, compressed: bool) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tls, pin, _) = fixture::local_tls().unwrap();
    let profile = Profile {
        server: addr.to_string(),
        engine,
        ..Default::default()
    };
    let link = session::start(profile, Zeroizing::default(), (800, 600), Some(pin));
    link.audio.use_test_sink();
    let mut sent = 0;
    let mut audible = 0;
    // Recreate the remote endpoint under the same certificate after a transport loss.
    for round in 0..2 {
        let state = Arc::new(State {
            compressed,
            ..Default::default()
        });
        let mut server = RdpServer::builder()
            .with_addr(addr)
            .with_tls(tls.clone())
            .with_input_handler(fixture::Receiver::default())
            .with_display_handler(fixture::display(&Default::default(), 1, true, false).unwrap())
            .with_sound_factory(Some(Box::new(Server(state.clone(), transport))))
            .build();
        let (socket, _) = tokio::time::timeout(Duration::from_secs(10), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let task = tokio::task::spawn_local(async move {
            server.run_connection(socket).await.unwrap();
        });
        let timeout = tokio::time::timeout(Duration::from_secs(8), async {
            for play in [true, false, true] {
                link.audio.set(play);
                while !state.ready.load(Ordering::Acquire) || link.frame.lock().unwrap().serial == 0
                {
                    if let Ok(Notice::End(e)) = link.notices.try_recv() {
                        panic!("{engine}: {e}")
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                for _ in 0..3 {
                    sent += 1;
                    if play {
                        audible += 1
                    }
                    // One mono IMA ADPCM block or 20 ms of stereo PCM. Memory sink only.
                    state
                        .sender
                        .lock()
                        .unwrap()
                        .as_ref()
                        .unwrap()
                        .send(ServerEvent::Rdpsnd(RdpsndServerMessage::Wave(
                            if compressed {
                                vec![0; 256]
                            } else {
                                vec![1; 3840]
                            },
                            sent as u32 * 20,
                        )))
                        .unwrap();
                    while link.audio.counters().0 < sent {
                        if let Ok(Notice::End(e)) = link.notices.try_recv() {
                            panic!("{engine}: {e}")
                        }
                        tokio::time::sleep(Duration::from_millis(8)).await;
                    }
                    assert_eq!(link.audio.counters(), (sent, audible));
                    let signal = link.audio.signal().expect("observed audio");
                    let (label, rate, bytes) = if compressed {
                        ("IMA ADPCM", 22050, 256)
                    } else {
                        ("PCM", 48000, 3840)
                    };
                    assert_eq!((signal.codec, signal.rate), (label, rate));
                    assert_eq!(signal.bytes, (sent - round * 9) * bytes);
                    tokio::time::sleep(Duration::from_millis(16)).await;
                }
            }
            while state.confirmations.load(Ordering::Relaxed) < 9 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        eprintln!(
            "{engine} {transport:?} round={round} ready={} sent={sent} output={:?} confirms={}",
            state.ready.load(Ordering::Relaxed),
            link.audio.counters(),
            state.confirmations.load(Ordering::Relaxed)
        );
        assert!(timeout.is_ok());
        task.abort();
        let _ = task.await;
    }
    drop(link);
}

#[test]
fn isolated_audio() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(tokio::task::LocalSet::new().run_until(async {
        for engine in [Engine::IronRDP, Engine::FreeRDP] {
            if engine == Engine::FreeRDP && !native::available() {
                continue;
            }
            for transport in [RdpsndTransport::Static, RdpsndTransport::Dynamic] {
                probe(engine, transport).await;
                if engine == Engine::FreeRDP {
                    probe_format(engine, transport, true).await;
                }
            }
        }
    }));
}

/// Explicit local check for real device callbacks, using only zero-valued PCM.
#[test]
#[ignore = "requires a local output device"]
fn silent_output_device() {
    for rate in [48000, 44100] {
        let route = crate::audio::Route::default();
        route.bind();
        route.set(true);
        let mut backend = crate::audio::Native::default();
        let silence = vec![0; rate as usize / 50 * 4];
        for play in [true, false, true] {
            route.set(play);
            std::thread::sleep(Duration::from_millis(80));
            let start = route.rendered();
            for _ in 0..if play { 100 } else { 8 } {
                backend.pcm(rate, 2, &silence);
                std::thread::sleep(Duration::from_millis(20));
                if route.rendered() > start {
                    break;
                }
            }
            let frames = route.rendered() - start;
            eprintln!(
                "PCM {rate} Hz, enabled={play}, rendered={frames}, failed={}",
                route.failed()
            );
            assert_eq!(frames > 0, play);
        }
        backend.control(1, 0);
    }
}

/// Four concurrent moving desktops. No OS clipboard, real targets or speakers.
/// Wait for all the packets in flight before transferring ownership of audio.
#[test]
#[ignore = "extended loopback stability run"]
fn sustained_sessions() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(tokio::task::LocalSet::new().run_until(async {
        let mut peers = Vec::new();
        for engine in [Engine::IronRDP, Engine::FreeRDP] {
            if engine == Engine::FreeRDP {
                assert!(native::available());
            }
            for transport in [RdpsndTransport::Static, RdpsndTransport::Dynamic] {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = listener.local_addr().unwrap();
                let (tls, pin, _) = fixture::local_tls().unwrap();
                let profile = Profile {
                    server: addr.to_string(),
                    engine,
                    ..Default::default()
                };
                let link = session::start(profile, Zeroizing::default(), (800, 600), Some(pin));
                link.audio.use_test_sink();
                peers.push((listener, tls, transport, link));
            }
        }
        let seconds = std::env::var("ZRC_SOAK_SECONDS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(1200)
            .clamp(310, 86400);
        let mut sent = 0u64;
        let mut expected = [0u64; 4];
        let mut swaps = 0usize;
        let start = std::time::Instant::now();
        let rounds = std::env::var("ZRC_SOAK_ROUNDS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(5);
        // A session must stay up for a minute to regain its full retry
        // budget. Cutting faster would test the deliberate three-retry limit.
        assert!((2..=120).contains(&rounds) && seconds / rounds >= 60);
        for round in 0..rounds {
            let interval = seconds / rounds + u64::from(round < seconds % rounds);
            let mut servers = Vec::new();
            for (index, (listener, tls, transport, link)) in peers.iter().enumerate() {
                let state = Arc::new(State::default());
                let mut server = RdpServer::builder()
                    .with_addr(listener.local_addr().unwrap())
                    .with_tls(tls.clone())
                    .with_input_handler(fixture::Receiver::default())
                    .with_display_handler(
                        fixture::display(&Default::default(), index as u8 + 1, true, true).unwrap(),
                    )
                    .with_sound_factory(Some(Box::new(Server(state.clone(), *transport))))
                    .build();
                let (socket, _) = tokio::time::timeout(Duration::from_secs(20), listener.accept())
                    .await
                    .unwrap()
                    .unwrap();
                let task = tokio::task::spawn_local(async move {
                    server.run_connection(socket).await.unwrap()
                });
                servers.push((state, task));
                link.audio.set(false);
            }
            let ready = |frames: &[u64; 4], count| {
                peers.iter().enumerate().all(|(i, (_, _, _, link))| {
                    if let Ok(Notice::End(e)) = link.notices.try_recv() {
                        panic!("session {i}: {e}")
                    }
                    servers[i].0.ready.load(Ordering::Acquire)
                        && link.frame.lock().unwrap().serial > frames[i]
                        && link.audio.counters().0 >= count
                })
            };
            let mut frames = [0; 4];
            let run = tokio::time::timeout(Duration::from_secs(interval + 30), async {
                while !ready(&frames, sent) {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                let connected = std::time::Instant::now();
                while connected.elapsed() < Duration::from_secs(interval) {
                    let focus = swaps % 4;
                    for (_, _, _, link) in &peers {
                        link.audio.set(false);
                    }
                    peers[focus].3.audio.set(true);
                    for (i, (_, _, _, link)) in peers.iter().enumerate() {
                        frames[i] = link.frame.lock().unwrap().serial;
                    }
                    for _ in 0..50 {
                        sent += 1;
                        expected[focus] += 1;
                        for (state, _) in &servers {
                            state
                                .sender
                                .lock()
                                .unwrap()
                                .as_ref()
                                .unwrap()
                                .send(ServerEvent::Rdpsnd(RdpsndServerMessage::Wave(
                                    vec![1; 3840],
                                    sent as u32 * 20,
                                )))
                                .unwrap();
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    while !ready(&frames, sent) {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    for (i, (_, _, _, link)) in peers.iter().enumerate() {
                        assert_eq!(link.audio.counters(), (sent, expected[i]), "session {i}");
                    }
                    swaps += 1;
                    if swaps.is_multiple_of(30) {
                        eprintln!("frames={frames:?} per_session={sent} swaps={swaps}");
                    }
                }
            })
            .await;
            assert!(run.is_ok(), "stalled after {swaps} focus changes");
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            if std::env::var("ZRC_SOAK_TRIM").as_deref() == Ok("1") {
                // Compare *live* desktop memory at the end of every round.
                let before = usage().0;
                // SAFETY: this glibc call only returns unused pages to the OS.
                unsafe {
                    malloc_trim(0);
                }
                let (rss, threads, files) = usage();
                let heap = heap_kib();
                eprintln!(
                    "active round={round} before={before} after={rss} threads={threads} fd={files} heap_kib={heap:?}"
                );
            }
            for (_, task) in servers {
                task.abort();
                let _ = task.await;
            }
            eprintln!(
                "round={round} elapsed={:?} frames={frames:?} packets={sent} changes={swaps}",
                start.elapsed()
            );
        }
    }));
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if std::env::var("ZRC_SOAK_TRIM").as_deref() == Ok("1") {
        drop(rt);
        // Session workers close their channels asynchronously after Link::drop.
        for _ in 0..50 {
            if usage().1 <= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // SAFETY: no data pointers are passed to glibc.
        unsafe {
            malloc_trim(0);
        }
        let (rss, threads, files) = usage();
        eprintln!(
            "closed rss={rss} threads={threads} fd={files} heap_kib={:?}",
            heap_kib()
        );
        assert!(threads <= 4 && files < 16, "session resources still active");
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn heap_kib() -> Option<usize> {
    // This symbol is optional on older glibc systems. The measurement
    // includes both ends of the local RDP sessions.
    let process = libloading::os::unix::Library::this();
    // SAFETY: glibc declares this function with the same no-argument ABI.
    unsafe {
        let info = process
            .get::<unsafe extern "C" fn() -> libc::mallinfo2>(b"mallinfo2\0")
            .ok()?();
        Some((info.uordblks + info.hblkhd) / 1024)
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn usage() -> (u64, usize, usize) {
    let text = std::fs::read_to_string("/proc/self/status").unwrap();
    let kb = text
        .lines()
        .find(|s| s.starts_with("VmRSS:"))
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    (
        kb,
        std::fs::read_dir("/proc/self/task").unwrap().count(),
        std::fs::read_dir("/proc/self/fd").unwrap().count(),
    )
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
unsafe extern "C" {
    fn malloc_trim(pad: usize) -> i32;
}

/// Separate the steady-state session footprint from pages held by the system
/// allocator between successive engines. Run in isolation with --test-threads=1.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
#[ignore = "30 local sessions with transport loss and audio"]
fn repeated_session_memory() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(tokio::task::LocalSet::new().run_until(async {
        for engine in [Engine::FreeRDP, Engine::IronRDP] {
            let mut base = None;
            for index in 0..15 {
                probe(engine, RdpsndTransport::Static).await;
                tokio::time::sleep(Duration::from_millis(500)).await;
                let before = usage();
                // SAFETY: glibc's test-only trim takes no pointers. No RDP
                // data, buffers or thread lifetimes are modified.
                unsafe {
                    malloc_trim(0);
                }
                let (rss, threads, files) = usage();
                eprintln!(
                    "memory {engine} cycle={} before={} after={rss} threads={threads} fd={files}",
                    index + 1,
                    before.0
                );
                if index == 3 {
                    base = Some((threads, files))
                }
                if let Some((t, f)) = base {
                    assert!(
                        threads <= t + 3 && files <= f + 3,
                        "workers or handles did not retire"
                    );
                }
            }
        }
    }));
}
