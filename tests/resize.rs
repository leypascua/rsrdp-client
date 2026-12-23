//! Live dynamic resize: the server applies it in place, without reconnecting.
use super::*;
use ironrdp_displaycontrol::pdu::DisplayControlMonitorLayout;
use std::sync::Mutex;

#[derive(Clone)]
struct Sized(Arc<Mutex<(DesktopSize, bool)>>);

#[async_trait::async_trait]
impl RdpServerDisplay for Sized {
    async fn size(&mut self) -> DesktopSize {
        self.0.lock().unwrap().0
    }
    async fn updates(&mut self, _: DisplayContext) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        Ok(Box::new(self.clone()))
    }
    fn request_layout(&mut self, layout: DisplayControlMonitorLayout) {
        let (width, height) = layout.desktop_size();
        *self.0.lock().unwrap() = (DesktopSize { width: width as u16, height: height as u16 }, true);
    }
}

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Sized {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let (size, changed) = {
            let mut state = self.0.lock().unwrap();
            (state.0, std::mem::take(&mut state.1))
        };
        if changed {
            return Ok(Some(DisplayUpdate::Resize(size)));
        }
        Display.next_update().await
    }
}

async fn resizing_server(listener: TcpListener, identity: &rcgen::CertifiedKey, mut drawn: mpsc::Receiver<()>) {
    let tls = tokio_rustls::TlsAcceptor::from(Arc::new(tls_config(identity)));
    let size = DesktopSize { width: 800, height: 600 };
    let mut server = RdpServer::builder()
        .with_addr(listener.local_addr().unwrap())
        .with_tls(tls)
        .with_no_input()
        .with_display_handler(Sized(Arc::new(Mutex::new((size, false)))))
        .build();
    let events = server.event_sender().clone();
    let logon = async {
        drawn.recv().await;
        events.send(ServerEvent::LogonCompleted).unwrap();
        std::future::pending::<()>().await
    };
    let serve = async { server.run_connection(listener.accept().await.unwrap().0).await };
    tokio::select! { r = serve => panic!("{r:?}"), _ = logon => {} }
}

/// Resizes the view after the first frame and returns once a frame of the new size arrives.
async fn resize_view(config: Config, drawn: mpsc::Sender<()>) -> Duration {
    let (view, viewports) = watch::channel(None);
    let done = tokio::sync::Notify::new();
    let mut started = None;
    let run = rsrdp_rdp::run(config, Default::default(), None, viewports, drop, |event| match event {
        Event::DesktopUpdate(u) if u.width().get() == 1024 && u.height().get() == 768 => done.notify_one(),
        Event::DesktopUpdate(_) if started.is_none() => {
            started = Some(std::time::Instant::now());
            view.send_replace(Some(Viewport { width: 1024, height: 768, scale: 100 }));
            drawn.try_send(()).unwrap();
        }
        Event::DisplayResizeFallback(reason) => panic!("reconnected: {reason:?}"),
        _ => {}
    });
    tokio::select! { end = run => panic!("{end:?}"), _ = done.notified() => {} }
    started.unwrap().elapsed()
}

#[tokio::test]
async fn resizes_in_place() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let identity = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let mut m = profile(listener.local_addr().unwrap());
    m.enable_clipboard = false;
    let cert = identity.cert.der().to_vec();
    let verify = Arc::new(move |der: &[u8], _: &str, _: &str| der == cert);
    let view = Viewport { width: 800, height: 600, scale: 100 };
    let config = rsrdp_rdp::settings(&m, "test".into(), verify, view).unwrap();
    let (drawn, waiting) = mpsc::channel(1);
    let elapsed = timeout(Duration::from_secs(8), async {
        tokio::select! {
            _ = resizing_server(listener, &identity, waiting) => unreachable!(),
            elapsed = resize_view(config, drawn) => elapsed,
        }
    });
    let elapsed = elapsed.await.expect("resize did not complete");
    println!("resized in {elapsed:?}");
    assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
}
