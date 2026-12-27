//! A mock CLIPRDR server. Handles only the fixed, synthetic loopback payload.
use ironrdp_cliprdr::{
    backend::{ClipboardMessage, CliprdrBackend, CliprdrBackendFactory},
    pdu::{
        ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
        FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
    },
};
use ironrdp_server::{CliprdrServerFactory, ServerEvent, ServerEventSender};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use tokio::sync::mpsc::UnboundedSender;

pub const SAMPLE: &str = "Pegar áéí 漢字 🖥\nsegunda línea";

pub const COPIED: &str = "Copiado desde el remoto · 漢字 🖥";
#[derive(Debug, Default, Clone)]
pub struct Guest {
    sender: Arc<Mutex<Option<UnboundedSender<ServerEvent>>>>,
    pub requested: Arc<AtomicUsize>,
    pub received: Arc<AtomicBool>,
}
impl Guest {
    pub fn announce(&self) {
        self.send(ClipboardMessage::SendInitiateCopy(vec![
            ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT),
        ]));
    }
    fn send(&self, message: ClipboardMessage) {
        self.sender
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .send(ServerEvent::Clipboard(message))
            .unwrap();
    }
}
ironrdp_core::impl_as_any!(Guest);
impl CliprdrServerFactory for Guest {}
impl ServerEventSender for Guest {
    fn set_sender(&mut self, sender: UnboundedSender<ServerEvent>) {
        *self.sender.lock().unwrap() = Some(sender);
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
        ClipboardGeneralCapabilityFlags::empty()
    }
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_ready(&mut self) {}
    fn on_request_format_list(&mut self) {}
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        if formats.is_empty() {
            return;
        }
        assert_eq!(formats.len(), 1);
        assert_eq!(formats[0].id(), ClipboardFormatId::CF_UNICODETEXT);
        self.send(ClipboardMessage::SendInitiatePaste(
            ClipboardFormatId::CF_UNICODETEXT,
        ));
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        assert_eq!(
            response.to_unicode_string().unwrap(),
            SAMPLE.replace('\n', "\r\n")
        );
        self.received.store(true, Ordering::Release);
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        assert_eq!(request.format, ClipboardFormatId::CF_UNICODETEXT);
        self.requested.fetch_add(1, Ordering::Release);
        self.send(ClipboardMessage::SendFormatData(
            FormatDataResponse::new_unicode_string(COPIED),
        ));
    }
    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}
