//! A single synthetic desktop. No system input, real accounts or filesystem access.
use anyhow::Result;
use async_trait::async_trait;
use ironrdp_displaycontrol::pdu::DisplayControlMonitorLayout;
use ironrdp_server::*;
use sha2::{Digest, Sha256};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::watch,
    time::{Instant, sleep_until},
};

struct Desktop {
    busy: bool,
    cursor_request: Arc<AtomicUsize>,
    tile_sizes: bool,
    size: watch::Sender<DesktopSize>,
    canvas: Option<Arc<[u8]>>,
    disp: bool,
    id: u8,
}
struct Images {
    busy: bool,
    cursor_request: Arc<AtomicUsize>,
    initial_pointer: bool,
    size: watch::Receiver<DesktopSize>,
    canvas: Option<Arc<[u8]>>,
    at: Instant,
    seq: u8,
    id: u8,
}

#[async_trait]
impl RdpServerDisplay for Desktop {
    async fn size(&mut self) -> DesktopSize {
        *self.size.borrow()
    }
    async fn offers_display_control(&mut self) -> bool {
        self.disp
    }
    fn request_layout(&mut self, layout: DisplayControlMonitorLayout) {
        if let Some(m) = layout.monitors().first() {
            let (w, h) = m.dimensions();
            let allowed = (w, h) == (1024, 768)
                || (self.tile_sizes && (200..=2048).contains(&w) && (200..=2048).contains(&h));
            let size = *self.size.borrow();
            if allowed && (w, h) != (u32::from(size.width), u32::from(size.height)) {
                self.size.send_replace(DesktopSize {
                    width: w as u16,
                    height: h as u16,
                });
            }
        }
    }
    async fn updates(
        &mut self,
        _: DisplayContext,
    ) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        Ok(Box::new(Images {
            busy: self.busy,
            cursor_request: self.cursor_request.clone(),
            initial_pointer: true,
            size: self.size.subscribe(),
            canvas: self
                .canvas
                .clone()
                .filter(|_| self.size.borrow().width == 1080),
            at: Instant::now(),
            seq: 0,
            id: self.id,
        }))
    }
}

// Bottom-up BGRA as required by the wire format. Two asymmetric shapes
// expose swapped channels, inverted rows and incorrect hot spots in either engine.
fn test_pointer(text: bool) -> DisplayUpdate {
    let mut pixels = vec![0; 32 * 32 * 4];
    for y in 0..32i32 {
        for x in 0..32i32 {
            let color = if text {
                if (5..=25).contains(&y) && (10..=12).contains(&x)
                    || (6..=16).contains(&x) && ((3..=5).contains(&y) || (25..=27).contains(&y))
                {
                    [52, 155, 255, 255]
                } else {
                    continue;
                }
            } else {
                let radius = (x - 16).pow(2) + (y - 16).pow(2);
                if !(64..=144).contains(&radius) || (x > 16 && y < 16) {
                    continue;
                }
                [240, 218, 49, 255]
            };
            let offset = (((31 - y) * 32 + x) * 4) as usize;
            pixels[offset..offset + 4].copy_from_slice(&color);
        }
    }
    DisplayUpdate::RGBAPointer(RGBAPointer {
        cache_index: if text { 0 } else { 1 },
        width: 32,
        height: 32,
        hot_x: if text { 11 } else { 16 },
        hot_y: if text { 15 } else { 16 },
        data: pixels,
    })
}

