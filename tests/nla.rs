//! Network Level Authentication (CredSSP), which real Windows hosts require by default.
use super::*;
use rsrdp_core::config::AuthPolicy;

async fn nla_server(
    listener: TcpListener,
    identity: &rcgen::CertifiedKey,
    domain: Option<String>,
    tx: mpsc::UnboundedSender<bool>,
) {
    let addr = listener.local_addr().unwrap();
    let tls = tokio_rustls::TlsAcceptor::from(Arc::new(tls_config(identity)));
    let mut server = RdpServer::builder()
        .with_addr(addr)
        .with_hybrid(tls, identity.key_pair.public_key_raw().to_vec())
        .with_input_handler(Recorder(tx))
        .with_display_handler(Display)
        .build();
    let credentials = Credentials { username: "test".into(), password: "test".into(), domain };
    server.set_credentials(Some(credentials));
    server.run_connection(listener.accept().await.unwrap().0).await.ok();
    std::future::pending::<()>().await;
}

/// Signs in and reports how the session ended, or `None` once it is interactive.
async fn sign_in(username: &str, password: &str) -> Option<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let identity = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let cert = identity.cert.der().to_vec();
    let mut m = profile(listener.local_addr().unwrap());
    m.auth_policy = AuthPolicy::NlaRequired;
    m.username = username.into();
    let domain = username.split_once('\\').map(|(domain, _)| domain.to_owned());
    let verify = Arc::new(move |der: &[u8], _: &str, _: &str| der == cert);
    let view = Viewport::default();
    let config = rsrdp_rdp::settings(&m, password.into(), verify, view).unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::select! {
        _ = nla_server(listener, &identity, domain, tx) => unreachable!(),
        end = session(config) => Some(end.unwrap_err()),
        _ = observe(rx) => None,
    }
}

#[tokio::test]
async fn network_level_authentication() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    timeout(Duration::from_secs(20), async {
        assert_eq!(sign_in("test", "test").await, None);
        assert_eq!(sign_in("CORP\\test", "test").await, None);
        let error = sign_in("test", "wrong").await.unwrap();
        println!("{error}");
        assert!(rsrdp_rdp::describe(&error).starts_with("Sign-in was rejected"), "{error}");
    })
    .await
    .unwrap();
}
