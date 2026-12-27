//! End-to-end CLIPRDR tests with a private TLS server and memory clipboard.
use super::*;
use crate::{
    exercise::fixture,
    native,
    session::{self, Engine, Profile},
};
use ironrdp_server::{CliprdrServerFactory, ServerEvent, ServerEventSender};
use std::fs;
use tokio::sync::mpsc::UnboundedSender;

#[derive(Clone, Default)]
struct Guest {
    channel: Channel,
    tx: Arc<Mutex<Option<UnboundedSender<ServerEvent>>>>,
}
impl std::fmt::Debug for Guest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("loopback")
    }
}
impl Guest {
    fn send(&self, msg: ClipboardMessage) {
        self.tx
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .send(ServerEvent::Clipboard(msg))
            .unwrap();
    }
    fn next(&self, next: Next) {
        match next {
            Next::Done => {}
            Next::File(r) => self.send(ClipboardMessage::SendFileContentsRequest(r)),
            Next::Format(id) => {
                self.send(ClipboardMessage::SendInitiatePaste(ClipboardFormatId(id)))
            }
        }
    }
    fn expose(&self, data: Payload) {
        let data = Arc::new(data);
        set(&self.channel, data.clone());
        assert!(self.channel.advertise());
        match &*data {
            Payload::Files(list) => self.send(ClipboardMessage::SendInitiateFileCopy(
                list.list.files.clone(),
            )),
            Payload::Image { .. } => self.send(ClipboardMessage::SendInitiateCopy(vec![
                ClipboardFormat::new(ClipboardFormatId(0xc784))
                    .with_name(ClipboardFormatName::new_static("PNG")),
            ])),
            _ => unreachable!(),
        }
    }
}
ironrdp_core::impl_as_any!(Guest);
impl CliprdrServerFactory for Guest {}
impl ServerEventSender for Guest {
    fn set_sender(&mut self, s: UnboundedSender<ServerEvent>) {
        *self.tx.lock().unwrap() = Some(s);
    }
}
impl CliprdrBackendFactory for Guest {
    fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
        Box::new(self.clone())
    }
}
impl CliprdrBackend for Guest {
    fn temporary_directory(&self) -> &str {
        ""
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED
    }
    fn on_process_negotiated_capabilities(&mut self, flags: ClipboardGeneralCapabilityFlags) {
        self.channel
            .capabilities(flags.contains(ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED))
    }
    fn on_ready(&mut self) {}
    fn on_request_format_list(&mut self) {}
    fn on_format_list_response(&mut self, ok: bool) {
        self.channel.response(ok)
    }
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        for f in formats {
            let format = match f.name().map(|n| n.value()) {
                Some("FileGroupDescriptorW") => Format::Files(f.id().value()),
                _ if f.id().value() == 8 => Format::Dib(8),
                _ => continue,
            };
            self.next(self.channel.announce(Some(format)));
            return;
        }
    }
    fn on_format_data_request(&mut self, r: FormatDataRequest) {
        assert_eq!(r.format.value(), 0xc784);
        let p = self.channel.payload().unwrap();
        self.send(ClipboardMessage::SendFormatData(
            FormatDataResponse::new_data(p.data(PNG).unwrap().into_owned()),
        ));
    }
    fn on_format_data_response(&mut self, r: FormatDataResponse<'_>) {
        self.next(
            self.channel
                .receive((!r.is_error()).then(|| r.data()), None),
        );
    }
    fn on_remote_file_list(&mut self, files: &[FileDescriptor], _: Option<u32>) {
        self.next(self.channel.receive(None, Some(files)))
    }
    fn on_file_contents_request(&mut self, r: FileContentsRequest) {
        let data = self.channel.read_file(&r).unwrap();
        self.send(ClipboardMessage::SendFileContentsResponse(
            FileContentsResponse::new_data_response(r.stream_id, data),
        ));
    }
    fn on_file_contents_response(&mut self, r: FileContentsResponse<'_>) {
        self.next(
            self.channel
                .chunk(r.stream_id(), (!r.is_error()).then(|| r.data())),
        );
    }
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}
fn set(clip: &Channel, data: Arc<Payload>) {
    let mut s = clip.0.lock().unwrap();
    s.cancel();
    s.chord = Some(Shortcut {
        key: 47,
        ctrl: true,
        shift: false,
    });
    s.offer = Some((Instant::now(), data));
}
async fn wait_for<T>(
    name: &str,
    link: &session::Link,
    guest: &Guest,
    check: impl Fn() -> Option<T>,
) -> T {
    for _ in 0..800 {
        if let Some(result) = check() {
            return result;
        }
        if let Ok(session::Notice::End(e)) = link.notices.try_recv() {
            panic!("{name}: {e}")
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "{name}: client={:?} server={:?}",
        link.clip.warning(),
        guest.channel.warning()
    )
}
async fn probe(engine: Engine) {
    let guest = Guest::default();
    guest.channel.focus(Some(Direction::Both));
    let (addr, pin, server) =
        fixture::start_with_clipboard(4, true, Default::default(), Some(Box::new(guest.clone())))
            .await
            .unwrap();
    let link = session::start(
        Profile {
            engine,
            server: addr.to_string(),
            ..Default::default()
        },
        Zeroizing::default(),
        (800, 600),
        Some(pin),
    );
    link.clip.focus(Some(Direction::Both));
    wait_for("ready", &link, &guest, || link.clip.ready().then_some(())).await;
    assert!(
        link.clip.files_enabled() && guest.channel.files_enabled(),
        "{engine}: client={} server={}",
        link.clip.files_enabled(),
        guest.channel.files_enabled()
    );
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("Música 漢字");
    fs::create_dir_all(dir.join("vacía")).unwrap();
    let bytes: Vec<u8> = (0..files::BLOCK * 2 + 129)
        .map(|v| (v % 251) as u8)
        .collect();
    fs::write(dir.join("sample.bin"), &bytes).unwrap();
    fs::write(dir.join("empty"), []).unwrap();
    let pixels = [8u8, 50, 200, 255, 110, 1, 255, 255];
    for remote in [false, true] {
        for files in [false, true] {
            let payload = if files {
                Payload::Files(files::Upload::from_paths(std::slice::from_ref(&dir)).unwrap())
            } else {
                host::image_offer(arboard::ImageData {
                    width: 2,
                    height: 1,
                    bytes: std::borrow::Cow::Borrowed(&pixels),
                })
                .unwrap()
            };
            eprintln!("{engine} remote_to_host={remote}, files={files}");
            let receiver = if remote {
                guest.expose(payload);
                &link.clip
            } else {
                set(&link.clip, Arc::new(payload));
                link.send(Input::OfferClipboard);
                &guest.channel
            };
            let (_, media) = wait_for("media", &link, &guest, || receiver.take_media()).await;
            match media {
                Media::Files(staged) if files => {
                    assert_eq!(staged.paths.len(), 1);
                    let root = &staged.paths[0];
                    assert_eq!(root.file_name(), dir.file_name());
                    assert!(root.join("vacía").is_dir());
                    assert_eq!(fs::read(root.join("sample.bin")).unwrap(), bytes);
                    assert!(fs::read(root.join("empty")).unwrap().is_empty());
                }
                Media::Image(fmt, data) if !files => {
                    assert_eq!(
                        host::image_data(fmt, &data).unwrap().bytes.as_ref(),
                        &pixels
                    );
                }
                _ => panic!("wrong media type"),
            }
        }
    }
    drop(link);
    server.abort();
}
#[test]
fn isolated_clipboard_media() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(tokio::task::LocalSet::new().run_until(async {
            for engine in [Engine::IronRDP, Engine::FreeRDP] {
                if engine != Engine::FreeRDP || native::available() {
                    probe(engine).await
                }
            }
        }));
}

