//! No pointers to Rust storage outlive the synchronous session call.
use crate::session::{Input, Worker};
use anyhow::{Result, bail, ensure};
use std::{
    ffi::{CString, c_char, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::OnceLock,
};
use zeroize::Zeroizing;

type Verify = unsafe extern "C" fn(*mut c_void, *const u8) -> i32;
type Frame = unsafe extern "C" fn(*mut c_void, *const u8, u32, u32, u32, u32, u32, u32, u32) -> i32;
type Poll = unsafe extern "C" fn(*mut c_void, *mut u16) -> i32;
type Cursor = unsafe extern "C" fn(*mut c_void, i32);
type Shape = unsafe extern "C" fn(*mut c_void, *const u8, u32, u32, u32, u32);
type Clipboard = unsafe extern "C" fn(*mut c_void, i32, *mut u8, u32) -> u32;
type Audio = unsafe extern "C" fn(*mut c_void, u32, u32, *const u8, usize) -> u32;
unsafe extern "C" fn audio(
    ptr: *mut c_void,
    rate: u32,
    channels: u32,
    data: *const u8,
    size: usize,
) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: FreeRDP joins channel workers before the adapter returns.
        let b = unsafe { &*ptr.cast::<Bridge>() };
        if b.worker.stopped() {
            return 0;
        }
        if data.is_null() && rate == 2 {
            // A local capture failure must not disable remote playback.
            if let Ok(mut frame) = b.worker.frame.lock() {
                frame.microphone_failed = true;
            }
            crate::wake();
            return 0;
        }
        let Ok(mut sink) = b.audio.lock() else {
            return 0;
        };
        if data.is_null() {
            sink.control(rate, channels);
            return 0;
        }
        if size > 4 * 1024 * 1024 {
            return 0;
        }
        // The network buffer is borrowed only during SoundDevice::Play.
        sink.pcm(rate, channels, unsafe {
            std::slice::from_raw_parts(data, size)
        })
    }))
    .unwrap_or(0)
}
// FreeRDP AUDIO_FORMAT in codec/audio.h (3.x). All pointers remain borrowed.
#[repr(C)]
struct AudioDescriptor {
    tag: u16,
    channels: u16,
    rate: u32,
    average: u32,
    alignment: u16,
    bits: u16,
    extra_len: u16,
    extra: *const u8,
}
type Encoded = unsafe extern "C" fn(*mut c_void, *const AudioDescriptor, *const u8, usize) -> u32;
unsafe extern "C" fn encoded(
    ptr: *mut c_void,
    desc: *const AudioDescriptor,
    data: *const u8,
    size: usize,
) -> u32 {
    use ironrdp_rdpsnd::pdu::{AudioFormat, WaveFormat};
    catch_unwind(AssertUnwindSafe(|| {
        #[cfg(feature = "test-desktop")]
        if crate::windows_lab::PCM_ONLY.load(std::sync::atomic::Ordering::Acquire) {
            return 0;
        }
        if desc.is_null() || size > 4 * 1024 * 1024 {
            return 0;
        }
        // SAFETY: FreeRDP owns both the format and its cbSize bytes for this call.
        let f = unsafe { &*desc };
        let format = match f.tag {
            0xa106 => WaveFormat::AAC_MS,
            0x0002 => WaveFormat::ADPCM,
            0x0011 => WaveFormat::DVI_ADPCM,
            _ => return 0,
        };
        if !(1..=2).contains(&f.channels) || !(8000..=48000).contains(&f.rate) || f.extra_len > 4096
        {
            return 0;
        }
        let extra = if f.extra_len == 0 {
            None
        } else if f.extra.is_null() {
            return 0;
        } else {
            Some(unsafe { std::slice::from_raw_parts(f.extra, usize::from(f.extra_len)) }.to_vec())
        };
        let format = AudioFormat {
            format,
            n_channels: f.channels,
            n_samples_per_sec: f.rate,
            n_avg_bytes_per_sec: f.average,
            n_block_align: f.alignment,
            bits_per_sample: f.bits,
            data: extra,
        };
        if data.is_null() {
            return ironrdp_rdpsnd_native::cpal::RdpsndBackend::can_decode(&format).into();
        }
        // SAFETY: the adapter joins the audio worker before returning. The
        // compressed buffer is valid only during PlayEx and cannot escape it.
        let b = unsafe { &*ptr.cast::<Bridge>() };
        if b.worker.stopped() || size == 0 {
            return 0;
        }
        let Ok(mut sink) = b.audio.lock() else {
            return 0;
        };
        sink.wave(&format, unsafe { std::slice::from_raw_parts(data, size) })
    }))
    .unwrap_or(0)
}
type Pace = unsafe extern "C" fn(*mut c_void, u64, u64) -> u32;
unsafe extern "C" fn pace(ptr: *mut c_void, rx: u64, tx: u64) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: v16 borrows the bridge during the synchronous session.
        let b = unsafe { &*ptr.cast::<Bridge>() };
        b.worker.traffic.native(rx, tx)
    }))
    .unwrap_or(0)
}
type Video = unsafe extern "C" fn(*mut c_void, *const crate::video::Totals);
unsafe extern "C" fn video(ptr: *mut c_void, sample: *const crate::video::Totals) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: v16 passes a stack-allocated VideoStats and the session's
        // bridge during this synchronous callback. Copy the counters only.
        let b = unsafe { &*ptr.cast::<Bridge>() };
        if let Ok(mut frame) = b.worker.frame.lock() {
            frame.video.update(unsafe { *sample });
        }
    }));
}
type Stats = unsafe extern "C" fn(*mut c_void, u64, u64, u64, i32);
unsafe extern "C" fn stats(ptr: *mut c_void, _rx: u64, _tx: u64, rtt: u64, gfx: i32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the v16 adapter only calls this during the synchronous session.
        let b = unsafe { &*ptr.cast::<Bridge>() };
        if let Ok(mut frame) = b.worker.frame.lock() {
            frame.rtt = rtt;
            frame.gfx = gfx;
        }
    }));
}
#[repr(C)]
struct LocalOptions {
    size: usize,
    drive: *const c_char,
    printers: i32,
}
#[repr(C)]
struct ConnectionOptions {
    local: LocalOptions,
    socket_once: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
    gateway: *const c_char,
    gateway_port: u32,
    gateway_verify: Verify,
}
#[repr(C)]
struct Options {
    connection: ConnectionOptions,
    screens: *const crate::monitors::Screen,
    count: usize,
}
type Connect = unsafe extern "C" fn(
    *const c_char,
    u32,
    *const c_char,
    *const c_char,
    *const c_char,
    i32,
    u32,
    u32,
    *mut c_void,
    Verify,
    Frame,
    Poll,
    Cursor,
    u32,
    Clipboard,
    Shape,
    i32,
    Stats,
    Audio,
    i32,
    Exchange,
    Pace,
    u32,
    *const Options,
    Video,
    Changed,
    Encoded,
) -> i32;

