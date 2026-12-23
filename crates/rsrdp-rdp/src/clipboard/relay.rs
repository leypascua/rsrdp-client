//! Carrying paste requests to whoever owns the copy, and the answers back.
use super::{ClipboardHub, SharedHub, owner::Owner};
use ironrdp_cliprdr::{backend::ClipboardMessage, pdu::*};
use rsrdp_platform::clipboard_files::{self, Entry};
use std::sync::{Arc, mpsc};
use uuid::Uuid;

/// The most a single file request may ask for.
pub(super) const MOST_PER_REQUEST: u32 = 4 * 1024 * 1024;

/// Who is waiting for an answer: a pasting session, or this computer.
pub(super) enum Waiter {
    Session(Uuid),
    Here(mpsc::Sender<Option<Vec<u8>>>),
}

pub(super) struct Request {
    pub(super) waiter: Waiter,
    stream: u32,
    limit: usize,
}

/// Where a copy's files are.
#[derive(Clone)]
pub(super) enum Files {
    Local(Arc<Vec<Entry>>),
    Session { source: Uuid, lock: Option<u32> },
}

/// Answers a session asking for part of a copied file.
pub(super) fn contents(hub: &SharedHub, target: Uuid, request: FileContentsRequest) {
    let files = hub.lock().files_for(target, request.data_id);
    match files {
        Some(Files::Local(entries)) => {
            let response = read(&entries, &request);
            hub.lock().deliver_contents(target, response);
        }
        Some(Files::Session { source, lock }) if source != target => {
            hub.lock().forward(source, lock, request, Waiter::Session(target));
        }
        _ => hub.lock().refuse(Waiter::Session(target), request.stream_id),
    }
}

fn read(entries: &[Entry], request: &FileContentsRequest) -> FileContentsResponse<'static> {
    let stream = request.stream_id;
    let entry = usize::try_from(request.index).ok().and_then(|i| entries.get(i)).filter(|e| !e.directory);
    let Some(entry) = entry else { return FileContentsResponse::new_error(stream) };
    if request.flags.contains(FileContentsFlags::SIZE) {
        return FileContentsResponse::new_size_response(stream, entry.size);
    }
    let length = request.requested_size.min(MOST_PER_REQUEST);
    match clipboard_files::read_range(&entry.path, request.position, length) {
        Ok(data) => FileContentsResponse::new_data_response(stream, data),
        Err(_) => FileContentsResponse::new_error(stream),
    }
}

impl ClipboardHub {
    /// Asks a session for its copy. Answers carry no id, so it is asked one thing at a time.
    pub(super) fn ask(&mut self, source: Uuid, format: ClipboardFormatId, waiter: Waiter) {
        if !self.peers.contains_key(&source) {
            return self.deliver(waiter, None);
        }
        let queue = self.asks.entry(source).or_default();
        queue.push_back((format, waiter));
        if queue.len() == 1 {
            self.send(source, ClipboardMessage::SendInitiatePaste(format));
        }
    }

    pub(super) fn answer(&mut self, source: Uuid, data: Option<Vec<u8>>) {
        let Some(queue) = self.asks.get_mut(&source) else { return };
        let answered = queue.pop_front();
        if let Some(&(next, _)) = queue.front() {
            self.send(source, ClipboardMessage::SendInitiatePaste(next));
        }
        if let Some((_, waiter)) = answered {
            self.deliver(waiter, data);
        }
    }

    fn deliver(&self, waiter: Waiter, data: Option<Vec<u8>>) {
        match waiter {
            Waiter::Session(target) => {
                let response = data.map_or_else(OwnedFormatDataResponse::new_error, OwnedFormatDataResponse::new_data);
                self.send(target, ClipboardMessage::SendFormatData(response));
            }
            Waiter::Here(reply) => {
                let _ = reply.send(data);
            }
        }
    }

    fn current_files(&self) -> Option<Files> {
        match &self.owner {
            Owner::Local(local) => Some(Files::Local(local.entries.clone())),
            Owner::Files { id, lock, .. } => Some(Files::Session { source: *id, lock: *lock }),
            _ => None,
        }
    }

    /// The files a request is about: those locked for it, else the current copy.
    fn files_for(&self, target: Uuid, lock: Option<u32>) -> Option<Files> {
        match lock {
            Some(lock) => self.locks.get(&(target, lock)).cloned(),
            None => self.current_files(),
        }
    }

    pub(super) fn lock_files(&mut self, target: Uuid, lock: u32) {
        if let Some(files) = self.current_files() {
            self.locks.insert((target, lock), files);
        }
    }

    pub(super) fn forward(&mut self, source: Uuid, lock: Option<u32>, mut ask: FileContentsRequest, waiter: Waiter) {
        let (stream, limit) = (ask.stream_id, ask.requested_size);
        if limit > MOST_PER_REQUEST || self.busy(&waiter) || !self.peers.contains_key(&source) {
            return self.refuse(waiter, stream);
        }
        self.next = self.next.wrapping_add(1);
        (ask.stream_id, ask.data_id) = (self.next, lock);
        self.pending.insert((source, self.next), Request { waiter, stream, limit: limit as usize });
        self.send(source, ClipboardMessage::SendFileContentsRequest(ask));
    }

    /// Whether a session already has as many requests under way as it is allowed.
    fn busy(&self, waiter: &Waiter) -> bool {
        let Waiter::Session(target) = waiter else { return false };
        let same = |r: &&Request| matches!(r.waiter, Waiter::Session(other) if other == *target);
        self.pending.values().filter(same).count() >= 8
    }

    pub(super) fn respond(&mut self, source: Uuid, response: FileContentsResponse<'_>) {
        let Some(request) = self.pending.remove(&(source, response.stream_id())) else { return };
        if response.is_error() || response.data().len() > request.limit {
            return self.refuse(request.waiter, request.stream);
        }
        let data = response.data().to_vec();
        self.transferred = self.transferred.saturating_add(data.len() as u64);
        match request.waiter {
            Waiter::Session(target) => {
                self.deliver_contents(target, FileContentsResponse::new_data_response(request.stream, data));
            }
            Waiter::Here(reply) => {
                let _ = reply.send(Some(data));
            }
        }
    }

    fn refuse(&self, waiter: Waiter, stream: u32) {
        match waiter {
            Waiter::Session(target) => self.deliver_contents(target, FileContentsResponse::new_error(stream)),
            Waiter::Here(reply) => {
                let _ = reply.send(None);
            }
        }
    }

    fn deliver_contents(&self, target: Uuid, response: FileContentsResponse<'static>) {
        self.send(target, ClipboardMessage::SendFileContentsResponse(response));
    }
}
