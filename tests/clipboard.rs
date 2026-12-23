//! Copy and paste between this computer and a live server, over real TLS with real files.
use super::*;
use ironrdp_cliprdr::{backend::*, pdu::*};
use rsrdp_rdp::clipboard::{self, Clip, Copied, Endpoint, SharedHub};
use std::path::Path;

/// Everything the server's clipboard is told.
#[derive(Debug)]
enum Seen {
    Copy(Vec<ClipboardFormat>),
    Paste(ClipboardFormatId),
    Data(Vec<u8>),
    Files(Vec<FileDescriptor>, Option<u32>),
    Contents(FileContentsRequest),
    Part(Vec<u8>),
}

#[derive(Clone, Debug)]
struct Remote {
    events: Option<mpsc::UnboundedSender<ServerEvent>>,
    seen: mpsc::UnboundedSender<(Seen, mpsc::UnboundedSender<ServerEvent>)>,
}
ironrdp_core::impl_as_any!(Remote);
impl ServerEventSender for Remote {
    fn set_sender(&mut self, sender: mpsc::UnboundedSender<ServerEvent>) {
        self.events = Some(sender);
    }
}
impl CliprdrBackendFactory for Remote {
    fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
        Box::new(self.clone())
    }
}
impl CliprdrServerFactory for Remote {}
impl Remote {
    fn saw(&self, seen: Seen) {
        let _ = self.seen.send((seen, self.events.clone().unwrap()));
    }
}

impl CliprdrBackend for Remote {
    fn temporary_directory(&self) -> &str {
        "C:\\Temp"
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        use ClipboardGeneralCapabilityFlags as F;
        F::USE_LONG_FORMAT_NAMES | F::STREAM_FILECLIP_ENABLED | F::FILECLIP_NO_FILE_PATHS | F::CAN_LOCK_CLIPDATA
    }
    fn on_ready(&mut self) {}
    fn on_request_format_list(&mut self) {}
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        self.saw(Seen::Copy(formats.to_vec()));
    }
    fn on_format_data_request(&mut self, r: FormatDataRequest) {
        self.saw(Seen::Paste(r.format));
    }
    fn on_format_data_response(&mut self, r: FormatDataResponse<'_>) {
        self.saw(Seen::Data(r.data().to_vec()));
    }
    fn on_remote_file_list(&mut self, files: &[FileDescriptor], lock: Option<u32>) {
        self.saw(Seen::Files(files.to_vec(), lock));
    }
    fn on_file_contents_request(&mut self, r: FileContentsRequest) {
        self.saw(Seen::Contents(r));
    }
    fn on_file_contents_response(&mut self, r: FileContentsResponse<'_>) {
        self.saw(Seen::Part(r.data().to_vec()));
    }
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

struct Server {
    seen: mpsc::UnboundedReceiver<(Seen, mpsc::UnboundedSender<ServerEvent>)>,
    send: Option<mpsc::UnboundedSender<ServerEvent>>,
}

impl Server {
    /// Waits for something in particular, ignoring anything else.
    async fn until<T>(&mut self, mut wanted: impl FnMut(Seen) -> Option<T>) -> T {
        loop {
            let (seen, send) = self.seen.recv().await.expect("server stopped");
            self.send = Some(send);
            if let Some(found) = wanted(seen) {
                return found;
            }
        }
    }
    fn send(&self, message: ClipboardMessage) {
        self.send.as_ref().unwrap().send(ServerEvent::Clipboard(message)).unwrap();
    }
}

async fn connect(remote: Remote, hub: SharedHub) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let identity = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let cert = identity.cert.der().to_vec();
    let tls = tokio_rustls::TlsAcceptor::from(Arc::new(tls_config(&identity)));
    let builder = RdpServer::builder().with_addr(addr).with_tls(tls).with_no_input().with_display_handler(Display);
    let mut server = builder.with_cliprdr_factory(Some(Box::new(remote))).build();
    let mut m = profile(addr);
    m.enable_clipboard = true;
    let endpoint = Endpoint { id: Uuid::new_v4(), hub };
    let (_view, viewports) = watch::channel(None);
    tokio::select! {
        r=async{server.run_connection(listener.accept().await.unwrap().0).await}=>panic!("{r:?}"),
        r=rsrdp_rdp::run(trusting(&m, cert),Default::default(),Some(endpoint),viewports,drop,drop)=>panic!("{r:?}"),
    }
}

fn format(formats: &[ClipboardFormat], name: &ClipboardFormatName) -> Option<ClipboardFormatId> {
    formats.iter().find(|f| f.name() == Some(name)).map(|f| f.id())
}

async fn local_text_is_pasted_remotely(server: &mut Server) {
    let text = |seen| match seen {
        Seen::Copy(f) => f.iter().any(|f| f.id() == ClipboardFormatId::CF_UNICODETEXT).then_some(()),
        _ => None,
    };
    server.until(text).await;
    server.send(ClipboardMessage::SendInitiatePaste(ClipboardFormatId::CF_UNICODETEXT));
    let data = server.until(|s| if let Seen::Data(d) = s { Some(d) } else { None }).await;
    assert_eq!(FormatDataResponse::new_data(data).to_unicode_string().unwrap(), "one\r\ntwo");
}

