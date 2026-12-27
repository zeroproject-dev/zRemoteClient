//! One CLIPRDR grant across all windows. Advertise local content only on explicit paste.
#[cfg(all(test, feature = "test-desktop"))]
mod check;
mod files;
mod host;
#[cfg(feature = "test-desktop")]
pub mod native_lab;
use crate::{Input, Job, Message, Tab};
use iced::keyboard::{Modifiers, key::Code};
use ironrdp_client::rdp::RdpInputSender;
use ironrdp_cliprdr::{
    backend::{ClipboardMessage, CliprdrBackend, CliprdrBackendFactory},
    pdu::{
        ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
        FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
    },
};
use ironrdp_core::IntoOwned;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Both,
    ToRemote,
    ToHost,
    Off,
}
impl Direction {
    pub const ALL: [Self; 4] = [Self::Both, Self::ToRemote, Self::ToHost, Self::Off];
    pub fn sends(self) -> bool {
        matches!(self, Self::Both | Self::ToRemote)
    }
    pub fn receives(self) -> bool {
        matches!(self, Self::Both | Self::ToHost)
    }
}
impl std::fmt::Display for Direction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Both => crate::tr("Bidireccional"),
            Self::ToRemote => crate::tr("Anfitrión → remoto"),
            Self::ToHost => crate::tr("Remoto → anfitrión"),
            Self::Off => crate::tr("Desactivado"),
        })
    }
}

pub const MAX_BYTES: usize = 1024 * 1024;
const LIFETIME: Duration = Duration::from_secs(15);

#[derive(Clone, Copy)]
struct Shortcut {
    key: u16,
    ctrl: bool,
    shift: bool,
}

pub use host::{Loaded, Retained, publish};
use host::{Media, Payload};
use ironrdp_cliprdr::pdu::{ClipboardFormatName, FileDescriptor};
pub const PNG: u32 = 0xc0fc;
pub const PNG_MIME: u32 = 0xc0fb;
pub const FILES: u32 = 0xc0fe;
pub const DROP_EFFECT: u32 = 0xc0fd;
const NO_FILES: &str = "El servidor no admite archivos";
pub const MAX_FORMAT: usize = host::MAX_IMAGE;
pub const MAX_RANGE: u32 = files::MAX_REQUEST;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Text,
    Png(u32),
    Dib(u32),
    Files(u32),
}
impl Format {
    fn id(self) -> u32 {
        match self {
            Self::Text => 13,
            Self::Png(id) | Self::Dib(id) | Self::Files(id) => id,
        }
    }
    pub fn choose(text: bool, dib: u32, png: u32, files: u32) -> Option<Self> {
        if files != 0 {
            Some(Self::Files(files))
        } else if png != 0 {
            Some(Self::Png(png))
        } else if matches!(dib, 8 | 17) {
            Some(Self::Dib(dib))
        } else {
            text.then_some(Self::Text)
        }
    }
}
#[derive(Debug, Default)]
pub enum Next {
    #[default]
    Done,
    Format(u32),
    File(FileContentsRequest),
}

struct IncomingRequest {
    sent: Instant,
    revoked: bool,
    format: Format,
}
impl IncomingRequest {
    fn new(format: Format) -> Self {
        Self {
            sent: Instant::now(),
            revoked: false,
            format,
        }
    }
}