#[test]
fn isolated_host_publication() {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let clip = Channel::default();
            clip.focus(Some(Direction::Both));
            clip.capabilities(true);
            let retained = Retained::default();
            let pixels = [0, 210, 125, 255, 91, 51, 65, 255];
            let Payload::Image { png, .. } = host::image_offer(arboard::ImageData {
                width: 2,
                height: 1,
                bytes: std::borrow::Cow::Borrowed(&pixels),
            })
            .unwrap() else {
                unreachable!()
            };
            for files in [false, true] {
                let media = if files {
                    let mut d = files::Download::new(vec![
                        FileDescriptor::new("árbol.bin").with_file_size(3),
                    ])
                    .unwrap();
                    assert!(d.next(1).unwrap().is_some());
                    d.accept(Some(b"xyz")).unwrap();
                    assert!(d.next(2).unwrap().is_none());
                    Media::Files(d.finish())
                } else {
                    Media::Image(Format::Png(PNG), png.clone())
                };
                let ticket = clip.0.lock().unwrap().revision;
                host::publish(clip.clone(), ticket, media, retained.clone()).await;
                assert_eq!(
                    clip.progress(),
                    Some("Listo para pegar"),
                    "{:?}",
                    clip.warning()
                );
                clip.cancel();
                clip.0.lock().unwrap().chord = Some(Shortcut {
                    key: 47,
                    ctrl: true,
                    shift: false,
                });
                // A delayed publication cannot replace the current content after refocus.
                host::publish(
                    clip.clone(),
                    ticket,
                    Media::Image(Format::Png(PNG), png.clone()),
                    retained.clone(),
                )
                .await;
                assert_eq!(clip.progress(), None);
                let data = host::read(clip.clone(), clip.generation())
                    .await
                    .unwrap()
                    .unwrap();
                match &*data {
                    Payload::Files(up) if files => {
                        assert_eq!(up.list.files[0].name, "árbol.bin");
                        assert_eq!(
                            up.read(&FileContentsRequest {
                                stream_id: 4,
                                index: 0,
                                position: 0,
                                requested_size: 3,
                                flags: ironrdp_cliprdr::pdu::FileContentsFlags::RANGE,
                                data_id: None
                            })
                            .unwrap(),
                            b"xyz"
                        );
                    }
                    Payload::Image { png, .. } if !files => assert_eq!(
                        host::image_data(Format::Png(PNG), png)
                            .unwrap()
                            .bytes
                            .as_ref(),
                        &pixels
                    ),
                    _ => panic!("unexpected clipboard format"),
                }
            }
        });
}

