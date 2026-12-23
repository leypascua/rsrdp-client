use ironrdp_client::config::Config;
use ironrdp_connector::DesktopSize;
use ironrdp_server::*;
use rsrdp_core::config::{AuthPolicy, MachineProfile};
use rsrdp_rdp::{
    Command, Event, Input, Screen, Viewport,
    input::{Database, MousePosition, Operation, Scancode},
};
use std::{sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{mpsc, watch},
    time::timeout,
};
use tokio_rustls::rustls::{self, pki_types::PrivatePkcs8KeyDer};
use uuid::Uuid;

struct Display;
#[async_trait::async_trait]
impl RdpServerDisplay for Display {
    async fn size(&mut self) -> DesktopSize {
        DesktopSize { width: 800, height: 600 }
    }
    async fn updates(&mut self, _: DisplayContext) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        Ok(Box::new(Display))
    }
}

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Display {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        tokio::time::sleep(Duration::from_millis(80)).await;
        let bitmap = BitmapUpdate {
            x: 0,
            y: 0,
            width: 32.try_into().unwrap(),
            height: 32.try_into().unwrap(),
            format: PixelFormat::BgrA32,
            data: vec![255; 4096].into(),
            stride: 128.try_into().unwrap(),
        };
        Ok(Some(DisplayUpdate::Bitmap(bitmap)))
    }
}

struct Recorder(mpsc::UnboundedSender<bool>);
impl RdpServerInputHandler for Recorder {
    fn keyboard(&mut self, _: KeyboardEvent) {
        let _ = self.0.send(true);
    }
    fn mouse(&mut self, _: MouseEvent) {
        let _ = self.0.send(false);
    }
}

fn send_input(input: &Input) {
    let code = Scancode::from_u16(0x1e);
    let ops =
        [Operation::KeyPressed(code), Operation::KeyReleased(code), Operation::MouseMove(MousePosition { x: 5, y: 5 })];
    input.try_send(Command::FastPath(Database::new().apply(ops))).unwrap();
}

fn profile(addr: std::net::SocketAddr) -> MachineProfile {
    let mut m = MachineProfile::new(Uuid::nil(), Uuid::nil(), addr.ip().to_string());
    m.port = addr.port();
    m.auth_policy = AuthPolicy::NlaOrTls;
    m.enable_clipboard = false;
    m.username = "test".into();
    m
}
/// Runs a session, clicking and typing once a white frame has been composited.
async fn session(config: Config) -> Result<(), String> {
    let input = std::cell::OnceCell::new();
    let mut screen = Screen::default();
    let view = watch::channel(None);
    rsrdp_rdp::run(
        config,
        Default::default(),
        None,
        view.1,
        |sender| assert!(input.set(sender).is_ok()),
        |event| {
            let Event::DesktopUpdate(update) = event else { return };
            screen.apply(&update);
            if screen.rgba.as_chunks::<4>().0.contains(&[255; 4]) {
                send_input(input.get().unwrap());
            }
        },
    )
    .await
}

fn trusting(m: &MachineProfile, cert: Vec<u8>) -> Config {
    let verify = Arc::new(move |der: &[u8], _: &str, _: &str| der == cert);
    let view = Viewport::default();
    rsrdp_rdp::settings(m, "test".into(), verify, view).unwrap()
}

mod clipboard;
mod nla;
mod resize;
mod transfer;

async fn observe(mut rx: mpsc::UnboundedReceiver<bool>) {
    let (mut mouse, mut key) = (false, false);
    while !mouse || !key {
        if rx.recv().await.unwrap() {
            key = true;
        } else {
            mouse = true;
        }
    }
}

fn tls_config(identity: &rcgen::CertifiedKey) -> rustls::ServerConfig {
    let cert = identity.cert.der().clone();
    let key = PrivatePkcs8KeyDer::from(identity.key_pair.serialize_der());
    rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key.into())
        .unwrap()
}

async fn round_trip() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let identity = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let cert = identity.cert.der();
    let tls = tls_config(&identity);
    let (tx, rx) = mpsc::unbounded_channel();
    let mut server = RdpServer::builder()
        .with_addr(addr)
        .with_tls(tokio_rustls::TlsAcceptor::from(Arc::new(tls)))
        .with_input_handler(Recorder(tx))
        .with_display_handler(Display)
        .build();
    tokio::select! {
        result=async {server.run_connection(listener.accept().await.unwrap().0).await}=>panic!("{result:?}"),
        end=session(trusting(&profile(addr),cert.to_vec()))=>panic!("client stopped early: {end:?}"),
        _=observe(rx)=>{}
    }
}

#[tokio::test]
async fn two_sessions() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    timeout(Duration::from_secs(15), async {
        tokio::join!(round_trip(), round_trip());
    })
    .await
    .unwrap();
}
