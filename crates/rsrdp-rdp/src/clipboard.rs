//! One clipboard shared by this computer and every session.
mod fetch;
mod formats;
mod owner;
mod relay;

pub use fetch::{Copied, Listener, RemoteFiles};
pub use formats::Clip;
pub use owner::publish;

use super::Input;
use ironrdp_cliprdr::{
    backend::{ClipboardMessage, CliprdrBackend, CliprdrBackendFactory},
    pdu::*,
};
use owner::Owner;
use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};
use uuid::Uuid;

pub type SharedHub = Arc<Mutex<ClipboardHub>>;

#[derive(Default)]
pub struct ClipboardHub {
    peers: HashMap<Uuid, Input>,
    file_capable: HashSet<Uuid>,
    /// The local clipboard as last given to the sessions.
    local: Option<Clip>,
    owner: Owner,
    asks: HashMap<Uuid, VecDeque<(ClipboardFormatId, relay::Waiter)>>,
    locks: HashMap<(Uuid, u32), relay::Files>,
    pending: HashMap<(Uuid, u32), relay::Request>,
    next: u32,
    /// Counts copies, to tell whether one being fetched is still current.
    copies: u64,
    listener: Option<Listener>,
    pub transferred: u64,
}

#[derive(Clone)]
pub struct Endpoint {
    pub id: Uuid,
    pub hub: SharedHub,
}
impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.id.fmt(f)
    }
}
ironrdp_core::impl_as_any!(Endpoint);
impl CliprdrBackendFactory for Endpoint {
    fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
        Box::new(self.clone())
    }
}

impl ClipboardHub {
    pub fn join(&mut self, id: Uuid, input: Input) {
        self.peers.insert(id, input);
    }
    pub fn leave(&mut self, id: Uuid) {
        self.peers.remove(&id);
        self.file_capable.remove(&id);
        self.asks.remove(&id);
        if matches!(self.owner, Owner::Session { id: owner, .. } | Owner::Files { id: owner, .. } if owner == id) {
            self.owner = Owner::Nobody;
        }
        self.locks.retain(|(peer, _), files| {
            *peer != id && !matches!(files, relay::Files::Session { source, .. } if *source == id)
        });
        self.pending.retain(|(source, _), _| *source != id);
    }
    pub fn has_peers(&self) -> bool {
        !self.peers.is_empty()
    }
    /// Hears of what the sessions copy.
    pub fn watch(&mut self, listener: Listener) {
        self.listener = Some(listener);
    }
    /// Whether the sessions were last given this local clipboard.
    pub fn is_current(&self, clip: &Clip) -> bool {
        self.local.as_ref() == Some(clip)
    }
    /// The local clipboard was replaced with a session's copy, so whatever it holds next is new.
    pub fn wrote_local(&mut self) {
        self.local = None;
    }

    fn send(&self, target: Uuid, message: ClipboardMessage) {
        if let Some(sender) = self.peers.get(&target) {
            let _ = sender.send_clipboard(message);
        }
    }

    fn session_copied(&mut self, source: Uuid, formats: &[ClipboardFormat]) -> Option<(Listener, u64)> {
        self.owner = Owner::Session { id: source, formats: formats.to_vec() };
        self.copies += 1;
        self.broadcast(Some(source));
        Some((self.listener.clone()?, self.copies))
    }

    /// A session copied files: asks it for their names.
    fn request_file_list(&mut self, source: Uuid, format: ClipboardFormatId) {
        self.owner = Owner::Session { id: source, formats: Vec::new() };
        self.copies += 1;
        self.send(source, ClipboardMessage::SendInitiatePaste(format));
    }

    fn files_copied(&mut self, source: Uuid, list: &[FileDescriptor], lock: Option<u32>) -> Option<Listener> {
        if !matches!(self.owner, Owner::Session { id, .. } if id == source) {
            return None;
        }
        self.owner = Owner::Files { id: source, lock, list: list.to_vec() };
        self.broadcast(Some(source));
        self.listener.clone()
    }
}

impl CliprdrBackend for Endpoint {
    fn temporary_directory(&self) -> &str {
        "C:\\Temp"
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        use ClipboardGeneralCapabilityFlags as F;
        F::USE_LONG_FORMAT_NAMES
            | F::STREAM_FILECLIP_ENABLED
            | F::FILECLIP_NO_FILE_PATHS
            | F::CAN_LOCK_CLIPDATA
            | F::HUGE_FILE_SUPPORT_ENABLED
    }
    fn on_ready(&mut self) {
        self.hub.lock().announce(self.id);
    }
    fn on_process_negotiated_capabilities(&mut self, flags: ClipboardGeneralCapabilityFlags) {
        if flags.contains(ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED) {
            self.hub.lock().file_capable.insert(self.id);
        }
    }
    fn on_request_format_list(&mut self) {
        let hub = self.hub.lock();
        hub.send(self.id, ClipboardMessage::SendInitiateCopy(hub.formats_for(self.id)));
    }
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        if let Some(list) = formats.iter().find(|f| f.name() == Some(&ClipboardFormatName::FILE_LIST)) {
            return self.hub.lock().request_file_list(self.id, list.id());
        }
        if formats.is_empty() {
            return;
        }
        let wanted = self.hub.lock().session_copied(self.id, formats);
        if let Some((listener, copy)) = wanted {
            fetch::data(self.hub.clone(), self.id, formats.to_vec(), copy, listener);
        }
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        self.hub.lock().paste(self.id, request.format);
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        let data = (!response.is_error()).then(|| response.data().to_vec());
        self.hub.lock().answer(self.id, data);
    }
    fn on_remote_file_list(&mut self, files: &[FileDescriptor], lock: Option<u32>) {
        let listener = self.hub.lock().files_copied(self.id, files, lock);
        if let Some(listener) = listener {
            let hub = self.hub.clone();
            listener(Copied::Files(RemoteFiles { hub, source: self.id, lock, list: files.to_vec() }));
        }
    }
    fn on_file_contents_request(&mut self, request: FileContentsRequest) {
        relay::contents(&self.hub, self.id, request);
    }
    fn on_file_contents_response(&mut self, response: FileContentsResponse<'_>) {
        self.hub.lock().respond(self.id, response);
    }
    fn on_lock(&mut self, id: LockDataId) {
        self.hub.lock().lock_files(self.id, id.0);
    }
    fn on_unlock(&mut self, id: LockDataId) {
        self.hub.lock().locks.remove(&(self.id, id.0));
    }
}