type Changed = unsafe extern "C" fn(*mut c_void, *mut crate::monitors::Screen, u32) -> u32;
unsafe extern "C" fn changed(
    ptr: *mut c_void,
    out: *mut crate::monitors::Screen,
    capacity: u32,
) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: v16 calls back synchronously while the borrowed bridge is alive.
        let b = unsafe { &*ptr.cast::<Bridge>() };
        let mut watch = b.displays.lock().unwrap();
        let Some(watch) = watch.as_mut() else {
            return 0;
        };
        let Ok(frame) = b.worker.frame.try_lock() else {
            return 0;
        };
        if !frame.all_screens {
            return 0;
        }
        #[cfg(feature = "test-desktop")]
        let simulated = frame.lab_layout.clone();
        #[cfg(not(feature = "test-desktop"))]
        let simulated = None;
        drop(frame);
        let layout = simulated.or_else(|| crate::monitors::Layout::current().ok());
        let Some(layout) = watch.observe(layout) else {
            return 0;
        };
        let count = layout.screens.len();
        if count > capacity as usize || out.is_null() {
            return 0;
        }
        // SAFETY: the adapter supplies room for capacity ZrcScreen values.
        unsafe {
            std::ptr::copy_nonoverlapping(layout.screens.as_ptr(), out, count);
        }
        crate::wake();
        count as u32
    }))
    .unwrap_or(0)
}