#[async_trait]
impl RdpServerDisplayUpdates for Images {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        sleep_until(self.at).await;
        if self.size.has_changed().unwrap_or(false) {
            return Ok(Some(DisplayUpdate::Resize(*self.size.borrow_and_update())));
        }
        self.at = Instant::now() + Duration::from_millis(25);
        let size = *self.size.borrow();
        match self.cursor_request.swap(0, Ordering::AcqRel) {
            1 => return Ok(Some(test_pointer(true))),
            2 => return Ok(Some(test_pointer(false))),
            3 => return Ok(Some(DisplayUpdate::CachedPointer(0))),
            4 => return Ok(Some(DisplayUpdate::DefaultPointer)),
            _ => {}
        }
        if self.seq == 3 && self.initial_pointer {
            self.initial_pointer = false;
            self.seq += 1;
            return Ok(Some(if size.width == 1024 {
                DisplayUpdate::DefaultPointer
            } else {
                DisplayUpdate::HidePointer
            }));
        }
        let (w, h) = if self.seq == 0 {
            (size.width, size.height)
        } else if self.canvas.is_some() {
            (16, 16)
        } else {
            (128, 128)
        };
        // Two large grayscale blocks encode the unique session and changing frame.
        let a = 32 + self.id * 16;
        let b = 16 + (self.seq % 12) * 18;
        let mut data = vec![0u8; usize::from(w) * usize::from(h) * 4];
        for (n, pixel) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let v = if n % usize::from(w) < usize::from(w.min(128) / 2) {
                a
            } else {
                b
            };
            pixel.copy_from_slice(&[v, v, v, 255]);
        }
        if self.busy && self.seq != 0 {
            // A deterministic, poorly compressible pattern, confined to the patch.
            let mut v = u32::from(self.seq);
            for pixel in data.as_chunks_mut::<4>().0 {
                v = v.wrapping_mul(1664525).wrapping_add(1013904223);
                pixel[..3].copy_from_slice(&v.to_be_bytes()[..3]);
            }
        }
        let (x, y) = if let Some(canvas) = self.canvas.as_ref() {
            if self.seq == 0 {
                if data.len() == canvas.len() {
                    data.copy_from_slice(canvas);
                }
                (0, 0)
            } else {
                (size.width - w, size.height - h)
            }
        } else {
            (0, 0)
        };
        self.seq = self.seq.wrapping_add(1);
        Ok(Some(DisplayUpdate::Bitmap(BitmapUpdate {
            x,
            y,
            width: w.try_into().unwrap(),
            height: h.try_into().unwrap(),
            format: PixelFormat::BgrX32,
            data: data.into(),
            stride: (usize::from(w) * 4).try_into().unwrap(),
        })))
    }
}