#[derive(Default)]
struct State {
    access: Option<Direction>,
    request: Option<IncomingRequest>,
    follow_up: Option<Format>,
    alternative_images: [Option<Format>; 2],
    incoming: Option<Zeroizing<String>>,
    media: Option<Media>,
    download: Option<files::Download>,
    stream_id: u32,
    revision: u64,
    files: bool,
    progress: Option<&'static str>,
    completed: Option<Instant>,
    ready: bool,
    remote_copy: bool,
    generation: u64,
    waiting: Option<u64>,
    warning: Option<&'static str>,
    chord: Option<Shortcut>,
    offer: Option<(Instant, Arc<Payload>)>,
    confirmed: bool,
}
#[derive(Clone, Default)]
pub struct Channel(Arc<Mutex<State>>);
impl State {
    fn invalidate_media(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.download = None;
        self.media = None;
        self.completed = None;
        self.progress = None;
    }
    fn allowed(&self, ticket: u64) -> bool {
        self.access.is_some_and(Direction::receives) && self.revision == ticket
    }
    fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.offer = None;
        self.chord = None;
        self.confirmed = false;
        self.remote_copy = false;
        self.warning = None;
        self.incoming = None;
        self.invalidate_media();
        self.follow_up = None;
        self.alternative_images = [None; 2];
        if let Some(request) = &mut self.request {
            request.revoked = true;
        }
        // Keep outstanding, untagged CLIPRDR requests until their replies arrive.
    }
    fn fail(&mut self, msg: &'static str) {
        self.download = None;
        self.warning = Some(msg);
        self.progress = None;
        crate::wake();
    }
    fn request(&mut self, format: Format) -> Next {
        self.request = Some(IncomingRequest::new(format));
        Next::Format(format.id())
    }
    fn advance(&mut self) -> Next {
        let Some(d) = self.download.as_mut() else {
            return Next::Done;
        };
        self.stream_id = self.stream_id.wrapping_add(1);
        match d.next(self.stream_id) {
            Err(e) => self.fail(e),
            Ok(Some(req)) => {
                self.progress = Some("Recibiendo archivos…");
                crate::wake();
                return Next::File(req);
            }
            Ok(None) => {
                self.media = Some(Media::Files(self.download.take().unwrap().finish()));
                crate::wake();
            }
        }
        Next::Done
    }
    fn start(&mut self, files: Vec<FileDescriptor>) -> Next {
        match files::Download::new(files) {
            Ok(d) => {
                self.download = Some(d);
                self.advance()
            }
            Err(e) => {
                self.fail(e);
                Next::Done
            }
        }
    }
    fn payload(&self) -> Option<Arc<Payload>> {
        let (at, data) = self.offer.as_ref()?;
        (self.access.is_some_and(Direction::sends)
            && at.elapsed() < data.lifetime()
            && (self.waiting == Some(self.generation) || self.confirmed))
            .then(|| data.clone())
    }
}
impl Channel {
    pub fn focus(&self, access: Option<Direction>) {
        let mut s = self.0.lock().unwrap();
        if s.access != access {
            s.cancel();
            s.access = access;
        }
    }
    pub fn capabilities(&self, files: bool) {
        self.0.lock().unwrap().files = files;
    }
    pub fn files_enabled(&self) -> bool {
        self.0.lock().unwrap().files
    }
    fn may_read(&self, generation: u64) -> bool {
        let s = self.0.lock().unwrap();
        s.access.is_some_and(Direction::sends) && s.generation == generation && s.chord.is_some()
    }
    pub fn deadline(&self) -> Option<Instant> {
        let s = self.0.lock().unwrap();
        if let Some(d) = &s.download {
            return Some(d.activity + Duration::from_secs(30));
        }
        s.completed.map(|at| at + Duration::from_secs(5))
    }
    pub fn progress(&self) -> Option<&'static str> {
        self.0.lock().unwrap().progress
    }
    pub fn formats(&self, text: bool, dib: u32, classic: bool, png: u32, files: u32) -> Next {
        let format = Format::choose(text, dib, png, files);
        // Some peers advertise DIBV5 but reject requests for it. Retain only
        // explicitly offered image formats, never fall back to text or files.
        let images = [
            (png != 0 && dib == 17).then_some(Format::Dib(17)),
            (classic && (png != 0 || dib == 17)).then_some(Format::Dib(8)),
        ];
        self.announce_with(format, images)
    }
    #[cfg(test)]
    pub fn announce(&self, format: Option<Format>) -> Next {
        self.announce_with(format, [None; 2])
    }
    fn announce_with(&self, mut format: Option<Format>, images: [Option<Format>; 2]) -> Next {
        let mut s = self.0.lock().unwrap();
        if !s.access.is_some_and(Direction::receives) {
            return Next::Done;
        }
        s.incoming = None;
        s.invalidate_media();
        s.warning = None;
        if let Some(Format::Files(_) | Format::Png(_) | Format::Dib(_)) = format {
            // A remote copy supersedes any previous upload, even if its data is still in flight.
            s.cancel();
            s.remote_copy = true;
        }
        if matches!(format, Some(Format::Files(_))) && !s.files {
            s.fail(NO_FILES);
            format = None;
        }
        s.alternative_images = images;
        if let Some(request) = &mut s.request {
            request.revoked = true;
            s.follow_up = format;
            return Next::Done;
        }
        format.map_or(Next::Done, |f| s.request(f))
    }
    pub fn receive(&self, bytes: Option<&[u8]>, files: Option<&[FileDescriptor]>) -> Next {
        let mut s = self.0.lock().unwrap();
        let Some(request) = s.request.take() else {
            return Next::Done;
        };
        if !s.access.is_some_and(Direction::receives) {
            return Next::Done;
        }
        if let Some(next) = s.follow_up.take() {
            return s.request(next);
        }
        if request.revoked || request.sent.elapsed() >= LIFETIME {
            return Next::Done;
        }
        s.warning = None;
        if bytes.is_none()
            && matches!(request.format, Format::Png(_) | Format::Dib(_))
            && let Some(next) = s.alternative_images.iter_mut().find_map(Option::take)
        {
            return s.request(next);
        }
        s.alternative_images = [None; 2];
        let bytes = bytes.unwrap_or_default();
        match request.format {
            Format::Text => {
                if let Some(text) = decode(bytes) {
                    s.remote_copy = true;
                    s.incoming = Some(text);
                    crate::wake();
                } else if !bytes.is_empty() {
                    s.fail("Texto no válido o > 1 MB")
                }
            }
            Format::Files(_) => {
                if let Some(descriptors) = files
                    && descriptors.len() <= files::COUNT
                {
                    return s.start(descriptors.to_vec());
                }
                if !bytes.is_empty()
                    && bytes.len() <= files::MAX_LIST
                    && let Ok(mut list) = FormatDataResponse::new_data(bytes).to_file_list()
                {
                    for file in &mut list.files {
                        if let Some((dir, name)) = file.name.rsplit_once(['/', '\\']) {
                            file.relative_path = Some(dir.to_owned());
                            file.name = name.to_owned();
                        }
                    }
                    return s.start(list.files);
                }
                s.fail("Lista de archivos no válida");
            }
            format => {
                if bytes.is_empty() || bytes.len() > host::MAX_IMAGE {
                    s.fail(host::BAD_IMAGE)
                } else {
                    s.media = Some(Media::Image(format, bytes.to_vec()));
                    s.progress = Some("Recibiendo imagen…");
                    crate::wake();
                }
            }
        }
        Next::Done
    }
    pub fn chunk(&self, id: u32, data: Option<&[u8]>) -> Next {
        let mut s = self.0.lock().unwrap();
        if !s.access.is_some_and(Direction::receives) {
            return Next::Done;
        }
        let Some(download) = s.download.as_mut().filter(|d| d.matches(id)) else {
            return Next::Done;
        };
        if download.activity.elapsed() >= Duration::from_secs(30) {
            s.fail("Transferencia incompleta");
            return Next::Done;
        }
        if let Err(e) = download.accept(data) {
            s.fail(e);
            return Next::Done;
        }
        s.advance()
    }
    pub fn read_file(&self, req: &FileContentsRequest) -> Option<Vec<u8>> {
        let payload = self.payload()?;
        let Payload::Files(files) = &*payload else {
            return None;
        };
        let bytes = files.read(req)?;
        self.payload().filter(|p| Arc::ptr_eq(&payload, p))?;
        Some(bytes)
    }
    pub fn take_media(&self) -> Option<(u64, Media)> {
        let mut s = self.0.lock().unwrap();
        if s.completed
            .is_some_and(|at| at.elapsed() >= Duration::from_secs(5))
        {
            s.completed = None;
            s.progress = None;
        }
        if s.download
            .as_ref()
            .is_some_and(|d| d.activity.elapsed() >= Duration::from_secs(30))
        {
            s.fail("Transferencia incompleta");
        }
        Some((s.revision, s.media.take()?))
    }
    #[cfg(test)]
    pub fn remote_offer(&self, unicode: bool) -> bool {
        matches!(
            self.announce(unicode.then_some(Format::Text)),
            Next::Format(_)
        )
    }
    #[cfg(test)]
    pub fn received(&self, data: Option<&[u8]>) -> bool {
        matches!(self.receive(data, None), Next::Format(_))
    }

    pub fn take_incoming(&self) -> Option<Zeroizing<String>> {
        let mut s = self.0.lock().unwrap();
        s.incoming.take()
    }

    #[cfg(any(test, feature = "test-desktop"))]
    pub fn generation(&self) -> u64 {
        self.0.lock().unwrap().generation
    }
    pub fn warning(&self) -> Option<&'static str> {
        self.0.lock().unwrap().warning
    }
    pub fn ready(&self) -> bool {
        self.0.lock().unwrap().ready
    }
    pub fn reset(&self) {
        let mut s = self.0.lock().unwrap();
        *s = State {
            access: s.access,
            revision: s.revision.wrapping_add(1),
            stream_id: s.stream_id,
            generation: s.generation.wrapping_add(1),
            ..State::default()
        };
    }
    pub fn cancel(&self) {
        self.0.lock().unwrap().cancel();
    }
    pub fn response(&self, ok: bool) {
        let mut s = self.0.lock().unwrap();
        if let Some(generation) = s.waiting.take() {
            if generation != s.generation {
                return;
            }
            if ok && s.offer.is_some() {
                s.confirmed = true;
            } else {
                s.offer = None;
                s.chord = None;
                s.warning = Some("Pegado rechazado");
            }
        } else {
            s.ready = ok;
        }
        crate::wake();
    }
    pub fn advertise(&self) -> bool {
        let mut s = self.0.lock().unwrap();
        if !s.access.is_some_and(Direction::sends)
            || s.waiting.is_some()
            || s.chord.is_none()
            || s.offer.is_none()
        {
            return false;
        }
        s.waiting = Some(s.generation);
        true
    }
    #[cfg(feature = "test-desktop")]
    pub fn lab_media(&self) -> (bool, bool) {
        match self.take_media() {
            Some((_, Media::Image(fmt, data))) => {
                let ok = host::image_data(fmt, &data).is_ok_and(|img| {
                    img.width == 32 && img.height == 20 && img.bytes[..3] == [27, 93, 145]
                });
                (ok, false)
            }
            Some((_, Media::Files(files))) => {
                println!(
                    "Staged roots={} first_bytes={:?}",
                    files.paths.len(),
                    files
                        .paths
                        .first()
                        .and_then(|p| std::fs::metadata(p).ok())
                        .map(|m| m.len())
                );
                let ok = files.paths.len() == 1
                    && files.paths[0]
                        .file_name()
                        .is_some_and(|n| n == "zrc-response.txt")
                    && std::fs::read(&files.paths[0]).is_ok_and(|v| v == b"zrc-reply-2026");
                (false, ok)
            }
            None => (false, false),
        }
    }
    #[cfg(feature = "test-desktop")]
    pub fn lab_offer(&self, text: &str, stage: u8, path: &std::path::Path) -> bool {
        let mut s = self.0.lock().unwrap();
        if !s.ready || s.waiting.is_some() || s.access != Some(Direction::Both) {
            return false;
        }
        s.cancel();
        s.chord = Some(Shortcut {
            key: 47,
            ctrl: true,
            shift: false,
        });
        let payload = match stage {
            0 => Payload::Text(encode(text).unwrap()),
            1 => host::image_offer(arboard::ImageData {
                width: 32,
                height: 20,
                bytes: std::borrow::Cow::Owned([145, 93, 27, 255].repeat(32 * 20)),
            })
            .unwrap(),
            _ => Payload::Files(files::Upload::from_paths(&[path.to_path_buf()]).unwrap()),
        };
        s.offer = Some((Instant::now(), Arc::new(payload)));
        true
    }
    pub fn payload(&self) -> Option<Arc<Payload>> {
        self.0.lock().unwrap().payload()
    }
    pub fn advertised_kind(&self) -> u16 {
        match self.payload().as_deref() {
            Some(Payload::Text(_)) => 1,
            Some(Payload::Image { .. }) => 2,
            Some(Payload::Files(_)) => 3,
            None => 0,
        }
    }
    #[cfg(test)]
    pub fn data(&self) -> Option<Zeroizing<Vec<u8>>> {
        Some(Zeroizing::new(self.payload()?.data(13)?.into_owned()))
    }
    pub fn expire(&self, generation: u64) {
        let mut s = self.0.lock().unwrap();
        if s.waiting == Some(generation) {
            s.waiting = None;
            s.ready = false;
            if s.generation == generation {
                s.warning = Some("Pegado sin respuesta");
            }
        }
        if s.generation == generation {
            s.offer = None;
            s.chord = None;
            s.confirmed = false;
        }
    }
}

