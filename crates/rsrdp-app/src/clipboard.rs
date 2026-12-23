//! Keeps the local clipboard and the sessions' in step. On Windows each session uses the
//! system's own clipboard instead, unless it only copies between sessions.
use super::State;
use rsrdp_platform::clipboard_files;
use rsrdp_rdp::clipboard::{self as shared, Clip, Copied, RemoteFiles, SharedHub};
use rune::clipboard::{clipboard_available_formats, clipboard_read_format, clipboard_write_formats};
use rune::{AppHandle, ClipboardOffer, Tx};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// Marks what this client put on the clipboard, so that it is not sent back where it came from.
const MARKER: &str = "application/x-rsrdp-copy";
const TEXT: &str = "text/plain;charset=utf-8";
const HTML: &str = "text/html";
const PNG: &str = "image/png";
const FILES: &str = "text/uri-list";

/// Listens for the sessions' copies.
pub fn start(s: &mut State) {
    let Some(ui) = s.handle.clone() else { return };
    s.staging = clipboard_files::staging();
    if let Some(staging) = &s.staging {
        clipboard_files::clear(staging);
    }
    s.hub.lock().watch(Arc::new(move |copied| ui.update(move |s, _| arrived(s, copied))));
}

pub fn changed(s: &mut State, _: &mut Tx) {
    sync(s);
}

/// Reads the local clipboard for the sessions. Some desktops only allow this while the window
/// has focus, so it also runs whenever the window gets it back.
pub fn sync(s: &mut State) {
    if cfg!(windows) || !s.hub.lock().has_peers() {
        return;
    }
    let Some(ui) = s.handle.clone() else { return };
    let hub = s.hub.clone();
    std::thread::spawn(move || share(&hub, &ui));
}

fn share(hub: &SharedHub, ui: &AppHandle<State>) {
    let new = read().filter(|clip| *clip != Clip::default() && !hub.lock().is_current(clip));
    // Nothing newer than a session's copy that could not be written earlier.
    let Some(clip) = new else { return ui.update(|s, _| retry(s)) };
    ui.update(|s, _| s.unwritten = None);
    shared::publish(hub, clip);
}

/// The local clipboard, unless this client put it there.
fn read() -> Option<Clip> {
    let ours = clipboard_available_formats().iter().any(|f| f == MARKER);
    (!ours).then(|| clip(clipboard_read_format))
}

/// Copied files are shared as files alone, as Windows does.
fn clip(read: impl Fn(&str) -> Option<Vec<u8>>) -> Clip {
    let files = read(FILES).map(paths).unwrap_or_default();
    if !files.is_empty() {
        return Clip { files, ..Clip::default() };
    }
    let text = |mime| read(mime).and_then(|b| String::from_utf8(b).ok()).filter(|t| !t.is_empty());
    Clip { text: text(TEXT), html: text(HTML), png: read(PNG), files }
}

fn paths(uris: Vec<u8>) -> Vec<PathBuf> {
    ClipboardOffer::new().mime(FILES, uris).to_content().files().to_vec()
}

fn marked() -> ClipboardOffer {
    ClipboardOffer::new().mime(MARKER, b"1".to_vec())
}

fn offer(clip: Clip) -> ClipboardOffer {
    let mut offer = marked();
    if let Some(text) = clip.text {
        offer = offer.text(text);
    }
    if let Some(html) = clip.html {
        offer = offer.html(html);
    }
    if let Some(png) = clip.png {
        offer = offer.mime(PNG, png);
    }
    offer
}

fn arrived(s: &mut State, copied: Copied) {
    match copied {
        Copied::Data(clip) => write(s, offer(clip)),
        Copied::Files(files) => {
            let (Some(staging), Some(ui)) = (s.staging.clone(), s.handle.clone()) else { return };
            write(s, file_offer(files, staging, ui));
        }
    }
}

fn write(s: &mut State, offer: ClipboardOffer) {
    if !s.desktop.in_background && clipboard_write_formats(offer.clone()).is_ok() {
        s.hub.lock().wrote_local();
        s.unwritten = None;
    } else {
        s.unwritten = Some(offer);
    }
}

fn retry(s: &mut State) {
    if let Some(offer) = s.unwritten.take() {
        write(s, offer);
    }
}

/// Offers files that are only fetched once something pastes them.
fn file_offer(files: RemoteFiles, staging: PathBuf, ui: AppHandle<State>) -> ClipboardOffer {
    let fetched = Mutex::new(None);
    marked().mime_lazy(FILES, move || {
        let mut fetched = fetched.lock().unwrap_or_else(|e| e.into_inner());
        if fetched.is_none() {
            *fetched = receive(&files, &staging, &ui);
        }
        fetched.clone()
    })
}

/// Fetches the files and returns the list naming the local copies.
fn receive(files: &RemoteFiles, staging: &Path, ui: &AppHandle<State>) -> Option<Vec<u8>> {
    note(ui, "Receiving copied files…".into());
    let batch = clipboard_files::new_batch(staging).map_err(|e| e.to_string());
    match batch.and_then(|directory| files.download(&directory)) {
        Ok(paths) => {
            note(ui, "Copied files received".into());
            ClipboardOffer::new().files(paths).resolve(FILES)
        }
        Err(e) => {
            note(ui, format!("Couldn't receive the copied files: {e}"));
            None
        }
    }
}

fn note(ui: &AppHandle<State>, message: String) {
    ui.update(move |s, _| s.message = message);
}

/// Removes the received files.
pub fn discard(s: &State) {
    if let Some(staging) = &s.staging {
        clipboard_files::clear(staging);
    }
}

#[test]
fn files_are_shared_without_their_names_as_text() {
    let offered = ClipboardOffer::new().files([PathBuf::from("/tmp/a b.txt")]).text("/tmp/a b.txt");
    let shared = clip(|mime| offered.resolve(mime));
    assert_eq!(shared, Clip { files: vec!["/tmp/a b.txt".into()], ..Clip::default() });
}

#[test]
fn what_is_written_is_marked_and_reads_back() {
    let copied = Clip { text: Some("hi".into()), html: Some("<p>hi</p>".into()), ..Clip::default() };
    let written = offer(copied.clone());
    assert!(written.has_mime(MARKER));
    assert_eq!(clip(|mime| written.resolve(mime)), copied);
}