#[test]
fn focus_loss_stops_serving_handles_and_direction_blocks_inbound_files() {
    use ironrdp_cliprdr::pdu::FileContentsFlags;
    let clip = Channel::default();
    clip.focus(Some(Direction::Both));
    assert!(matches!(
        clip.announce(Some(Format::Files(FILES))),
        Next::Done
    ));
    assert_eq!(clip.warning(), Some(NO_FILES));
    assert!(clip.remote_offer(true));
    clip.received(Some(&encode("still text").unwrap()));
    assert_eq!(clip.take_incoming().unwrap().as_str(), "still text");
    clip.capabilities(true);
    clip.focus(Some(Direction::ToRemote));
    assert!(matches!(
        clip.announce(Some(Format::Files(FILES))),
        Next::Done
    ));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selected.txt");
    fs::write(&path, b"123").unwrap();
    let up = files::Upload::from_paths(&[path]).unwrap();
    set(&clip, Arc::new(Payload::Files(up)));
    assert!(clip.advertise());
    clip.response(true);
    let mut req = FileContentsRequest {
        stream_id: 1,
        index: 0,
        flags: FileContentsFlags::SIZE,
        position: 0,
        requested_size: 8,
        data_id: None,
    };
    assert_eq!(clip.read_file(&req).unwrap(), 3u64.to_le_bytes());
    req.flags = FileContentsFlags::RANGE;
    req.position = 1;
    assert_eq!(clip.read_file(&req).unwrap(), b"23");
    req.index = 1;
    assert!(clip.read_file(&req).is_none());
    req.index = 0;
    clip.focus(None);
    clip.focus(Some(Direction::Both));
    assert!(clip.read_file(&req).is_none());
    assert!(clip.payload().is_none());
}

#[test]
fn png_keeps_alpha_and_legacy_dib_preserves_row_order_and_padding() {
    let pixels = [2, 3, 4, 0, 16, 128, 255, 255];
    let Payload::Image { png, dib } = host::image_offer(arboard::ImageData {
        width: 1,
        height: 2,
        bytes: std::borrow::Cow::Borrowed(&pixels),
    })
    .unwrap() else {
        unreachable!()
    };
    assert_eq!(
        host::image_data(Format::Png(PNG), &png)
            .unwrap()
            .bytes
            .as_ref(),
        pixels
    );
    assert_eq!(
        host::image_data(Format::Dib(8), &dib)
            .unwrap()
            .bytes
            .as_ref(),
        [255, 255, 255, 255, 16, 128, 255, 255]
    );
    let raster = u32::from_le_bytes(dib[20..24].try_into().unwrap()) as usize;
    assert_eq!(raster, 8);
    assert!(dib[40 + raster..].iter().all(|b| *b == 0));
    assert_eq!(
        host::image_data(Format::Dib(8), &dib[..dib.len() - 14])
            .unwrap()
            .bytes
            .as_ref(),
        [255, 255, 255, 255, 16, 128, 255, 255]
    );
    assert!(host::image_data(Format::Dib(17), &dib[..22]).is_err());
    assert!(host::image_data(Format::Png(PNG), &png[..8]).is_err());
    assert!(
        host::image_offer(arboard::ImageData {
            width: usize::MAX,
            height: 10,
            bytes: std::borrow::Cow::Borrowed(&[])
        })
        .is_err()
    );
}

#[test]
fn rejected_image_formats_retry_only_advertised_formats_while_focused() {
    let clip = Channel::default();
    clip.focus(Some(Direction::Both));
    assert!(matches!(
        clip.formats(true, 17, true, PNG, 0),
        Next::Format(PNG)
    ));
    assert!(matches!(clip.receive(None, None), Next::Format(17)));
    assert!(matches!(clip.receive(None, None), Next::Format(8)));
    assert!(matches!(clip.receive(None, None), Next::Done));
    assert_eq!(clip.warning(), Some(host::BAD_IMAGE));
    assert!(matches!(
        clip.formats(false, 17, false, 0, 0),
        Next::Format(17)
    ));
    assert!(matches!(clip.receive(None, None), Next::Done));
    assert!(matches!(
        clip.formats(false, 17, true, 0, 0),
        Next::Format(17)
    ));
    clip.focus(None);
    assert!(matches!(clip.receive(None, None), Next::Done));
    clip.focus(Some(Direction::Both));
    assert!(matches!(
        clip.formats(false, 17, true, 0, 0),
        Next::Format(17)
    ));
    assert!(matches!(clip.formats(true, 0, false, 0, 0), Next::Done));
    assert!(matches!(clip.receive(None, None), Next::Format(13)));
    assert!(matches!(clip.receive(None, None), Next::Done));
}