// CF_UNICODETEXT is NUL-terminated UTF-16LE with Windows line endings.
fn encode(text: &str) -> Option<Zeroizing<Vec<u8>>> {
    if text.is_empty() || text.len() > MAX_BYTES || text.contains('\0') {
        return None;
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity((text.len() * 4 + 2).min(MAX_BYTES)));
    let mut prev = 0u16;
    for unit in text.encode_utf16() {
        if unit == 10 && prev != 13 {
            bytes.extend_from_slice(&[13, 0]);
        }
        bytes.extend_from_slice(&unit.to_le_bytes());
        if bytes.len() > MAX_BYTES - 2 {
            return None;
        }
        prev = unit;
    }
    bytes.extend_from_slice(&[0, 0]);
    Some(bytes)
}

fn decode(bytes: &[u8]) -> Option<Zeroizing<String>> {
    if bytes.len() > MAX_BYTES || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut text = Zeroizing::new(String::new());
    let mut ended = false;
    for ch in char::decode_utf16(
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes),
    ) {
        match ch.ok()? {
            '\0' => ended = true,
            _ if ended => return None,
            ch => text.push(ch),
        }
    }
    if text.is_empty() {
        return None;
    }
    #[cfg(not(windows))]
    if text.contains("\r\n") {
        return Some(Zeroizing::new(text.replace("\r\n", "\n")));
    }
    Some(text)
}