struct Bridge<'a> {
    displays: std::sync::Mutex<Option<crate::monitors::Watch>>,
    socket: std::sync::Mutex<Option<std::net::TcpStream>>,
    audio: std::sync::Mutex<crate::audio::Native>,
    worker: &'a Worker,
    input: std::sync::Mutex<tokio::sync::mpsc::Receiver<Input>>,
}
unsafe extern "C" fn socket_once(ptr: *mut c_void) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the v16 adapter requests the socket during its synchronous call.
        let b = unsafe { &*ptr.cast::<Bridge>() };
        let Some(socket) = b.socket.lock().ok().and_then(|mut s| s.take()) else {
            return -1;
        };
        #[cfg(windows)]
        {
            use std::os::windows::io::{AsRawSocket, IntoRawSocket};
            let Ok(fd) = i32::try_from(socket.as_raw_socket()) else {
                return -1;
            };
            let _ = socket.into_raw_socket();
            fd
        }
        #[cfg(unix)]
        {
            use std::os::fd::IntoRawFd;
            socket.into_raw_fd()
        }
    }))
    .unwrap_or(-1)
}
unsafe extern "C" fn verify(ptr: *mut c_void, hash: *const u8) -> i32 {
    verify_peer(ptr, hash, false)
}
unsafe extern "C" fn verify_gateway(ptr: *mut c_void, hash: *const u8) -> i32 {
    verify_peer(ptr, hash, true)
}
fn verify_peer(ptr: *mut c_void, hash: *const u8, gateway: bool) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: check_cert passes a 32-byte digest for the duration of this callback.
        let b = unsafe { &*ptr.cast::<Bridge>() };
        (b.worker.trust)(unsafe { std::slice::from_raw_parts(hash, 32) }, gateway) as i32
    }))
    .unwrap_or(0)
}
unsafe extern "C" fn frame(
    ptr: *mut c_void,
    base: *const u8,
    stride: u32,
    w: u32,
    h: u32,
    x: u32,
    y: u32,
    rw: u32,
    rh: u32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let b = unsafe { &*ptr.cast::<Bridge>() };
        if base.is_null()
            || stride < w.saturating_mul(4)
            || stride > 1024 * 1024
            || b.worker.stopped()
        {
            return 0;
        }
        let mut data = b.worker.frame.lock().unwrap();
        data.patch([w, h], [x, y, rw, rh], |i, line| {
            let offset = (y as usize + i) * stride as usize + x as usize * 4;
            // SAFETY: EndPaint provides a locked GDI surface. patch validates bounds first.
            line.copy_from_slice(unsafe {
                std::slice::from_raw_parts(base.add(offset), line.len())
            })
        })
        .is_ok() as i32
    }))
    .unwrap_or(0)
}
unsafe extern "C" fn cursor(ptr: *mut c_void, hidden: i32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: all callbacks finish before the synchronous session returns.
        let b = unsafe { &*ptr.cast::<Bridge>() };
        b.worker.cursor(if hidden != 0 {
            crate::pointer::Cursor::Hidden
        } else {
            crate::pointer::Cursor::Default
        });
    }));
}
unsafe extern "C" fn shape(ptr: *mut c_void, pixels: *const u8, w: u32, h: u32, x: u32, y: u32) {
    use crate::pointer::{Cursor, MAX_SIDE};
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: v16 owns a contiguous RGBA buffer for the duration of this callback.
        let b = unsafe { &*ptr.cast::<Bridge>() };
        if pixels.is_null() || w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
            b.worker.cursor(Cursor::Default);
            return;
        }
        let rgba = unsafe { std::slice::from_raw_parts(pixels, (w * h * 4) as usize) };
        b.worker.cursor(Cursor::rgba([w, h], [x, y], rgba));
    }));
}
// CLIPRDR initialization and list acknowledgement are shared across formats.
unsafe extern "C" fn clipboard(ptr: *mut c_void, event: i32, _: *mut u8, _: u32) -> u32 {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the adapter joins all channel workers before returning.
        let clip = &unsafe { &*ptr.cast::<Bridge>() }.worker.clip;
        match event {
            0 => clip.reset(),
            1 | 2 => clip.response(event == 1),
            _ => {}
        }
    }));
    0
}

