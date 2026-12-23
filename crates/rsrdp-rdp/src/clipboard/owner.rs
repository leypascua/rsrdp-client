//! Whose copy is current, telling the sessions about it and handing them its data.
use super::{ClipboardHub, SharedHub, formats, formats::Clip, relay::Waiter};
use ironrdp_cliprdr::{backend::ClipboardMessage, pdu::*};
use rsrdp_platform::clipboard_files::{self, Entry};
use std::sync::Arc;
use uuid::Uuid;

/// The local clipboard, with the files it holds listed.
pub(super) struct Local {
    clip: Clip,
    pub(super) entries: Arc<Vec<Entry>>,
}

#[derive(Default)]
pub(super) enum Owner {
    #[default]
    Nobody,
    Local(Arc<Local>),
    Session {
        id: Uuid,
        formats: Vec<ClipboardFormat>,
    },
    Files {
        id: Uuid,
        lock: Option<u32>,
        list: Vec<FileDescriptor>,
    },
}

/// Gives the sessions the local clipboard, unless it is what they were last given.
pub fn publish(hub: &SharedHub, clip: Clip) {
    if clip == Clip::default() || hub.lock().is_current(&clip) {
        return;
    }
    let entries = Arc::new(clipboard_files::list(&clip.files));
    let mut hub = hub.lock();
    hub.local = Some(clip.clone());
    hub.owner = Owner::Local(Arc::new(Local { clip, entries }));
    hub.copies += 1;
    hub.broadcast(None);
}

fn descriptor(entry: &Entry) -> FileDescriptor {
    let kind = if entry.directory { ClipboardFileAttributes::DIRECTORY } else { ClipboardFileAttributes::NORMAL };
    let file = FileDescriptor::new(entry.name.clone()).with_attributes(kind).with_file_size(entry.size);
    match &entry.parent {
        Some(parent) => file.with_relative_path(parent.clone()),
        None => file,
    }
}

impl ClipboardHub {
    /// The formats a session can be told about before its channel is ready.
    pub(super) fn formats_for(&self, target: Uuid) -> Vec<ClipboardFormat> {
        match &self.owner {
            Owner::Local(local) if local.entries.is_empty() => formats::announced(&local.clip),
            Owner::Session { id, formats } if *id != target => formats.clone(),
            _ => Vec::new(),
        }
    }

    fn announcement(&self, target: Uuid) -> Option<ClipboardMessage> {
        match &self.owner {
            Owner::Nobody => None,
            Owner::Session { id, .. } | Owner::Files { id, .. } if *id == target => None,
            Owner::Local(local) if !local.entries.is_empty() => {
                self.file_list(target, local.entries.iter().map(descriptor).collect())
            }
            Owner::Files { list, .. } => self.file_list(target, list.clone()),
            _ => Some(ClipboardMessage::SendInitiateCopy(self.formats_for(target))),
        }
    }

    /// Sending files to a server that cannot take them would end its session.
    fn file_list(&self, target: Uuid, files: Vec<FileDescriptor>) -> Option<ClipboardMessage> {
        self.file_capable.contains(&target).then_some(ClipboardMessage::SendInitiateFileCopy(files))
    }

    pub(super) fn announce(&self, target: Uuid) {
        if let Some(message) = self.announcement(target) {
            self.send(target, message);
        }
    }

    pub(super) fn broadcast(&self, except: Option<Uuid>) {
        for &id in self.peers.keys().filter(|&&id| Some(id) != except) {
            self.announce(id);
        }
    }

    /// Answers a session that is pasting.
    pub(super) fn paste(&mut self, target: Uuid, format: ClipboardFormatId) {
        let data = match &self.owner {
            Owner::Local(local) => formats::encode(&local.clip, format),
            Owner::Session { id, .. } if *id != target => return self.ask(*id, format, Waiter::Session(target)),
            _ => None,
        };
        let response = data.unwrap_or_else(OwnedFormatDataResponse::new_error);
        self.send(target, ClipboardMessage::SendFormatData(response));
    }
}
