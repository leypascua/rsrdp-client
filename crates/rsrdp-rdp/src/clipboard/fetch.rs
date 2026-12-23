//! Bringing what a session copied to this computer.
use super::{
    SharedHub,
    formats::{self, Clip},
    relay::{MOST_PER_REQUEST, Waiter},
};
use ironrdp_cliprdr::pdu::{ClipboardFormatId as Id, *};
use rsrdp_platform::clipboard_files;
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::Duration,
};
use uuid::Uuid;

/// How long a session may take to answer.
const PATIENCE: Duration = Duration::from_secs(30);

/// Something a session copied, for the local clipboard.
pub enum Copied {
    Data(Clip),
    Files(RemoteFiles),
}

pub type Listener = Arc<dyn Fn(Copied) + Send + Sync>;

/// Files copied in a session, fetched only when asked for.
pub struct RemoteFiles {
    pub(super) hub: SharedHub,
    pub(super) source: Uuid,
    pub(super) lock: Option<u32>,
    pub(super) list: Vec<FileDescriptor>,
}

/// Reads a session's copy on a thread of its own, as the answers arrive on the session's.
pub(super) fn data(hub: SharedHub, source: Uuid, offered: Vec<ClipboardFormat>, copy: u64, listener: Listener) {
    std::thread::spawn(move || {
        let clip = read(&hub, source, &offered);
        // Something newer may have been copied while this was arriving.
        if clip != Clip::default() && hub.lock().copies == copy {
            listener(Copied::Data(clip));
        }
    });
}

fn read(hub: &SharedHub, source: Uuid, offered: &[ClipboardFormat]) -> Clip {
    let has = |id| offered.iter().any(|f| f.id() == id);
    let html = offered.iter().find(|f| f.name() == Some(&ClipboardFormatName::HTML)).map(|f| f.id());
    let image = [Id::CF_DIBV5, Id::CF_DIB].into_iter().find(|&id| has(id));
    let ask = |format| request(hub, source, format);
    Clip {
        text: has(Id::CF_UNICODETEXT).then(|| ask(Id::CF_UNICODETEXT)).flatten().and_then(|d| formats::decode_text(&d)),
        html: html.and_then(ask).and_then(|d| formats::decode_html(&d)),
        png: image.and_then(|format| formats::decode_image(format, &ask(format)?)),
        files: Vec::new(),
    }
}

fn request(hub: &SharedHub, source: Uuid, format: Id) -> Option<Vec<u8>> {
    let (reply, answer) = mpsc::channel();
    hub.lock().ask(source, format, Waiter::Here(reply));
    answer.recv_timeout(PATIENCE).ok().flatten()
}

impl RemoteFiles {
    /// Copies everything into `directory` and returns the top level of it. Blocks until done.
    pub fn download(&self, directory: &Path) -> Result<Vec<PathBuf>, String> {
        let mut top = Vec::new();
        for (index, file) in self.list.iter().enumerate() {
            self.receive(index, file, directory)?;
            if file.relative_path.is_none() {
                top.push(directory.join(&file.name));
            }
        }
        Ok(top)
    }

    fn receive(&self, index: usize, file: &FileDescriptor, directory: &Path) -> Result<(), String> {
        let parents = file.relative_path.iter().flat_map(|p| p.split('\\'));
        let parts: Vec<&str> = parents.chain([file.name.as_str()]).collect();
        let failed = |e| format!("Couldn't write {}: {e}", file.name);
        if file.attributes.is_some_and(|a| a.contains(ClipboardFileAttributes::DIRECTORY)) {
            return clipboard_files::create_directory(directory, &parts).map_err(failed);
        }
        let mut out = clipboard_files::create_file(directory, &parts).map_err(failed)?;
        let size = match file.file_size {
            Some(size) => size,
            None => self.size(index)?,
        };
        self.copy(index, size, &mut out)
    }

    fn size(&self, index: usize) -> Result<u64, String> {
        let data = self.part(index, FileContentsFlags::SIZE, 0, 8)?;
        let size = data.try_into().map_err(|_| "The remote computer sent a malformed file size")?;
        Ok(u64::from_le_bytes(size))
    }

    fn copy(&self, index: usize, size: u64, out: &mut impl Write) -> Result<(), String> {
        let mut position = 0;
        while position < size {
            let length = (size - position).min(MOST_PER_REQUEST.into()) as u32;
            let data = self.part(index, FileContentsFlags::RANGE, position, length)?;
            if data.is_empty() {
                return Err("The remote file ended early".into());
            }
            out.write_all(&data).map_err(|e| e.to_string())?;
            position += data.len() as u64;
        }
        Ok(())
    }

    fn part(&self, index: usize, flags: FileContentsFlags, position: u64, length: u32) -> Result<Vec<u8>, String> {
        let index = i32::try_from(index).map_err(|_| "Too many files")?;
        let ask = FileContentsRequest { stream_id: 0, index, flags, position, requested_size: length, data_id: None };
        let (reply, answer) = mpsc::channel();
        self.hub.lock().forward(self.source, self.lock, ask, Waiter::Here(reply));
        let data = answer.recv_timeout(PATIENCE).ok().flatten();
        data.ok_or_else(|| "The remote computer did not send the file".into())
    }
}