#[repr(C)]
struct ClipPacket {
    format: u32,
    stream: u32,
    index: u32,
    flags: u32,
    low: u32,
    high: u32,
    count: u32,
}
type Exchange = unsafe extern "C" fn(*mut c_void, u32, *mut ClipPacket, *mut u8, u32) -> u32;
unsafe extern "C" fn exchange(
    ptr: *mut c_void,
    event: u32,
    io: *mut ClipPacket,
    buf: *mut u8,
    len: u32,
) -> u32 {
    use crate::paste::{self, Next};
    use ironrdp_cliprdr::pdu::{FileContentsFlags, FileContentsRequest};
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: v16 borrows a ClipPacket on the adapter stack, and all buffers
        // are valid for this synchronous callback only.
        let (clip, p) = unsafe { (&(*ptr.cast::<Bridge>()).worker.clip, &mut *io) };
        let read = |limit: usize| {
            if buf.is_null() {
                None
            } else if len as usize > limit {
                Some(&[][..])
            } else {
                // SAFETY: only input events 2 and 3 borrow len bytes.
                Some(unsafe { std::slice::from_raw_parts(buf.cast_const(), len as usize) })
            }
        };
        let write = |bytes: &[u8]| {
            if !buf.is_null() {
                if bytes.len() > len as usize {
                    return 0;
                }
                // SAFETY: events 4 and 5 supply an exclusive buffer of len bytes.
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len()) }
            }
            bytes.len() as u32
        };
        let next = match event {
            0 => {
                clip.capabilities(p.flags & 4 != 0);
                return 0;
            }
            1 => clip.formats(p.format == 13, p.flags, p.index == 8, p.low, p.high),
            2 => clip.receive(read(paste::MAX_FORMAT), None),
            3 => clip.chunk(p.stream, read(paste::MAX_RANGE as usize)),
            4 => {
                return clip
                    .payload()
                    .and_then(|content| content.data(p.format).map(|v| write(&v)))
                    .unwrap_or(0);
            }
            5 => {
                return clip
                    .read_file(&FileContentsRequest {
                        stream_id: p.stream,
                        index: p.index as i32,
                        flags: FileContentsFlags::from_bits_retain(p.flags),
                        position: u64::from(p.low) | (u64::from(p.high) << 32),
                        requested_size: p.count,
                        data_id: None,
                    })
                    .map_or(0, |v| write(&v));
            }
            _ => return 0,
        };
        match next {
            Next::Done => 0,
            Next::Format(id) => {
                p.format = id;
                1
            }
            Next::File(req) => {
                p.stream = req.stream_id;
                p.index = req.index as u32;
                p.flags = req.flags.bits();
                p.low = req.position as u32;
                p.high = (req.position >> 32) as u32;
                p.count = req.requested_size;
                2
            }
        }
    }))
    .unwrap_or(0)
}
unsafe extern "C" fn poll(ptr: *mut c_void, buf: *mut u16) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let b = unsafe { &*ptr.cast::<Bridge>() };
        if b.worker.stopped() {
            return -1;
        }
        if let Ok(mut frame) = b.worker.frame.try_lock()
            && let Some(hide) = frame.native_transition(std::time::Instant::now())
        {
            // SAFETY: the v16 adapter supplies a three-element buffer on every poll.
            unsafe {
                *buf = u16::from(hide);
            }
            return 5;
        }
        use tokio::sync::mpsc::error::TryRecvError;
        let (kind, fields) = match b.input.lock().unwrap().try_recv() {
            Ok(Input::Key(code, down)) => (1, [code, down as u16, 0]),
            Ok(Input::Mouse(flags, x, y)) => (2, [flags, x, y]),
            Ok(Input::Resize(w, h)) => (3, [w, h, 0]),
            Ok(Input::Refresh) => (6, [0; 3]),
            Ok(Input::OfferClipboard) => {
                if b.worker.clip.advertise() {
                    (4, [b.worker.clip.advertised_kind(), 0, 0])
                } else {
                    return 0;
                }
            }
            Err(TryRecvError::Empty) => return 0,
            Err(TryRecvError::Disconnected) => return -1,
        };
        // SAFETY: zrc_session_v16 allocates three UINT16s on each poll.
        unsafe { std::ptr::copy_nonoverlapping(fields.as_ptr(), buf, 3) }
        kind
    }))
    .unwrap_or(-1)
}

