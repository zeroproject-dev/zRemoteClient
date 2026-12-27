mod fixture;
mod input;
mod native;

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, ValueEnum};
use ironrdp_client::{
    config::{ConfigBuilder, Destination},
    output_channel::output_channel,
    rdp::{RdpClient, RdpInputEvent, RdpOutputEvent as Ev},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

#[derive(Parser)]
struct Options {
    /// Automatic chooses FreeRDP when a trusted adapter is supplied, otherwise IronRDP.
    #[arg(long, value_enum, default_value = "auto")]
    engine: Engine,
    #[arg(long)]
    adapter: Option<PathBuf>,
    #[arg(long, default_value="1",value_parser=clap::value_parser!(u8).range(1..=8))]
    sessions: u8,
    #[arg(long)]
    no_disp: bool,
    /// Negative control: deliberately ask the engine to resize without an advertised channel.
    #[arg(long, requires = "no_disp")]
    probe_fallback: bool,
    /// Check two fixed AltGr sequences over RDP, exclusively against the in-process fixture.
    #[arg(long,conflicts_with_all=["remote","wrong_pin"])]
    keys: bool,
    #[arg(long)]
    wrong_pin: bool,
    /// Only for an authorized test endpoint. Never sends keyboard, clipboard or resize.
    #[arg(long)]
    remote: Option<SocketAddr>,
    #[arg(long, requires = "remote")]
    fingerprint: Option<String>,
    #[arg(long, requires = "prompt")]
    username: Option<String>,
    #[arg(long, requires = "remote")]
    prompt: bool,
}
#[derive(Debug, Clone, Copy, ValueEnum, PartialEq)]
enum Engine {
    Auto,
    Ironrdp,
    Freerdp,
    Both,
    Mixed,
}

#[derive(Clone)]
struct Target {
    addr: SocketAddr,
    pin: [u8; 32],
    local: bool,
    id: u8,
    user: String,
    password: Arc<Zeroizing<String>>,
    no_disp: bool,
    probe_fallback: bool,
    keys: bool,
}

#[derive(Default)]
struct Measure {
    first: Option<u128>,
    updates: u32,
    changes: u32,
    previous: Option<u8>,
    resize: Option<Instant>,
    resize_ms: Option<u128>,
    width: u16,
    height: u16,
    wrong_session: bool,
    rejected: bool,
    connected: bool,
    fallback: bool,
}

impl Measure {
    fn sample(
        &mut self,
        t: &Target,
        start: Instant,
        w: u16,
        h: u16,
        pair: Option<(u8, u8)>,
    ) -> i32 {
        self.width = w;
        self.height = h;
        self.updates += 1;
        if !t.local {
            self.first.get_or_insert(start.elapsed().as_millis());
            return 2;
        }
        let Some((id, seq)) = pair else { return 0 };
        if id.abs_diff(32 + t.id * 16) > 5 {
            self.wrong_session = true;
            return 2;
        }
        self.first.get_or_insert(start.elapsed().as_millis());
        if self.previous.is_none_or(|n| n.abs_diff(seq) > 6) {
            self.changes += 1;
            self.previous = Some(seq);
            if t.keys && self.changes == 1 {
                return 3;
            }
        }
        if self.changes >= 5 && self.resize.is_none() {
            self.resize = Some(Instant::now());
            // In production this must come from negotiated capabilities.
            // Only the simulator knows before the engine announces the channel.
            return if t.no_disp && !t.probe_fallback { 0 } else { 1 };
        }
        if let Some(at) = self.resize {
            if (w, h) == (1024, 768) {
                self.resize_ms.get_or_insert(at.elapsed().as_millis());
            }
            if (self.resize_ms.is_some() && self.changes >= 25)
                || (t.no_disp && at.elapsed() > Duration::from_secs(10))
            {
                return 2;
            }
        }
        0
    }
    fn passed(&self, t: &Target, negative: bool) -> bool {
        if negative {
            return self.rejected && !self.connected && self.first.is_none();
        }
        self.connected
            && self.first.is_some()
            && !self.wrong_session
            && !self.fallback
            && (!t.local
                || (self.changes >= 25
                    && if t.no_disp {
                        self.resize_ms.is_none()
                            && self
                                .resize
                                .is_some_and(|v| v.elapsed() >= Duration::from_secs(10))
                    } else {
                        self.resize_ms.is_some()
                    }))
    }
}

async fn iron(t: Target) -> Result<Measure> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let rejected = Arc::new(AtomicBool::new(false));
    let notice = rejected.clone();
    let pin = t.pin;
    use ironrdp_pdu::rdp::capability_sets::MajorPlatformType as Os;
    let platform = if cfg!(windows) {
        Os::WINDOWS
    } else if cfg!(target_os = "macos") {
        Os::MACINTOSH
    } else {
        Os::UNIX
    };
    let cfg = ConfigBuilder::new()
        .with_client_build(1)
        .with_platform(platform)
        .with_client_name("zrc-lab")
        .with_client_dir("zrc-lab")
        .with_destination(Destination::new(t.addr.to_string())?)
        .with_username(&t.user)
        .with_password(t.password.as_str())
        .with_autologon(!t.password.is_empty())
        .with_credssp(false)
        .with_tls(true)
        .with_certificate_validation(ironrdp_tls::CertificateValidation::Strict)
        .with_certificate_validation_callback(Arc::new(move |cert, _, _| {
            let ok = <[u8; 32]>::from(Sha256::digest(cert)) == pin;
            notice.store(!ok, Ordering::SeqCst);
            ok
        }))
        .with_graphics_pipeline(false)
        .with_desktop_width(800)
        .with_desktop_height(600)
        .with_connection_timeout(Duration::from_secs(8))
        .build()?;
    let (tx, mut rx) = output_channel(32);
    let client = RdpClient::new(cfg, tx)
        .with_desktop_updates()
        .with_auto_reconnect(0);
    let input = client.input_sender();
    let mut m = Measure::default();
    let start = Instant::now();
    let mut runner = tokio::task::spawn_local(async move {
        client.run().await;
    });
    let mut marker = [None, None];
    let mut size = (0, 0);
    let run = async {
        while let Some(event) = rx.recv().await {
            match event {
                Ev::Connected => m.connected = true,
                Ev::DesktopUpdate(d) => {
                    let region = d.region();
                    let stride = usize::from(region.right - region.left) + 1;
                    let extent = (d.width().get(), d.height().get());
                    if size != extent {
                        marker = [None, None];
                        size = extent;
                    }
                    // IronRDP can report adjacent tiles independently. Retain the other
                    // sample across dirty rectangles, never across desktop generations.
                    for (i, x) in [24u16, 96].into_iter().enumerate() {
                        if t.local
                            && (region.left..=region.right).contains(&x)
                            && (region.top..=region.bottom).contains(&32)
                        {
                            let at = usize::from(32 - region.top) * stride
                                + usize::from(x - region.left);
                            marker[i] = Some(d.buffer()[at] as u8);
                        }
                    }
                    let pair = marker[0].zip(marker[1]);
                    match m.sample(&t, start, d.width().get(), d.height().get(), pair) {
                        1 => input
                            .try_send(RdpInputEvent::Resize {
                                width: 1024,
                                height: 768,
                                scale_factor: 100,
                                physical_size: None,
                            })
                            .map_err(|_| anyhow::anyhow!("resize queue"))?,
                        2 => break,
                        3 if t.local => {
                            use ironrdp_pdu::input::fast_path::{
                                FastPathInputEvent, KeyboardFlags,
                            };
                            let keys = fixture::EVENTS
                                .into_iter()
                                .map(|scan| {
                                    let mut flags = KeyboardFlags::empty();
                                    flags.set(KeyboardFlags::EXTENDED, scan & 256 != 0);
                                    flags.set(KeyboardFlags::RELEASE, scan & 512 != 0);
                                    FastPathInputEvent::KeyboardEvent(flags, scan as u8)
                                })
                                .collect();
                            input
                                .try_send(RdpInputEvent::FastPath(keys))
                                .map_err(|_| anyhow::anyhow!("keyboard queue"))?;
                        }
                        _ => (),
                    }
                }
                Ev::ConnectionFailure(e) => {
                    if t.local {
                        eprintln!("fixture negotiation: {e}")
                    }
                    break;
                }
                Ev::DisplayResizeFallback(_) => {
                    m.fallback = true;
                    break;
                }
                Ev::Terminated(res) => {
                    if t.local
                        && let Err(e) = res
                    {
                        eprintln!("fixture ended: {e}")
                    }
                    break;
                }
                _ => (),
            }
        }
        Ok::<(), anyhow::Error>(())
    };
    let result = tokio::time::timeout(Duration::from_secs(12), run).await;
    if m.connected && !m.fallback && result.is_ok() {
        input.request_graceful_close();
        let _ = tokio::time::timeout(Duration::from_millis(700), async {
            while let Some(event) = rx.recv().await {
                if matches!(event, Ev::Terminated(_)) {
                    break;
                }
            }
        })
        .await;
    }
    input.request_close();
    drop(rx);
    if tokio::time::timeout(Duration::from_secs(1), &mut runner)
        .await
        .is_err()
    {
        runner.abort();
    }
    if result.is_err() {
        eprintln!(
            "deadline. connected={} updates={} changes={} size={}x{}",
            m.connected, m.updates, m.changes, m.width, m.height
        );
    }
    if let Ok(r) = result {
        r?;
    }
    m.rejected = rejected.load(Ordering::SeqCst);
    Ok(m)
}

