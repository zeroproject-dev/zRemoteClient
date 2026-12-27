use crate::{native, pointer::Cursor, screen::Frame};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use tokio::sync::mpsc as queue;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Engine {
    #[default]
    FreeRDP,
    IronRDP,
}
impl std::fmt::Display for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub server: String,
    #[serde(skip_serializing_if = "crate::access::Route::direct")]
    pub route: crate::access::Route,
    pub username: String,
    pub engine: Engine,
    pub nla: bool,
    pub clipboard: crate::paste::Direction,
    pub audio: crate::audio::Playback,
    #[serde(deserialize_with = "crate::limits::deserialize")]
    pub limits: crate::limits::Limits,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<crate::display::Resolution>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub force_adaptive: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub all_screens: bool,
    pub microphone: bool,
    #[serde(skip_serializing_if = "crate::sharing::Sharing::empty")]
    pub sharing: crate::sharing::Sharing,
    pub favorite: bool,
    pub folder: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub follow_folder: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub last_used: u64,
    // An opaque local reference only. Imports must always discard this field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_id: Option<String>,
}
fn is_zero(n: &u64) -> bool {
    *n == 0
}
impl Profile {
    pub fn display_mode(&self, default: crate::Mode) -> crate::Mode {
        if self.all_screens {
            return crate::Mode::Fit;
        }
        self.resolution.map_or(
            if self.force_adaptive {
                crate::Mode::Adaptive
            } else {
                default
            },
            |r| r.mode(),
        )
    }
    pub fn address(&self) -> Result<(String, u16)> {
        let raw = self.server.trim();
        ensure!(
            !raw.is_empty()
                && !raw.contains(char::is_whitespace)
                && !raw.contains(['/', '@', '\\', '\0']),
            "Indica un equipo o una IP y, si procede, el puerto."
        );
        let (host, port) = if let Ok(addr) = raw.parse::<std::net::SocketAddr>() {
            (addr.ip().to_string(), addr.port())
        } else if let Ok(ip) = raw
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(raw)
            .parse::<std::net::Ipv6Addr>()
        {
            (ip.to_string(), 3389)
        } else if let Some((h, p)) = raw.split_once(':') {
            (h.to_owned(), p.parse::<u16>().unwrap_or(0))
        } else {
            (raw.to_owned(), 3389)
        };
        ensure!(
            !host.is_empty()
                && port != 0
                && host.len() < 256
                && !host.contains(['[', ']', '|'])
                && !host.contains(char::is_control),
            "Revisa el nombre y el puerto (1 a 65535)."
        );
        Ok((host, port))
    }
    pub fn endpoint(&self) -> Option<String> {
        let (host, port) = self.address().ok()?;
        Some(if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{}:{port}", host.to_ascii_lowercase())
        })
    }
    pub fn account(&self) -> (&str, &str) {
        self.username
            .trim()
            .split_once('\\')
            .unwrap_or(("", self.username.trim()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Key(u16, bool),
    Mouse(u16, u16, u16),
    Resize(u16, u16),
    Refresh,
    OfferClipboard,
}
pub enum Notice {
    Certificate(String, mpsc::SyncSender<bool>, bool),
    End(String),
    Fallback,
}
pub struct Link {
    pub traffic: Arc<crate::limits::Traffic>,
    pub audio: crate::audio::Route,
    pub clip: crate::paste::Channel,
    pub frame: Arc<Mutex<Frame>>,
    pub tx: queue::Sender<Input>,
    pub notices: mpsc::Receiver<Notice>,
    stop: Arc<AtomicBool>,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.audio.set(false);
        self.clip.focus(None);
        self.retire();
    }
}
impl Link {
    #[cfg(feature = "test-desktop")]
    pub fn finish_lab(self) -> Result<()> {
        // Let the worker close audio and TLS before the test process exits.
        self.stop.store(true, Ordering::Release);
        ensure!(
            matches!(
                self.notices.recv_timeout(std::time::Duration::from_secs(5)),
                Ok(Notice::End(_))
            ),
            "Lab worker did not finish cleanly"
        );
        Ok(())
    }

    pub fn retire(&self) {
        self.frame
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retire();
    }
    pub fn send(&self, input: Input) {
        // Never silently discard a key release if the destination stops consuming input.
        if self.tx.try_send(input).is_err()
            && !matches!(
                input,
                Input::Mouse(0x800, ..) | Input::Resize(..) | Input::Refresh
            )
        {
            self.stop.store(true, Ordering::Release);
        }
    }
}

type CertificateCheck = Arc<dyn Fn(&[u8], bool) -> bool + Send + Sync>;
pub struct Worker {
    pub traffic: Arc<crate::limits::Traffic>,
    pub clip: crate::paste::Channel,
    pub profile: Profile,
    pub secret: Zeroizing<String>,
    pub frame: Arc<Mutex<Frame>>,
    pub input: queue::Receiver<Input>,
    pub size: (u16, u16),
    pub layout: u32,
    pub graphics: bool,
    notices: mpsc::Sender<Notice>,
    stop: Arc<AtomicBool>,
    pub trust: CertificateCheck,
    #[cfg(feature = "test-desktop")]
    lab_socket: Option<std::net::TcpStream>,
}
impl Worker {
    pub fn cursor(&self, cursor: Cursor) {
        // Coalesce animated pointers. Only the newest shape needs to reach the GPU.
        if let Ok(mut frame) = self.frame.lock() {
            frame.cursor = Some(cursor);
            if frame.visible() {
                crate::wake();
            }
        }
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
}

pub fn network_lost() -> anyhow::Error {
    std::io::Error::new(
        std::io::ErrorKind::ConnectionReset,
        "Se perdió la conexión de red.",
    )
    .into()
}

fn transport(error: &(dyn std::error::Error + 'static)) -> bool {
    use std::io::ErrorKind::*;
    let mut cause = Some(error);
    while let Some(e) = cause {
        if let Some(io) = e.downcast_ref::<std::io::Error>() {
            return matches!(
                io.kind(),
                ConnectionReset
                    | ConnectionAborted
                    | ConnectionRefused
                    | NotConnected
                    | BrokenPipe
                    | TimedOut
                    | UnexpectedEof
                    | HostUnreachable
                    | NetworkUnreachable
                    | NetworkDown
            );
        }
        cause = e.source();
    }
    false
}
const BACKOFF: [u64; 3] = [2, 5, 10];

fn run(worker: &mut Worker, reconnect: bool, audio: &crate::audio::Route) -> Result<()> {
    let mut attempt = 0;
    let mut was_live = false;
    loop {
        let started = std::time::Instant::now();
        worker
            .profile
            .sharing
            .validate(worker.profile.engine)
            .map_err(|e| anyhow::anyhow!("{}", crate::tr(e)))?;
        worker.profile.all_screens = worker.frame.lock().unwrap().all_screens;
        ensure!(
            !worker.profile.all_screens || worker.profile.engine == Engine::FreeRDP,
            "{}",
            crate::tr("Usar varias pantallas requiere FreeRDP.")
        );
        worker.traffic.reset();
        audio.reset_signal();
        worker
            .profile
            .route
            .validate(&worker.profile)
            .map_err(|e| anyhow::anyhow!("{}", crate::tr(e)))?;
        let (tunnel, socket) = crate::access::Tunnel::open(&worker.profile)?.unzip();
        #[cfg(feature = "test-desktop")]
        let socket = worker.lab_socket.take().or(socket);
        let result = match worker.profile.engine {
            Engine::FreeRDP => native::connect(worker, socket),
            Engine::IronRDP => iron(worker, socket),
        };
        if tunnel.is_some()
            && !was_live
            && result.is_err()
            && worker.frame.lock().unwrap().size[0] == 0
            && result.as_ref().is_err_and(|e| transport(e.as_ref()))
        {
            anyhow::bail!("{}", crate::tr(crate::access::SSH_FAILED));
        }
        drop(tunnel);
        if !reconnect || worker.stopped() || !result.as_ref().is_err_and(|e| transport(e.as_ref()))
        {
            return result;
        }
        {
            let mut frame = worker.frame.lock().unwrap();
            if frame.size[0] != 0 {
                was_live = true;
                worker.size = frame
                    .fixed_size
                    .unwrap_or((frame.size[0] as u16, frame.size[1] as u16));
                if started.elapsed() >= Duration::from_secs(60) {
                    attempt = 0;
                }
            }
            if !was_live || attempt >= BACKOFF.len() {
                return result;
            }
            frame.reconnect(attempt + 1);
        }
        worker.clip.reset();
        crate::wake();
        for _ in 0..BACKOFF[attempt] * 10 {
            if worker.stopped() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        attempt += 1;
        // Never replay keystrokes, clicks or a clipboard offer on the new transport.
        while worker.input.try_recv().is_ok() {}
        if worker.stopped() {
            return Ok(());
        }
    }
}

#[cfg(test)]
pub fn start(
    profile: Profile,
    secret: Zeroizing<String>,
    size: (u16, u16),
    trusted: Option<[u8; 32]>,
) -> Link {
    start_configured(
        profile,
        Some(secret),
        size,
        trusted,
        &crate::Preferences::default(),
    )
}
// A workspace supplies no secret. Its dedicated worker looks up the profile
// in the system vault without blocking other sessions or the UI.
pub fn start_configured(
    profile: Profile,
    secret: Option<Zeroizing<String>>,
    size: (u16, u16),
    trusted: Option<[u8; 32]>,
    prefs: &crate::Preferences,
) -> Link {
    start_inner(
        profile,
        secret,
        size,
        trusted,
        prefs,
        #[cfg(feature = "test-desktop")]
        None,
    )
}

pub(crate) fn start_inner(
    profile: Profile,
    secret: Option<Zeroizing<String>>,
    size: (u16, u16),
    trusted: Option<[u8; 32]>,
    prefs: &crate::Preferences,
    #[cfg(feature = "test-desktop")] lab_socket: Option<std::net::TcpStream>,
) -> Link {
    #[cfg(feature = "test-desktop")]
    if let Some(socket) = &lab_socket {
        // A shaped test link must never fall back to a direct connection.
        // Only a socket already connected to this exact VM can be retried.
        assert!(trusted.is_some() && profile.route.method == crate::access::Method::Direct);
        if !prefs.disable_reconnect {
            assert_eq!(socket.peer_addr().unwrap().to_string(), profile.server);
        }
    }
    let reconnect = !prefs.disable_reconnect;
    let (tx, input) = queue::channel(512);
    let (notices, rx) = mpsc::channel();
    let frame = Arc::new(Mutex::new(Frame::default()));
    {
        let mut surface = frame.lock().unwrap();
        surface.fixed_size = profile.resolution.map(|r| (r.width, r.height));
        surface.all_screens = profile.all_screens;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let request = notices.clone();
    let cancel = stop.clone();
    let accepted_gateway = Mutex::new(None::<Vec<u8>>);
    let trust = Arc::new(move |hash: &[u8], gateway: bool| {
        if let Some(expected) = trusted {
            return !gateway && hash == expected;
        }
        let mut cached = accepted_gateway.lock().unwrap_or_else(|e| e.into_inner());
        if gateway && cached.as_deref() == Some(hash) {
            return true;
        }
        if cancel.load(Ordering::Acquire) {
            return false;
        }
        let (reply, wait) = mpsc::sync_channel(1);
        let fp = hash
            .iter()
            .map(|x| format!("{x:02X}"))
            .collect::<Vec<_>>()
            .join(":");
        if request
            .send(Notice::Certificate(fp, reply, gateway))
            .is_err()
        {
            return false;
        }
        crate::wake();
        for _ in 0..450 {
            if cancel.load(Ordering::Acquire) {
                return false;
            }
            match wait.recv_timeout(Duration::from_millis(100)) {
                Ok(yes) => {
                    if gateway && yes {
                        *cached = Some(hash.to_owned());
                    }
                    return yes;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return false,
                _ => {}
            }
        }
        false
    });
    let clip = crate::paste::Channel::default();
    let audio = crate::audio::Route::default();
    let route = audio.clone();
    let traffic = Arc::new(crate::limits::Traffic::default());
    traffic.configure(profile.limits.mbps);
    traffic.set_network(crate::limits::Tuner::default().network(profile.limits.preset));
    let from_workspace = secret.is_none();
    let mut worker = Worker {
        #[cfg(feature = "test-desktop")]
        lab_socket,
        traffic: traffic.clone(),
        clip: clip.clone(),
        profile,
        secret: secret.unwrap_or_default(),
        frame: frame.clone(),
        input,
        size,
        layout: crate::keys::layout(),
        graphics: !prefs.classic_graphics,
        notices,
        stop: stop.clone(),
        trust,
    };
    std::thread::spawn(move || {
        route.bind();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if from_workspace {
                worker.secret = workspace_secret(&worker.profile)?;
            }
            run(&mut worker, reconnect, &route)
        }));
        route.set(false);
        let msg = match result {
            Ok(Ok(())) => "El equipo cerró la conexión.".to_owned(),
            Ok(Err(e)) => e.to_string(),
            Err(_) => "El motor interrumpió la sesión.".into(),
        };
        let _ = worker.notices.send(Notice::End(msg));
        crate::wake();
    });
    Link {
        traffic,
        audio,
        clip,
        frame,
        tx,
        notices: rx,
        stop,
    }
}

fn workspace_secret(p: &Profile) -> Result<Zeroizing<String>> {
    if let Some(key) = crate::vault::key(p) {
        let secret = crate::vault::read(&key).map_err(|e| anyhow::anyhow!(e))?;
        ensure!(
            !secret.is_empty() && !secret.contains('\0'),
            "Escribe la contraseña para conectar."
        );
        Ok(secret)
    } else {
        ensure!(
            !p.nla && p.credential_id.is_none(),
            "Escribe la contraseña para conectar."
        );
        Ok(Zeroizing::default())
    }
}

fn iron(w: &mut Worker, socket: Option<std::net::TcpStream>) -> Result<()> {
    ironrdp_tls::flow::bind(w.traffic.clone());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(tokio::task::LocalSet::new().run_until(iron_session(w, socket)))
}

async fn iron_session(w: &mut Worker, socket: Option<std::net::TcpStream>) -> Result<()> {
    use ironrdp_client::{
        config::{ConfigBuilder, Destination},
        output_channel::output_channel,
        rdp::{RdpClient, RdpInputEvent, RdpOutputEvent as Ev},
    };
    use ironrdp_pdu::{
        input::{
            fast_path::{FastPathInputEvent as Fast, KeyboardFlags},
            mouse::{MousePdu, PointerFlags},
        },
        rdp::capability_sets::MajorPlatformType as Os,
    };
    use sha2::{Digest, Sha256};
    let address = w
        .profile
        .endpoint()
        .ok_or_else(|| anyhow::anyhow!("Destino RDP inválido."))?;
    let (domain, user) = w.profile.account();
    let check = w.trust.clone();
    let platform = if cfg!(windows) {
        Os::WINDOWS
    } else if cfg!(target_os = "macos") {
        Os::MACINTOSH
    } else {
        Os::UNIX
    };
    let mut cfg = ConfigBuilder::new()
        .with_client_build(1)
        .with_platform(platform)
        .with_client_name(crate::identity::PRODUCT)
        .with_client_dir(crate::identity::PRODUCT)
        .with_destination(Destination::new(address)?)
        .with_username(user)
        .with_password(w.secret.as_str())
        .with_autologon(!w.secret.is_empty())
        .with_credssp(w.profile.nla)
        .with_tls(!w.profile.nla)
        .with_certificate_validation(ironrdp_tls::CertificateValidation::Strict)
        .with_certificate_validation_callback(Arc::new(move |cert, _, _| {
            // An unknown issuer can mask an expired leaf in the original TLS error.
            // A remembered exception must never extend the certificate's lifetime.
            x509_parser::parse_x509_certificate(cert).is_ok_and(|(rest, leaf)| {
                rest.is_empty() && leaf.validity().is_valid() && check(&Sha256::digest(cert), false)
            })
        }))
        .with_clipboard(ironrdp_client::config::ClipboardType::Enable)
        // Windows expects RDPDR alongside RDPSND. Register its empty
        // backend only. No local device is published for playback.
        .with_rdpdr(true)
        .with_ports(false)
        .with_printers(false)
        .with_sound(true)
        .with_audio_capture(w.profile.microphone)
        .with_audio_latency(crate::audio::LATENCY)
        .with_graphics_pipeline(w.graphics)
        // xrdp 0.10.6.1 can send a bulk-compressed Control PDU during
        // reactivation. IronRDP 0.3.0 rejects it before FontMap. Keep the
        // bitmap codecs, but don't advertise MPPC for this engine.
        .with_compression(false)
        .with_server_pointer(true)
        .with_pointer_software_rendering(false)
        .with_desktop_width(w.size.0)
        .with_desktop_height(w.size.1)
        .with_connection_timeout(Duration::from_secs(15));
    use ironrdp_pdu::{
        gcc::ConnectionType as Network, rdp::client_info::PerformanceFlags as Flags,
    };
    let network = w.traffic.network();
    if network != Network::NotUsed {
        let flags = match network {
            Network::BroadbandLow => {
                Flags::DISABLE_WALLPAPER
                    | Flags::DISABLE_FULLWINDOWDRAG
                    | Flags::DISABLE_MENUANIMATIONS
                    | Flags::DISABLE_CURSOR_SHADOW
            }
            Network::BroadbandHigh => Flags::default() | Flags::DISABLE_WALLPAPER,
            _ => Flags::ENABLE_FONT_SMOOTHING | Flags::ENABLE_DESKTOP_COMPOSITION,
        };
        cfg = cfg
            .with_connection_type(network)
            .with_performance_flags(flags)
            .with_lossy_compression(network != Network::Lan);
    }
    if w.layout != 0 {
        cfg = cfg.with_keyboard_layout(w.layout);
    }
    if !domain.is_empty() {
        cfg = cfg.with_domain(domain);
    }
    let (tx, mut rx) = output_channel(4);
    let client = RdpClient::new(
        cfg.build()
            .map_err(|_| anyhow::anyhow!("Revisa la configuración de IronRDP."))?,
        tx,
    )
    .with_desktop_updates()
    .without_resize_reconnect()
    .with_auto_reconnect(0);
    let input = client.input_sender();
    let client = client
        .with_cliprdr_backend_factory(Box::new(crate::paste::Iron(w.clip.clone(), input.clone())));
    let socket = socket
        .map(|s| {
            s.set_nonblocking(true)?;
            tokio::net::TcpStream::from_std(s)
        })
        .transpose()?;
    let mut runner = tokio::task::spawn_local(async move {
        if let Some(socket) = socket {
            ironrdp_client::rdp::run_with_socket(client, socket).await;
        } else {
            client.run().await;
        }
    });
    let mut connected = false;
    loop {
        tokio::select! {
            update=rx.recv()=>match update {
                Some(Ev::Connected)=>{connected=true; w.traffic.connected();},
                Some(Ev::NetworkCharacteristics{average_rtt_ms,base_rtt_ms,..})=>{
                    w.frame.lock().unwrap().rtt=u64::from(if average_rtt_ms==0 {base_rtt_ms.unwrap_or(0)}else{average_rtt_ms});
                }
                Some(Ev::Terminated(Err(err))) if transport(&err)=>return Err(network_lost()),
                Some(Ev::ConnectionFailure(err)) if transport(&err)=>return Err(network_lost()),
                Some(Ev::PointerHidden)=>w.cursor(Cursor::Hidden),
                Some(Ev::PointerDefault)=>w.cursor(Cursor::Default),
                Some(Ev::PointerBitmap(p))=>w.cursor(Cursor::rgba(
                    [p.width.into(),p.height.into()], [p.hotspot_x.into(),p.hotspot_y.into()], &p.bitmap_data
                )),
                Some(Ev::DisplayResizeFallback(_) | Ev::MonitorLayoutRejected)=>{let _=w.notices.send(Notice::Fallback);crate::wake();},
                Some(Ev::DesktopUpdate(d))=>{
                    let (pixels, width, height, region) = d.into_parts();
                    let rect = [region.left, region.top, region.right-region.left+1, region.bottom-region.top+1].map(u32::from);
                    w.frame.lock().unwrap().packed([width.get().into(), height.get().into()],rect,pixels)?;
                }
                #[cfg(test)]
                Some(Ev::Terminated(Err(err))) if connected => {
                    return Err(anyhow::anyhow!("IronRDP: {}",err.report()));
                }
                Some(Ev::Terminated(_)|Ev::ConnectionFailure(_))|None=>break,
                _=>{}
            },
            next=w.input.recv()=>{
                let Some(event)=next else {break};
                if !connected {continue}
                let fast=match event {
                    Input::OfferClipboard => {
                        crate::paste::offer(&w.clip, &input);
                        continue
                    }
                    Input::Refresh => {
                        let _ = input.try_send(RdpInputEvent::RefreshDesktop);
                        continue
                    }
                    Input::Resize(width,height)=>{
                        if width > 0 && height > 0
                            && input.try_send(RdpInputEvent::Resize {
                                width, height, scale_factor: 100, physical_size: None,
                            }).is_err()
                        {
                            let _ = w.notices.send(Notice::Fallback);
                            crate::wake();
                        }
                        continue
                    }
                    Input::Key(code,down)=>{
                        let mut flags=KeyboardFlags::empty();
                        flags.set(KeyboardFlags::EXTENDED,code&0x100!=0);
                        flags.set(KeyboardFlags::RELEASE,!down);
                        Fast::KeyboardEvent(flags,code as u8)
                    }
                    Input::Mouse(flags,x,y)=>{
                        let wheel=flags & 0x600!=0;
                        let units=if wheel{((flags as i16)<<7)>>7}else{0};
                        Fast::MouseEvent(MousePdu{flags:PointerFlags::from_bits_retain(flags&!0x1ff),number_of_wheel_rotation_units:units,x_position:x,y_position:y})
                    }
                };
                input.try_send(RdpInputEvent::FastPath([fast].into_iter().collect())).map_err(|_|anyhow::anyhow!("IronRDP dejó de aceptar entrada."))?;
            }
        }
        if w.stopped() {
            break;
        }
    }
    input.request_graceful_close();
    if tokio::time::timeout(Duration::from_millis(700), &mut runner)
        .await
        .is_err()
    {
        input.request_close();
        runner.abort();
    }
    ensure!(
        connected,
        "IronRDP no pudo iniciar la sesión. Revisa destino, certificado, acceso y NLA."
    );
    Ok(())
}
#[cfg(test)]
pub fn mock(frame: Arc<Mutex<Frame>>) -> (Link, queue::Receiver<Input>) {
    idle(frame)
}

/// A restored temporary tab stays offline until its owner reviews it.
pub fn idle(frame: Arc<Mutex<Frame>>) -> (Link, queue::Receiver<Input>) {
    let (tx, input) = queue::channel(32);
    (
        Link {
            traffic: Default::default(),
            audio: Default::default(),
            clip: crate::paste::Channel::default(),
            frame,
            tx,
            notices: mpsc::channel().1,
            stop: Arc::new(AtomicBool::new(false)),
        },
        input,
    )
}