// Down/up pairs for LCtrl+RAlt+N and then RAlt+N. Bit 8 = E0, bit 9 = key up.
pub const EVENTS: [u16; 10] = [
    0x1d, 0x138, 0x31, 0x231, 0x338, 0x21d, 0x138, 0x31, 0x231, 0x338,
];
use std::sync::atomic::{AtomicUsize, Ordering};
#[derive(Clone, Default)]
pub struct Receiver(
    Arc<AtomicUsize>,
    pub Arc<AtomicUsize>,
    pub Option<Arc<[u8]>>,
    pub Arc<AtomicUsize>,
    pub bool,
    pub Arc<AtomicUsize>,
    pub Option<(u16, u16)>,
    pub Arc<AtomicUsize>,
    pub bool, // Require NLA with the isolated lab identity.
    pub bool, // High-entropy patches for transport pacing tests.
);
impl Receiver {
    fn expected(&self) -> &[u16] {
        if self.4 {
            &[29, 47, 47 | 0x200, 29 | 0x200]
        } else {
            &EVENTS
        }
    }
    pub fn complete(&self) -> bool {
        self.0.load(Ordering::SeqCst) == self.expected().len()
    }
}
impl RdpServerInputHandler for Receiver {
    fn keyboard(&mut self, event: KeyboardEvent) {
        let (scan, ext, up) = match event {
            KeyboardEvent::Pressed {
                code,
                extended,
                extended1: false,
            } => (code, extended, false),
            KeyboardEvent::Released {
                code,
                extended,
                extended1: false,
            } => (code, extended, true),
            _ => return,
        };
        let value = u16::from(scan) | (u16::from(ext) << 8) | (u16::from(up) << 9);
        // Synthetic Win taps only. One nibble per transition in the native
        // test's expected order (L down/up, R down/up).
        if ext && matches!(scan, 0x5b | 0x5c) {
            let key = 1 + usize::from(scan == 0x5c) * 2 + usize::from(up);
            self.3
                .store((self.3.load(Ordering::SeqCst) << 4) | key, Ordering::SeqCst);
        }
        let index = self.0.load(Ordering::SeqCst);
        self.0.store(
            if self.expected().get(index) == Some(&value) {
                index + 1
            } else {
                usize::MAX
            },
            Ordering::SeqCst,
        );
    }
    fn mouse(&mut self, event: MouseEvent) {
        let state = self.7.load(Ordering::Relaxed);
        let next = match (state, event) {
            (3, _) => 3,
            (_, MouseEvent::Move { x: 137, y: 96 }) => 1,
            (
                1,
                MouseEvent::Button {
                    x: 137,
                    y: 96,
                    button: MouseButton::Middle,
                    pressed: true,
                },
            ) => 2,
            (
                2,
                MouseEvent::Button {
                    x: 137,
                    y: 96,
                    button: MouseButton::Middle,
                    pressed: false,
                },
            ) => 3,
            _ => 0,
        };
        self.7.store(next, Ordering::Relaxed);
        self.1.fetch_add(1, Ordering::Relaxed);
    }
}
pub fn display(
    receiver: &Receiver,
    id: u8,
    disp: bool,
    tile_sizes: bool,
) -> Result<impl RdpServerDisplay + use<>> {
    let canvas = receiver.2.clone();
    let cursor_request = receiver.5.clone();
    let dimensions = if let Some((width, height)) = receiver.6 {
        DesktopSize { width, height }
    } else if let Some(pixels) = &canvas {
        anyhow::ensure!(pixels.len() == 1080 * 800 * 4);
        DesktopSize {
            width: 1080,
            height: 800,
        }
    } else {
        DesktopSize {
            width: 800,
            height: 600,
        }
    };
    let (size, _) = watch::channel(dimensions);
    Ok(Desktop {
        busy: receiver.9,
        cursor_request,
        tile_sizes,
        size,
        disp,
        id,
        canvas,
    })
}

pub fn local_tls() -> Result<(tokio_rustls::TlsAcceptor, [u8; 32], Vec<u8>)> {
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()])?;
    let pin = Sha256::digest(cert.der()).into();
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(signing_key.serialize_der());
    let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(vec![cert.der().clone()], key.into())?;
    let tls = tokio_rustls::TlsAcceptor::from(Arc::new(cfg));
    Ok((tls, pin, signing_key.public_key_raw().to_vec()))
}

pub async fn start(
    id: u8,
    disp: bool,
    receiver: Receiver,
) -> Result<(SocketAddr, [u8; 32], tokio::task::JoinHandle<Result<()>>)> {
    start_with_clipboard(id, disp, receiver, None).await
}

pub async fn start_with_clipboard(
    id: u8,
    disp: bool,
    receiver: Receiver,
    clipboard: Option<Box<dyn CliprdrServerFactory>>,
) -> Result<(SocketAddr, [u8; 32], tokio::task::JoinHandle<Result<()>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let (tls, pin, public_key) = local_tls()?;
    let output = display(&receiver, id, disp, clipboard.is_some())?;
    let nla = receiver.8;
    let builder = RdpServer::builder().with_addr(addr);
    let secured = if nla {
        builder.with_hybrid(tls, public_key)
    } else {
        builder.with_tls(tls)
    };
    let mut srv = secured
        .with_input_handler(receiver)
        .with_display_handler(output)
        .with_cliprdr_factory(clipboard)
        .build();
    if nla {
        srv.set_credentials(Some(Credentials {
            username: "fixture".into(),
            password: "local-only-test".into(),
            domain: None,
        }));
    }
    let task = tokio::task::spawn_local(async move {
        let (socket, _) = listener.accept().await?;
        drop(listener); // A second TCP connection can never masquerade as a resize.
        socket.set_nodelay(true)?;
        srv.run_connection(socket).await?;
        Ok(())
    });
    Ok((addr, pin, task))
}