impl crate::App {
    // The root arbitrates ALL sessions, including independently hosted tabs.
    // Revoke the previous grant first. During ambiguous focus transitions
    // neither window can use the host clipboard.
    pub fn sync_clipboard(&mut self) {
        let selected = {
            let mut windows = std::iter::once(&*self)
                .chain(self.windows.values())
                .filter(|w| w.focused);
            windows
                .next()
                .filter(|w| windows.next().is_none() && !w.minimized && w.desktop_focused())
                .and_then(|w| w.active())
                .filter(|t| t.profile.clipboard != Direction::Off)
                .map(|t| (t.id, t.profile.clipboard))
        };
        if self
            .clipboard_owner
            .as_ref()
            .map(|(id, mode, _)| (*id, *mode))
            == selected
        {
            return;
        }
        if let Some((_, _, old)) = self.clipboard_owner.take() {
            old.focus(None);
        }
        if let Some((id, mode)) = selected {
            let channel = self
                .all_tabs()
                .find(|t| t.id == id)
                .unwrap()
                .link
                .clip
                .clone();
            channel.focus(Some(mode));
            self.clipboard_owner = Some((id, mode, channel));
        }
    }
}

impl Tab {
    pub fn paste_key(&self, key: Code, mods: Modifiers, repeat: bool) -> Option<Job> {
        if mods.alt() || (mods.logo() && !cfg!(target_os = "macos")) {
            return None;
        }
        let ctrl = mods.control() || (cfg!(target_os = "macos") && mods.command());
        if ctrl && matches!(key, Code::KeyC | Code::KeyX | Code::Insert) {
            self.link.clip.cancel();
            self.link.clip.0.lock().unwrap().remote_copy = true;
            return None;
        }
        let chord = match key {
            Code::KeyV if ctrl => Shortcut {
                key: 47,
                ctrl: true,
                shift: mods.shift(),
            },
            Code::Insert if mods.shift() && !ctrl => Shortcut {
                key: 0x152,
                ctrl: false,
                shift: true,
            },
            _ => return None,
        };
        let mut s = self.link.clip.0.lock().unwrap();
        if !s.access.is_some_and(Direction::sends) || !s.ready || s.remote_copy {
            return None;
        }
        if repeat || s.waiting.is_some() || s.chord.is_some() {
            return Some(Job::none());
        }
        let id = self.id;
        s.cancel();
        let generation = s.generation;
        s.warning = None;
        s.chord = Some(chord);
        s.offer = None;
        s.confirmed = false;
        Some(Job::perform(
            host::read(self.link.clip.clone(), generation),
            move |result| Message::PasteLoaded(id, generation, result),
        ))
    }
    pub fn paste_loaded(&self, generation: u64, result: Loaded) -> Job {
        if !self.link.clip.may_read(generation) {
            return Job::none();
        }
        match result {
            Ok(None) => {
                let id = self.id;
                iced::clipboard::read()
                    .map(move |text| Message::PasteRead(id, generation, text.map(Zeroizing::new)))
            }
            Ok(Some(payload)) => self.send_payload(generation, payload),
            Err(msg) => {
                let mut s = self.link.clip.0.lock().unwrap();
                s.chord = None;
                s.fail(msg);
                Job::none()
            }
        }
    }
    pub fn paste_read(&self, generation: u64, text: Option<&str>) -> Job {
        let mut s = self.link.clip.0.lock().unwrap();
        if s.generation != generation || s.chord.is_none() {
            return Job::none();
        }
        let Some(text) = text.filter(|v| !v.is_empty()) else {
            // With no local text, retain native paste semantics on the guest.
            let chord = s.chord.take().unwrap();
            drop(s);
            self.send_paste(chord);
            return Job::none();
        };
        let Some(bytes) = encode(text) else {
            s.warning = Some("Texto no válido o > 1 MB");
            s.chord = None;
            return Job::none();
        };
        drop(s);
        self.send_payload(generation, Arc::new(Payload::Text(bytes)))
    }
    fn send_payload(&self, generation: u64, payload: Arc<Payload>) -> Job {
        let mut s = self.link.clip.0.lock().unwrap();
        if s.generation != generation || s.chord.is_none() {
            return Job::none();
        }
        let lifetime = payload.lifetime();
        s.offer = Some((Instant::now(), payload));
        drop(s);
        self.link.send(Input::OfferClipboard);
        let id = self.id;
        Job::perform(
            async move { tokio::time::sleep(lifetime).await },
            move |_| Message::ExpirePaste(id, generation),
        )
    }

