use super::Input;
use ironrdp_cliprdr::{
    backend::{ClipboardMessage::*, CliprdrBackend, CliprdrBackendFactory},
    pdu::*,
};
use parking_lot::Mutex;
use std::{collections::HashMap, sync::Arc};
use uuid::Uuid;

pub type SharedHub = Arc<Mutex<ClipboardHub>>;

#[derive(Default)]
pub struct ClipboardHub {
    peers: HashMap<Uuid, Input>,
    source: Option<Uuid>,
    files: Option<Snapshot>,
    locks: HashMap<(Uuid, u32), Snapshot>,
    pending: HashMap<(Uuid, u32), Request>,
    formats: HashMap<Uuid, Uuid>,
    next: u32,
    pub transferred: u64,
}

#[derive(Clone, Copy)]
struct Snapshot {
    source: Uuid,
    lock: u32,
}
struct Request {
    target: Uuid,
    stream: u32,
    limit: usize,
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
        if self.source == Some(id) {
            self.source = None;
            self.files = None;
        }
        self.locks.retain(|(peer, _), snapshot| *peer != id && snapshot.source != id);
        self.formats.retain(|src, dst| *src != id && *dst != id);
        self.pending.retain(|(src, _), request| *src != id && request.target != id);
    }
    fn snapshot(&self, target: Uuid, lock: Option<u32>) -> Option<Snapshot> {
        match lock {
            Some(lock) => self.locks.get(&(target, lock)).copied(),
            None => self.files,
        }
    }
    fn request(&mut self, target: Uuid, mut req: FileContentsRequest) {
        let stream = req.stream_id;
        let Some(snapshot) = self.snapshot(target, req.data_id) else { return self.reject(target, stream) };
        let limit = req.requested_size as usize;
        let busy = self.pending.values().filter(|r| r.target == target).count() >= 8;
        if limit > 4 * 1024 * 1024 || busy || snapshot.source == target {
            return self.reject(target, stream);
        }
        let Some(sender) = self.peers.get(&snapshot.source) else { return self.reject(target, stream) };
        self.next = self.next.wrapping_add(1);
        let key = (snapshot.source, self.next);
        if self.pending.contains_key(&key) {
            return self.reject(target, stream);
        }
        req.data_id = Some(snapshot.lock);
        req.stream_id = self.next;
        if sender.send_clipboard(SendFileContentsRequest(req)).is_err() {
            return self.reject(target, stream);
        }
        self.pending.insert(key, Request { target, stream, limit });
    }
    fn reject(&self, target: Uuid, stream: u32) {
        if let Some(sender) = self.peers.get(&target) {
            let _ = sender.send_clipboard(SendFileContentsResponse(FileContentsResponse::new_error(stream)));
        }
    }
    fn respond(&mut self, source: Uuid, r: FileContentsResponse<'_>) {
        let Some(req) = self.pending.remove(&(source, r.stream_id())) else { return };
        if r.is_error() || r.data().len() > req.limit {
            return self.reject(req.target, req.stream);
        }
        let Some(sender) = self.peers.get(&req.target) else { return };
        let response = FileContentsResponse::new_data_response(req.stream, r.data().to_vec());
        if sender.send_clipboard(SendFileContentsResponse(response)).is_ok() {
            self.transferred = self.transferred.saturating_add(r.data().len() as u64);
        }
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
    fn on_ready(&mut self) {}
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_request_format_list(&mut self) {
        if let Some(sender) = self.hub.lock().peers.get(&self.id) {
            let _ = sender.send_clipboard(SendInitiateCopy(vec![]));
        }
    }
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        let mut hub = self.hub.lock();
        hub.source = Some(self.id);
        hub.files = None;
        if let Some(format) = formats.iter().find(|f| f.name().is_some_and(|n| n.value() == "FileGroupDescriptorW")) {
            if let Some(sender) = hub.peers.get(&self.id) {
                let _ = sender.send_clipboard(SendInitiatePaste(format.id()));
            }
            return;
        }
        for (&id, sender) in &hub.peers {
            if id != self.id {
                let _ = sender.send_clipboard(SendInitiateCopy(formats.to_vec()));
            }
        }
    }
    fn on_format_data_request(&mut self, r: FormatDataRequest) {
        let mut hub = self.hub.lock();
        if let Some(src) = hub.source
            && src != self.id
            && !hub.formats.contains_key(&src)
            && let Some(sender) = hub.peers.get(&src)
            && sender.send_clipboard(SendInitiatePaste(r.format)).is_ok()
        {
            hub.formats.insert(src, self.id);
            return;
        }
        if let Some(sender) = hub.peers.get(&self.id) {
            let _ = sender.send_clipboard(SendFormatData(OwnedFormatDataResponse::new_error()));
        }
    }
    fn on_format_data_response(&mut self, r: FormatDataResponse<'_>) {
        let mut hub = self.hub.lock();
        let Some(target) = hub.formats.remove(&self.id) else { return };
        let Some(sender) = hub.peers.get(&target) else { return };
        let response = if r.is_error() {
            OwnedFormatDataResponse::new_error()
        } else {
            OwnedFormatDataResponse::new_data(r.data().to_vec())
        };
        let _ = sender.send_clipboard(SendFormatData(response));
    }
    fn on_remote_file_list(&mut self, files: &[FileDescriptor], lock: Option<u32>) {
        let Some(lock) = lock else { return };
        let mut hub = self.hub.lock();
        if hub.source != Some(self.id) {
            return;
        }
        hub.files = Some(Snapshot { source: self.id, lock });
        for (&id, sender) in &hub.peers {
            if id != self.id {
                let _ = sender.send_clipboard(SendInitiateFileCopy(files.to_vec()));
            }
        }
    }
    fn on_file_contents_request(&mut self, req: FileContentsRequest) {
        self.hub.lock().request(self.id, req);
    }
    fn on_file_contents_response(&mut self, r: FileContentsResponse<'_>) {
        self.hub.lock().respond(self.id, r);
    }
    fn on_lock(&mut self, id: LockDataId) {
        let mut hub = self.hub.lock();
        if let Some(snapshot) = hub.files {
            hub.locks.insert((self.id, id.0), snapshot);
        }
    }
    fn on_unlock(&mut self, id: LockDataId) {
        self.hub.lock().locks.remove(&(self.id, id.0));
    }
}