async fn remote_text_and_html_arrive(server: &mut Server, copies: &mut mpsc::UnboundedReceiver<Copied>) {
    let html = ClipboardFormat::new(ClipboardFormatId(0xC123)).with_name(ClipboardFormatName::HTML);
    let formats = vec![ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT), html];
    server.send(ClipboardMessage::SendInitiateCopy(formats));
    for _ in 0..2 {
        let asked = server.until(|s| if let Seen::Paste(id) = s { Some(id) } else { None }).await;
        let response = if asked == ClipboardFormatId::CF_UNICODETEXT {
            OwnedFormatDataResponse::new_unicode_string("three\r\nfour")
        } else {
            let html = ironrdp_cliprdr_format::html::plain_html_to_cf_html("<i>four</i>");
            OwnedFormatDataResponse::new_data(html.into_bytes())
        };
        server.send(ClipboardMessage::SendFormatData(response));
    }
    let Some(Copied::Data(clip)) = copies.recv().await else { panic!("expected data") };
    assert_eq!(clip.text.as_deref(), Some("three\nfour"));
    assert_eq!(clip.html.as_deref(), Some("<i>four</i>"));
}

async fn local_files_are_pasted_remotely(server: &mut Server, hub: &SharedHub, folder: &Path) {
    clipboard::publish(hub, Clip { files: vec![folder.into()], ..Clip::default() });
    let list = |seen| match seen {
        Seen::Copy(f) => format(&f, &ClipboardFormatName::FILE_LIST),
        _ => None,
    };
    let list = server.until(list).await;
    server.send(ClipboardMessage::SendInitiatePaste(list));
    let (files, lock) = server.until(|s| if let Seen::Files(f, l) = s { Some((f, l)) } else { None }).await;
    let names: Vec<_> = files.iter().map(|f| (f.relative_path.as_deref(), f.name.as_str())).collect();
    assert_eq!(names, [(None, "folder"), (Some("folder"), "a.txt")]);
    let flags = FileContentsFlags::RANGE;
    let ask = FileContentsRequest { stream_id: 7, index: 1, flags, position: 2, requested_size: 6, data_id: lock };
    server.send(ClipboardMessage::SendFileContentsRequest(ask));
    let part = server.until(|s| if let Seen::Part(p) = s { Some(p) } else { None }).await;
    assert_eq!(part, b"cdefgh");
}

fn offer_remote_folder(server: &Server) {
    let folder = FileDescriptor::new("docs").with_attributes(ClipboardFileAttributes::DIRECTORY);
    let file = FileDescriptor::new("b.txt").with_file_size(5).with_relative_path("docs");
    server.send(ClipboardMessage::SendInitiateFileCopy(vec![folder, file]));
}

fn answer(server: &Server, request: FileContentsRequest) {
    let (start, length) = (request.position as usize, request.requested_size as usize);
    let data = b"hello"[start..(start + length).min(5)].to_vec();
    let response = FileContentsResponse::new_data_response(request.stream_id, data);
    server.send(ClipboardMessage::SendFileContentsResponse(response));
}

async fn remote_files_arrive(server: &mut Server, copies: &mut mpsc::UnboundedReceiver<Copied>, into: &Path) {
    offer_remote_folder(server);
    let Some(Copied::Files(files)) = copies.recv().await else { panic!("expected files") };
    let into = into.to_path_buf();
    let mut download = tokio::task::spawn_blocking(move || files.download(&into));
    let top = loop {
        tokio::select! {
            done = &mut download => break done.unwrap().unwrap(),
            r = server.until(|s| if let Seen::Contents(r) = s { Some(r) } else { None }) => answer(server, r),
        }
    };
    assert_eq!(top.len(), 1);
    assert_eq!(std::fs::read(top[0].join("b.txt")).unwrap(), b"hello");
}

async fn exchange(mut server: Server, hub: SharedHub, mut copies: mpsc::UnboundedReceiver<Copied>) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), b"abcdefgh").unwrap();
    local_text_is_pasted_remotely(&mut server).await;
    remote_text_and_html_arrive(&mut server, &mut copies).await;
    local_files_are_pasted_remotely(&mut server, &hub, &folder).await;
    remote_files_arrive(&mut server, &mut copies, &dir.path().join("received")).await;
}

#[tokio::test]
async fn copy_and_paste_work_both_ways() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let (seen, server) = mpsc::unbounded_channel();
    let (copied, copies) = mpsc::unbounded_channel();
    let hub = SharedHub::default();
    hub.lock().watch(Arc::new(move |c| drop(copied.send(c))));
    clipboard::publish(&hub, Clip { text: Some("one\ntwo".into()), ..Clip::default() });
    let remote = Remote { events: None, seen };
    tokio::select! {
        () = connect(remote, hub.clone()) => panic!("disconnected"),
        () = exchange(Server { seen: server, send: None }, hub.clone(), copies) => {}
        () = tokio::time::sleep(Duration::from_secs(20)) => panic!("timed out"),
    }
}