async fn probe(
    engine: Engine,
    opt: Arc<Options>,
    password: Arc<Zeroizing<String>>,
    id: u8,
) -> Result<bool> {
    let receiver = fixture::Receiver::default();
    let (addr, mut pin, server) = if let Some(addr) = opt.remote {
        let fp = opt
            .fingerprint
            .as_ref()
            .context("verified SHA-256 fingerprint required")?
            .replace(':', "");
        ensure!(fp.is_ascii() && fp.len() == 64, "expected SHA-256");
        let mut pin = [0; 32];
        for (i, b) in pin.iter_mut().enumerate() {
            *b = u8::from_str_radix(&fp[i * 2..i * 2 + 2], 16)?;
        }
        (addr, pin, None)
    } else {
        let (addr, pin, job) = fixture::start(id, !opt.no_disp, receiver.clone()).await?;
        (addr, pin, Some(job))
    };
    if opt.wrong_pin {
        pin[0] ^= 1
    }
    let t = Target {
        addr,
        pin,
        local: server.is_some(),
        id,
        user: opt.username.clone().unwrap_or_else(|| {
            if server.is_some() {
                "lab".into()
            } else {
                String::new()
            }
        }),
        password,
        no_disp: opt.no_disp,
        probe_fallback: opt.probe_fallback,
        keys: opt.keys,
    };
    let start = Instant::now();
    let outcome = match engine {
        Engine::Ironrdp => iron(t.clone()).await,
        Engine::Freerdp => {
            native::run(t.clone(), opt.adapter.clone().context("specify --adapter")?).await
        }
        _ => unreachable!(),
    };
    if let Some(task) = server {
        if task.is_finished() {
            if let Ok(Err(e)) = task.await
                && !opt.wrong_pin
                && outcome.as_ref().is_ok_and(|m| !m.connected)
            {
                eprintln!("fixture: {e}")
            }
        } else {
            task.abort()
        }
    }
    let m = outcome?;
    let pass = m.passed(&t, opt.wrong_pin) && (!opt.keys || receiver.complete());
    println!(
        "{}",
        json!({"engine":format!("{engine:?}"),"session":id,"fixture":t.local,"ok":pass,"connected":m.connected,
        "first_ms":m.first,"updates":m.updates,"marker_changes":m.changes,"size":[m.width,m.height],"resize_ms":m.resize_ms,
        "scancodes_ok":opt.keys.then(||receiver.complete()),"resize_reconnect":m.fallback,"wrong_session":m.wrong_session,"pin_rejected":m.rejected,"total_ms":start.elapsed().as_millis()})
    );
    Ok(pass)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let opt = Arc::new(Options::parse());
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    ensure!(
        opt.remote.is_none() || (opt.sessions == 1 && !opt.wrong_pin && !opt.no_disp),
        "remote only supports read-only single sessions"
    );
    let password = if opt.prompt {
        ensure!(opt.username.is_some(), "username required");
        let secret = rpassword::prompt_password("Contraseña RDP de prueba (solo memoria): ")?;
        ensure!(!secret.is_empty(), "cancelled");
        Zeroizing::new(secret)
    } else {
        Zeroizing::new(String::new())
    };
    let password = Arc::new(password);
    ensure!(
        opt.engine != Engine::Mixed || opt.sessions >= 2,
        "mixed requires at least 2 local sessions"
    );
    let engines = match opt.engine {
        Engine::Auto => vec![if opt.adapter.is_some() {
            Engine::Freerdp
        } else {
            Engine::Ironrdp
        }],
        Engine::Both => vec![Engine::Ironrdp, Engine::Freerdp],
        other => vec![other],
    };
    ensure!(
        opt.adapter.is_some() || engines == [Engine::Ironrdp],
        "supply --adapter for FreeRDP"
    );
    let mut ok = true;
    for e in engines {
        let local = tokio::task::LocalSet::new();
        let mut sessions = Vec::new();
        for id in 1..=opt.sessions {
            let engine = match e {
                Engine::Mixed if id % 2 == 0 => Engine::Freerdp,
                Engine::Mixed => Engine::Ironrdp,
                _ => e,
            };
            sessions.push(local.spawn_local(probe(engine, opt.clone(), password.clone(), id)));
        }
        local
            .run_until(async {
                for s in sessions {
                    match s.await {
                        Ok(Ok(pass)) => ok &= pass,
                        Ok(Err(e)) => {
                            eprintln!("{e:#}");
                            ok = false
                        }
                        Err(_) => ok = false,
                    }
                }
            })
            .await;
        if opt.remote.is_some() {
            if !ok && opt.prompt {
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
    if !ok {
        bail!("one or more probes failed")
    }
    Ok(())
}