    pub fn finish_paste(&self) {
        let mut s = self.link.clip.0.lock().unwrap();
        if s.confirmed
            && let Some(chord) = s.chord.take()
            && s.offer
                .as_ref()
                .is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(3))
        {
            drop(s);
            self.send_paste(chord);
        }
    }

    fn send_paste(&self, chord: Shortcut) {
        // The user may already have released Ctrl or Shift while CLIPRDR negotiated.
        let ctrl = chord.ctrl && !self.keys.values().any(|&v| matches!(v, 29 | 0x11d));
        let shift = chord.shift && !self.keys.values().any(|&v| matches!(v, 42 | 54));
        let send = |key, down| self.link.send(Input::Key(key, down));
        if ctrl {
            send(29, true);
        }
        if shift {
            send(42, true);
        }
        send(chord.key, true);
        send(chord.key, false);
        if shift {
            send(42, false);
        }
        if ctrl {
            send(29, false);
        }
    }
}

pub struct Iron(pub Channel, pub RdpInputSender);
impl std::fmt::Debug for Iron {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Session clipboard")
    }
}
ironrdp_core::impl_as_any!(Iron);
impl CliprdrBackendFactory for Iron {
    fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
        self.0.reset();
        Box::new(Self(self.0.clone(), self.1.clone()))
    }
}
pub fn offer(clip: &Channel, input: &RdpInputSender) {
    if !clip.advertise() {
        return;
    }
    let Some(payload) = clip.payload() else {
        clip.response(false);
        return;
    };
    let message = match &*payload {
        Payload::Text(_) => ClipboardMessage::SendInitiateCopy(vec![ClipboardFormat::new(
            ClipboardFormatId::CF_UNICODETEXT,
        )]),
        Payload::Image { .. } => ClipboardMessage::SendInitiateCopy(vec![
            ClipboardFormat::new(ClipboardFormatId(PNG))
                .with_name(ClipboardFormatName::new_static("PNG")),
            ClipboardFormat::new(ClipboardFormatId(PNG_MIME))
                .with_name(ClipboardFormatName::new_static("image/png")),
            ClipboardFormat::new(ClipboardFormatId::CF_DIB),
        ]),
        Payload::Files(up) => ClipboardMessage::SendInitiateFileCopy(up.list.files.clone()),
    };
    if input.send_clipboard(message).is_err() {
        clip.response(false)
    }
}
impl Iron {
    fn next(&self, next: Next) {
        let message = match next {
            Next::Done => return,
            Next::Format(id) => ClipboardMessage::SendInitiatePaste(ClipboardFormatId(id)),
            Next::File(req) => ClipboardMessage::SendFileContentsRequest(req),
        };
        if self.1.send_clipboard(message).is_err() {
            self.0.reset()
        }
    }
}
impl CliprdrBackend for Iron {
    fn temporary_directory(&self) -> &str {
        ""
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED
            | ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES
    }
    fn on_process_negotiated_capabilities(&mut self, flags: ClipboardGeneralCapabilityFlags) {
        self.0
            .capabilities(flags.contains(ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED));
    }
    fn on_ready(&mut self) {}
    fn on_request_format_list(&mut self) {
        let _ = self
            .1
            .send_clipboard(ClipboardMessage::SendInitiateCopy(Vec::new()));
    }
    fn on_format_list_response(&mut self, ok: bool) {
        self.0.response(ok)
    }
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        let (mut text, mut dib, mut png, mut files) = (false, 0, 0, 0);
        let mut classic = false;
        for f in formats {
            let id = f.id().value();
            match id {
                13 => text = true,
                8 | 17 => {
                    classic |= id == 8;
                    dib = dib.max(id);
                }
                _ => match f.name().map(|n| n.value()) {
                    Some("PNG" | "image/png") => png = id,
                    Some("FileGroupDescriptorW") => files = id,
                    _ => {}
                },
            }
        }
        self.next(self.0.formats(text, dib, classic, png, files))
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        let response = self
            .0
            .payload()
            .and_then(|p| {
                p.data(request.format.value())
                    .map(|bytes| FormatDataResponse::new_data(bytes).into_owned())
            })
            .unwrap_or_else(|| FormatDataResponse::new_error().into_owned());
        let _ = self
            .1
            .send_clipboard(ClipboardMessage::SendFormatData(response));
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        self.next(
            self.0
                .receive((!response.is_error()).then(|| response.data()), None),
        );
    }
    fn on_remote_file_list(&mut self, files: &[FileDescriptor], _: Option<u32>) {
        self.next(self.0.receive(None, Some(files)));
    }
    fn on_file_contents_request(&mut self, r: FileContentsRequest) {
        let reply = match self.0.read_file(&r) {
            Some(data) => FileContentsResponse::new_data_response(r.stream_id, data),
            None => FileContentsResponse::new_error(r.stream_id),
        };
        let _ = self
            .1
            .send_clipboard(ClipboardMessage::SendFileContentsResponse(reply));
    }
    fn on_file_contents_response(&mut self, r: FileContentsResponse<'_>) {
        self.next(
            self.0
                .chunk(r.stream_id(), (!r.is_error()).then(|| r.data())),
        );
    }
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_text_is_bounded_and_validated() {
        let bytes = encode("áé 🖥\n東京").unwrap();
        let text = decode(&bytes).unwrap();
        assert_eq!(text.replace("\r\n", "\n"), "áé 🖥\n東京");
        assert!(decode(&[1]).is_none());
        assert!(decode(&[0, 0]).is_none());
        assert!(decode(&[1, 0xd8, 0, 0]).is_none());
        assert!(decode(&[65, 0, 0, 0, 66, 0]).is_none());
        assert!(decode(&vec![1; MAX_BYTES + 2]).is_none());
    }

    #[test]
    fn newest_copy_wins_without_overlapping_requests() {
        let channel = Channel::default();
        let old = encode("old").unwrap();
        let new = encode("new").unwrap();
        channel.focus(Some(Direction::Both));
        assert!(!channel.remote_offer(false));
        assert!(channel.remote_offer(true));
        assert!(!channel.remote_offer(true));
        assert!(channel.received(Some(&old)));
        assert!(channel.take_incoming().is_none());
        assert!(!channel.received(Some(&new)));
        assert_eq!(&**channel.take_incoming().unwrap(), "new");
        assert!(channel.take_incoming().is_none());
        assert!(!channel.received(Some(&old)));
        assert!(channel.take_incoming().is_none());
        assert!(channel.remote_offer(true));
        assert!(!channel.remote_offer(false));
        assert!(!channel.received(Some(&old)));
        assert!(channel.take_incoming().is_none());
    }

    #[test]
    fn pending_copy_is_revoked_on_focus_loss_even_after_refocus() {
        let channel = Channel::default();
        let bytes = encode("discard").unwrap();
        channel.focus(Some(Direction::ToHost));
        assert!(channel.remote_offer(true));
        channel.focus(None);
        assert!(!channel.remote_offer(true));
        channel.focus(Some(Direction::ToHost));
        assert!(!channel.received(Some(&bytes)));
        assert!(channel.take_incoming().is_none());
        assert!(channel.remote_offer(true));
        channel.received(Some(&bytes));
        channel.focus(None);
        assert!(channel.take_incoming().is_none());
    }

    #[test]
    fn expired_and_unsolicited_text_does_not_reach_host() {
        let channel = Channel::default();
        channel.focus(Some(Direction::Both));
        let bytes = encode("late").unwrap();
        assert!(!channel.received(Some(&bytes)));
        assert!(channel.take_incoming().is_none());
        assert!(channel.remote_offer(true));
        channel.0.lock().unwrap().request.as_mut().unwrap().sent -= LIFETIME;
        channel.received(Some(&bytes));
        assert!(channel.take_incoming().is_none());
        assert!(channel.remote_offer(true));
        channel.received(None);
        assert!(channel.take_incoming().is_none());
    }
}
