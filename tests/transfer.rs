use super::*;
use ironrdp_cliprdr::{backend::*, pdu::*};
use rsrdp_rdp::clipboard::{Endpoint, SharedHub};

#[derive(Clone, Debug)]
struct Transfer {
    events: Option<mpsc::UnboundedSender<ServerEvent>>,
    files: std::path::PathBuf,
    ready: Arc<tokio::sync::Barrier>,
    source: bool,
    complete: mpsc::UnboundedSender<Vec<u8>>,
    lock: Option<u32>,
}
ironrdp_core::impl_as_any!(Transfer);
impl ServerEventSender for Transfer {
    fn set_sender(&mut self, sender: mpsc::UnboundedSender<ServerEvent>) {
        self.events = Some(sender);
    }
}
impl CliprdrBackendFactory for Transfer {
    fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
        Box::new(self.clone())
    }
}
impl CliprdrServerFactory for Transfer {}

impl Transfer {
    fn send(&self, msg: ClipboardMessage) {
        self.events.as_ref().unwrap().send(ServerEvent::Clipboard(msg)).unwrap();
    }
    fn range(&self, stream: u32, position: u64) {
        let req = FileContentsRequest {
            stream_id: stream,
            index: 0,
            flags: FileContentsFlags::RANGE,
            position,
            requested_size: 4,
            data_id: self.lock,
        };
        self.send(ClipboardMessage::SendFileContentsRequest(req));
    }
    fn publish(&self) {
        let file = FileDescriptor::new("sample.txt").with_file_size(8);
        self.send(ClipboardMessage::SendInitiateFileCopy(vec![file]));
    }
}

impl CliprdrBackend for Transfer {
    fn temporary_directory(&self) -> &str {
        "C:\\Temp"
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        use ClipboardGeneralCapabilityFlags as F;
        F::USE_LONG_FORMAT_NAMES | F::STREAM_FILECLIP_ENABLED | F::FILECLIP_NO_FILE_PATHS | F::CAN_LOCK_CLIPDATA
    }
    fn on_ready(&mut self) {
        let peer = self.clone();
        tokio::spawn(async move {
            peer.ready.wait().await;
            if peer.source {
                peer.publish();
            }
        });
    }
    fn on_request_format_list(&mut self) {}
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        for f in formats {
            if f.name() == Some(&ClipboardFormatName::FILE_LIST) {
                self.send(ClipboardMessage::SendInitiatePaste(f.id()));
            }
        }
    }
    fn on_remote_file_list(&mut self, files: &[FileDescriptor], lock: Option<u32>) {
        assert_eq!(files[0].name, "sample.txt");
        self.lock = Some(lock.unwrap());
        let req = FileContentsRequest {
            stream_id: 15,
            index: 0,
            flags: FileContentsFlags::SIZE,
            position: 0,
            requested_size: 8,
            data_id: lock,
        };
        self.send(ClipboardMessage::SendFileContentsRequest(req));
    }
    fn on_file_contents_request(&mut self, r: FileContentsRequest) {
        assert!(r.data_id.is_some());
        let bytes = std::fs::read(&self.files).unwrap();
        let response = if r.flags == FileContentsFlags::SIZE {
            FileContentsResponse::new_size_response(r.stream_id, bytes.len() as u64)
        } else {
            let i = r.position as usize;
            FileContentsResponse::new_data_response(r.stream_id, bytes[i..i + r.requested_size as usize].to_vec())
        };
        self.send(ClipboardMessage::SendFileContentsResponse(response));
        if r.position == 0 && r.flags == FileContentsFlags::RANGE {
            self.send(ClipboardMessage::SendInitiateCopy(vec![]));
        }
    }
    fn on_file_contents_response(&mut self, r: FileContentsResponse<'_>) {
        assert!(!r.is_error());
        match r.stream_id() {
            15 => {
                assert_eq!(r.data_as_size().unwrap(), 8);
                self.range(16, 0);
            }
            16 => {
                self.complete.send(r.data().to_vec()).unwrap();
                self.range(17, 4);
            }
            17 => self.complete.send(r.data().to_vec()).unwrap(),
            _ => panic!("unexpected stream"),
        }
    }
    fn on_format_data_request(&mut self, _: FormatDataRequest) {
        panic!("unexpected format request")
    }
    fn on_format_data_response(&mut self, _: FormatDataResponse<'_>) {}
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

fn server(addr: std::net::SocketAddr, tls: tokio_rustls::TlsAcceptor, factory: Transfer) -> RdpServer {
    RdpServer::builder()
        .with_addr(addr)
        .with_tls(tls)
        .with_no_input()
        .with_display_handler(Display)
        .with_cliprdr_factory(Some(Box::new(factory)))
        .build()
}

async fn serve(factory: Transfer, hub: SharedHub) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let identity = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let cert = identity.cert.der().to_vec();
    let tls = tokio_rustls::TlsAcceptor::from(Arc::new(tls_config(&identity)));
    let mut server = server(addr, tls, factory);
    let mut m = profile(addr);
    m.enable_clipboard = true;
    let endpoint = Endpoint { id: Uuid::new_v4(), hub };
    let config = trusting(&m, cert);
    let (_view, viewports) = watch::channel(None);
    tokio::select! {
        r=async{server.run_connection(listener.accept().await.unwrap().0).await}=>panic!("{r:?}"),
        _=rsrdp_rdp::run(config,Default::default(),Some(endpoint),viewports,drop,drop)=>panic!("disconnected"),
    }
}

#[tokio::test]
async fn locked_transfer() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::tempdir().unwrap();
    let files = dir.path().join("sample.txt");
    std::fs::write(&files, b"abcdefgh").unwrap();
    let (complete, mut rx) = mpsc::unbounded_channel();
    let ready = Arc::new(tokio::sync::Barrier::new(2));
    let source = Transfer { files, ready, complete, source: true, events: None, lock: None };
    let target = Transfer { source: false, ..source.clone() };
    let hub = SharedHub::default();
    tokio::select! {
        _=serve(source,hub.clone())=>panic!(),
        _=serve(target,hub)=>panic!(),
        _=tokio::time::sleep(Duration::from_secs(8))=>panic!("transfer timed out"),
        bytes=async{[rx.recv().await.unwrap(),rx.recv().await.unwrap()].concat()}=>assert_eq!(bytes,b"abcdefgh")
    }
}