fn adapter() -> Option<PathBuf> {
    #[cfg(all(windows, feature = "test-desktop"))]
    if ironrdp_rdpsnd_native::cpal::diagnostic::enabled() {
        let path = std::env::current_exe()
            .ok()?
            .parent()?
            .join("zrc-audio-lab.dll");
        return path.is_file().then_some(path);
    }
    let file = if cfg!(windows) {
        "zrc-adapter.dll"
    } else if cfg!(target_os = "macos") {
        "zrc-adapter.dylib"
    } else {
        "zrc-adapter.so"
    };
    let path = std::env::var_os("ZRC_ADAPTER")
        .map(PathBuf::from)
        .or_else(|| Some(std::env::current_exe().ok()?.parent()?.join(file)))?;
    path.is_file().then_some(path)
}
pub fn available() -> bool {
    adapter().is_some()
}
fn library() -> Result<&'static libloading::Library> {
    static LIB: OnceLock<libloading::Library> = OnceLock::new();
    let Some(path) = adapter() else {
        bail!("Falta el adaptador de FreeRDP. Instálalo o elige IronRDP.")
    };
    if LIB.get().is_none() {
        // SAFETY: bundled adapter or an explicit path provided by the local launcher.
        let lib = unsafe { libloading::Library::new(path.canonicalize()?) }
            .map_err(|_| anyhow::anyhow!("No se pudieron cargar las bibliotecas de FreeRDP."))?;
        let _ = LIB.set(lib);
    }
    Ok(LIB.get().unwrap())
}
pub(crate) fn update_probe() -> Result<()> {
    // SAFETY: resolve the bundled adapter ABI without opening a connection.
    let _ = unsafe { library()?.get::<Connect>(b"zrc_session_v16\0") }?;
    Ok(())
}
pub fn printers_available() -> bool {
    static SUPPORT: OnceLock<bool> = OnceLock::new();
    *SUPPORT.get_or_init(|| {
        library().is_ok_and(|lib| {
            // SAFETY: the bundled function has no arguments or side effects.
            unsafe {
                lib.get::<unsafe extern "C" fn() -> i32>(b"zrc_printers_available\0")
                    .is_ok_and(|f| f() != 0)
            }
        })
    })
}
pub fn connect(worker: &mut Worker, socket: Option<std::net::TcpStream>) -> Result<()> {
    let lib = library()?;
    // SAFETY: the symbol version identifies the matching ABI in adapter.c.
    let f = unsafe { lib.get::<Connect>(b"zrc_session_v16\0") }
        .map_err(|_| anyhow::anyhow!("Actualiza el adaptador de FreeRDP."))?;
    let drive = worker
        .profile
        .sharing
        .drive
        .as_deref()
        .map(CString::new)
        .transpose()?;
    let gateway = worker.profile.route.gateway();
    let gateway_host = gateway
        .as_ref()
        .map(|(host, _)| CString::new(host.as_str()))
        .transpose()?;
    if gateway.is_some() && worker.secret.is_empty() {
        bail!("{}", crate::tr("Escribe la contraseña para conectar."));
    }
    let layout = worker
        .profile
        .all_screens
        .then(crate::monitors::Layout::current)
        .transpose()
        .map_err(|e| anyhow::anyhow!("{}", crate::tr(e)))?;
    let size = layout.as_ref().map_or(worker.size, |l| l.size());
    let options = Options {
        screens: layout
            .as_ref()
            .map_or(std::ptr::null(), |l| l.screens.as_ptr()),
        count: layout.as_ref().map_or(0, |l| l.screens.len()),
        connection: ConnectionOptions {
            socket_once: if socket.is_some() {
                Some(socket_once)
            } else {
                None
            },
            gateway: gateway_host
                .as_ref()
                .map_or(std::ptr::null(), |host| host.as_ptr()),
            gateway_port: gateway.as_ref().map_or(0, |(_, port)| u32::from(*port)),
            gateway_verify: verify_gateway,
            local: LocalOptions {
                size: size_of::<Options>(),
                drive: drive.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
                printers: worker.profile.sharing.printers.into(),
            },
        },
    };
    let (host, port) = worker.profile.address()?;
    let (domain, user) = worker.profile.account();
    let (host, user, domain) = (
        CString::new(host)?,
        CString::new(user)?,
        CString::new(domain)?,
    );
    ensure!(!worker.secret.contains('\0'), "Contraseña no válida.");
    let mut pass = Zeroizing::new(Vec::with_capacity(worker.secret.len() + 1));
    pass.extend_from_slice(worker.secret.as_bytes());
    pass.push(0);
    let input = std::mem::replace(&mut worker.input, tokio::sync::mpsc::channel(1).1);
    let bridge = Bridge {
        displays: std::sync::Mutex::new(layout.clone().map(crate::monitors::Watch::new)),
        socket: std::sync::Mutex::new(socket),
        audio: Default::default(),
        worker,
        input: std::sync::Mutex::new(input),
    };
    // SAFETY: the adapter owns no Rust object and destroys its context before returning.
    let result = unsafe {
        f(
            host.as_ptr(),
            port.into(),
            user.as_ptr(),
            domain.as_ptr(),
            pass.as_ptr().cast(),
            worker.profile.nla.into(),
            size.0.into(),
            size.1.into(),
            std::ptr::from_ref(&bridge).cast_mut().cast(),
            verify,
            frame,
            poll,
            cursor,
            worker.layout,
            clipboard,
            shape,
            worker.graphics.into(),
            stats,
            audio,
            worker.profile.microphone.into(),
            exchange,
            pace,
            worker.traffic.network() as u32,
            &options,
            video,
            changed,
            encoded,
        )
    };
    worker.input = bridge.input.into_inner().unwrap_or_else(|e| e.into_inner());
    match result {
        -9 => bail!("{}", crate::tr(crate::sharing::UNAVAILABLE)),
        -8 => bail!("{}", crate::tr(crate::sharing::INVALID)),
        -7 if gateway.is_some() && {
            let frame = worker.frame.lock().unwrap();
            frame.size[0] == 0 && frame.retry == 0
        } =>
        {
            bail!("{}", crate::tr(crate::access::GATEWAY_FAILED))
        }
        -7 => Err(crate::session::network_lost()),
        0 => Ok(()),
        -3 => bail!("No se aceptó el certificado o está fuera de vigencia."),
        -4 => {
            bail!("FreeRDP no pudo conectar. Revisa el equipo, el puerto, las credenciales y NLA.")
        }
        -5 => bail!("La sesión de FreeRDP se interrumpió."),
        n if n > 0 => bail!(
            "FreeRDP no pudo conectar (0x{n:08X}). Comprueba el destino, NLA y las credenciales."
        ),
        _ => bail!("No se pudo iniciar FreeRDP."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_audio_advertises_only_decodable_layouts() {
        let mut desc = AudioDescriptor {
            tag: 0x11,
            channels: 1,
            rate: 22050,
            average: 11178,
            alignment: 256,
            bits: 4,
            extra_len: 0,
            extra: std::ptr::null(),
        };
        // SAFETY: format queries borrow the descriptor and need no live session.
        let supported = |d: &AudioDescriptor| unsafe {
            encoded(std::ptr::null_mut(), d, std::ptr::null(), 0) == 1
        };
        assert!(supported(&desc));
        desc.channels = 0;
        assert!(!supported(&desc));
        desc.channels = 1;
        desc.bits = 8;
        assert!(!supported(&desc));
        desc.bits = 4;
        desc.extra_len = 4;
        assert!(!supported(&desc));
        desc.extra_len = 0;
        desc.tag = 2;
        // MS ADPCM without an extension uses the standard coefficient table.
        assert!(supported(&desc));
        let ms = ironrdp_rdpsnd::codec::ms_adpcm_format(1, 22050, 256);
        let extra = ms.data.unwrap();
        desc.extra = extra.as_ptr();
        desc.extra_len = 3;
        assert!(!supported(&desc));
        desc.extra_len = extra.len() as u16;
        assert!(supported(&desc));
        desc.tag = 0xffff;
        assert!(!supported(&desc));
    }
}
