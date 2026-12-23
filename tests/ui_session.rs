//! Signing in, seeing the desktop, using it and saving its password, against a live RDP server that requires NLA.
use ironrdp_connector::DesktopSize;
use ironrdp_server::*;
use rsrdp_app::{State, app};
use rsrdp_core::config::MachineProfile;
use rsrdp_rdp::{Event, Input, Viewport};
use rune::{Env, KeyModifierState, Mods, PhysicalInput, PhysicalKeyCode, Runtime, WheelEvent};
use std::time::Instant;
use std::{sync::Arc, sync::mpsc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{Notify, watch},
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
        Ok(Box::new(Updates { sent: false }))
    }
}

/// One white square, then silence.
struct Updates {
    sent: bool,
}
#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Updates {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        if std::mem::replace(&mut self.sent, true) {
            std::future::pending::<()>().await;
        }
        let (side, stride) = (32.try_into().unwrap(), 128.try_into().unwrap());
        let data = vec![255; 4096].into();
        let bitmap = BitmapUpdate { x: 0, y: 0, width: side, height: side, format: PixelFormat::BgrA32, data, stride };
        Ok(Some(DisplayUpdate::Bitmap(bitmap)))
    }
}

struct Recorder(mpsc::Sender<String>);
impl RdpServerInputHandler for Recorder {
    fn keyboard(&mut self, event: KeyboardEvent) {
        let _ = self.0.send(format!("{event:?}"));
    }
    fn mouse(&mut self, event: MouseEvent) {
        let _ = self.0.send(format!("{event:?}"));
    }
}

fn tls(identity: &rcgen::CertifiedKey) -> tokio_rustls::TlsAcceptor {
    let cert = identity.cert.der().clone();
    let key = PrivatePkcs8KeyDer::from(identity.key_pair.serialize_der());
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions().unwrap();
    let config = config.with_no_client_auth().with_single_cert(vec![cert], key.into()).unwrap();
    tokio_rustls::TlsAcceptor::from(Arc::new(config))
}

async fn serve(
    listener: TcpListener,
    identity: rcgen::CertifiedKey,
    events: mpsc::Sender<String>,
    hang_up: Arc<Notify>,
) {
    let mut server = RdpServer::builder()
        .with_addr(listener.local_addr().unwrap())
        .with_hybrid(tls(&identity), identity.key_pair.public_key_raw().to_vec())
        .with_input_handler(Recorder(events))
        .with_display_handler(Display)
        .build();
    let credentials = Credentials { username: "test".into(), password: "test".into(), domain: None };
    server.set_credentials(Some(credentials));
    loop {
        let stream = listener.accept().await.unwrap().0;
        tokio::select! {
            _ = server.run_connection(stream) => {}
            () = hang_up.notified() => {}
        }
    }
}

/// A server on its own thread: its address, certificate and everything it is sent.
fn server() -> (std::net::SocketAddr, Vec<u8>, mpsc::Receiver<String>) {
    server_with(Arc::default())
}

/// Like [`server`], dropping the current connection whenever `hang_up` is notified.
fn server_with(hang_up: Arc<Notify>) -> (std::net::SocketAddr, Vec<u8>, mpsc::Receiver<String>) {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let identity = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let cert = identity.cert.der().to_vec();
    let (events, received) = mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async { serve(TcpListener::from_std(listener).unwrap(), identity, events, hang_up).await });
    });
    (addr, cert, received)
}

async fn connect(addr: std::net::SocketAddr, cert: Vec<u8>, connected: mpsc::Sender<Input>) {
    let mut m = MachineProfile::new(Uuid::nil(), Uuid::nil(), addr.ip().to_string());
    (m.port, m.enable_clipboard) = (addr.port(), false);
    m.username = "test".into();
    let verify = Arc::new(move |der: &[u8], _: &str, _: &str| der == cert);
    let config = rsrdp_rdp::settings(&m, "test".into(), verify, Viewport::default()).unwrap();
    let input = std::cell::OnceCell::new();
    let viewports = watch::channel(None);
    let ready = |sender: Input| assert!(input.set(sender).is_ok());
    let receive = |event| {
        if let Event::Connected = event {
            connected.send(input.get().unwrap().clone()).unwrap();
        }
    };
    rsrdp_rdp::run(config, Default::default(), None, viewports.1, ready, receive).await.unwrap();
}

/// A client connected to a loopback server, and everything the server is sent.
fn session() -> (Input, mpsc::Receiver<String>) {
    let (addr, cert, received) = server();
    let (connected, input) = mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(connect(addr, cert, connected));
    });
    (input.recv_timeout(Duration::from_secs(10)).expect("no connection"), received)
}

fn expect(rt: &mut Runtime<State>, events: &mpsc::Receiver<String>, wanted: &str) {
    rt.frame(0.016);
    let mut seen = Vec::new();
    while let Ok(event) = events.recv_timeout(Duration::from_secs(3)) {
        if event.contains(wanted) {
            return;
        }
        seen.push(event);
    }
    panic!("server never received {wanted}; got {seen:?}");
}

fn mouse(rt: &mut Runtime<State>, events: &mpsc::Receiver<String>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    expect(rt, events, "Move { x: 400, y: 300 }");
    rt.pointer_down(x, y);
    expect(rt, events, "button: Left, pressed: true");
    rt.pointer_up(x, y);
    expect(rt, events, "button: Left, pressed: false");
    rt.secondary_down(x, y);
    expect(rt, events, "button: Right, pressed: true");
    rt.secondary_up(x, y);
    expect(rt, events, "button: Right, pressed: false");
    let mut wheel = WheelEvent::default();
    (wheel.x, wheel.y, wheel.dy) = (x, y, -40.);
    rt.wheel_event(wheel);
    expect(rt, events, "Scroll");
}

fn key(rt: &mut Runtime<State>, key: PhysicalKeyCode, pressed: bool) {
    let mods = Mods::default();
    rt.physical_input(PhysicalInput::Key { key, mods, pressed, repeat: false, text: None, consumed_mods: mods });
}

#[test]
fn lock_keys_follow_this_computer() {
    let (input, events) = session();
    let mut rt = app().headless_runtime((1440., 900.), Env::new(false, 1.));
    rsrdp_app::split_scene(&mut rt.state);
    let id = Uuid::from_u128(10);
    rsrdp_app::attach(&mut rt.state, id, input);
    rt.frame(0.);
    click(&mut rt, &format!("desktop/{id}"));
    rt.set_key_modifier_state(KeyModifierState::default().with_num_lock(true));
    key(&mut rt, PhysicalKeyCode::Numpad4, true);
    expect(&mut rt, &events, "Synchronize(SynchronizeFlags(NUM_LOCK))");
    expect(&mut rt, &events, "Pressed { code: 75, extended: false,");
    rt.set_key_modifier_state(KeyModifierState::default());
    key(&mut rt, PhysicalKeyCode::Numpad6, true);
    expect(&mut rt, &events, "Synchronize(SynchronizeFlags(0x0))");
}

#[test]
fn input_reaches_the_server() {
    let (input, events) = session();
    let mut rt = app().headless_runtime((1440., 900.), Env::new(false, 1.));
    rsrdp_app::split_scene(&mut rt.state);
    let id = Uuid::from_u128(10);
    rsrdp_app::attach(&mut rt.state, id, input);
    rt.frame(0.);
    let center = rt.find(&format!("desktop/{id}")).unwrap();
    mouse(&mut rt, &events, center);
    key(&mut rt, PhysicalKeyCode::KeyA, true);
    expect(&mut rt, &events, "Pressed { code: 30, extended: false,");
    key(&mut rt, PhysicalKeyCode::ArrowLeft, true);
    expect(&mut rt, &events, "Pressed { code: 75, extended: true,");
    rt.physical_input(PhysicalInput::FocusLost);
    expect(&mut rt, &events, "Released { code: 30, extended: false,");
}

fn click(rt: &mut Runtime<State>, key: &str) {
    rt.frame(1.);
    rt.frame(1.);
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
}

fn wait_for(rt: &mut Runtime<State>, what: &str, done: impl Fn(&Runtime<State>) -> bool) {
    let start = Instant::now();
    while !done(rt) {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
        rt.frame(0.016);
    }
}

fn add_machine(rt: &mut Runtime<State>, address: std::net::SocketAddr) -> Uuid {
    click(rt, "empty/new");
    rt.state.fields = ["Lab", &address.to_string(), "test"].map(rune::TextEdit::new);
    click(rt, "save");
    rt.state.config.general.enable_shared_bridge_drive = false;
    rt.state.config.machines[0].id
}

#[test]
fn signs_in_and_shows_the_desktop() {
    let (address, _, _events) = server();
    let dir = tempfile::tempdir().unwrap();
    let mut rt = app().headless_runtime((960., 640.), Env::new(false, 1.));
    rt.state.load(dir.path().join("config.toml"));
    let id = add_machine(&mut rt, address);
    click(&mut rt, "connect");
    rt.state.fields[0] = rune::TextEdit::new("test").secure();
    click(&mut rt, "save");
    wait_for(&mut rt, "certificate prompt", |rt| rt.find("once").is_some());
    click(&mut rt, "once");
    wait_for(&mut rt, "desktop", |rt| rt.state.session(id).is_some_and(|(up, size)| up && size.0 > 0));
}

fn sign_in(rt: &mut Runtime<State>, password: &str) {
    rt.state.fields[0] = rune::TextEdit::new(password).secure();
    click(rt, "save");
}

fn remembers(rt: &Runtime<State>) -> bool {
    rt.state.config.machines[0].remember_password
}

fn disconnect(rt: &mut Runtime<State>, id: Uuid) {
    click(rt, "disconnect");
    wait_for(rt, "disconnect", |rt| rt.state.session(id).is_none());
}

fn submit_remembered(rt: &mut Runtime<State>, password: &str) {
    click(rt, "connect");
    click(rt, "remember");
    sign_in(rt, password);
}

fn rejected_password_is_not_saved(rt: &mut Runtime<State>, id: Uuid) {
    submit_remembered(rt, "wrong");
    wait_for(rt, "certificate prompt", |rt| rt.find("always").is_some());
    click(rt, "always");
    wait_for(rt, "rejection", |rt| rt.state.session(id).is_none());
    assert!(!remembers(rt));
    click(rt, "cancel");
}

fn reconnects_without_asking(rt: &mut Runtime<State>, id: Uuid) {
    click(rt, "connect");
    assert!(rt.find("field/0").is_none(), "asked for a saved password");
    wait_for(rt, "desktop", |rt| rt.state.session(id).is_some_and(|(up, _)| up));
    disconnect(rt, id);
}

fn forgetting_asks_again(rt: &mut Runtime<State>) {
    click(rt, "detail/machine-menu");
    click(rt, "options");
    click(rt, "forget");
    click(rt, "connect");
    assert!(!remembers(rt) && rt.find("field/0").is_some());
}

#[test]
fn saves_the_password_only_once_it_works() {
    let (address, _, _events) = server();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut rt = app().headless_runtime((960., 640.), Env::new(false, 1.));
    rt.state.load(path.clone());
    let id = add_machine(&mut rt, address);
    rejected_password_is_not_saved(&mut rt, id);
    submit_remembered(&mut rt, "test");
    wait_for(&mut rt, "saved password", remembers);
    disconnect(&mut rt, id);
    reconnects_without_asking(&mut rt, id);
    let mut saved = State::default();
    saved.load(path);
    assert!(saved.config.machines[0].remember_password);
    forgetting_asks_again(&mut rt);
}

/// Connects a new machine through the dialogs and waits for its desktop.
fn open_session(rt: &mut Runtime<State>, address: std::net::SocketAddr) -> Uuid {
    let id = add_machine(rt, address);
    click(rt, "connect");
    sign_in(rt, "test");
    wait_for(rt, "certificate prompt", |rt| rt.find("once").is_some());
    click(rt, "once");
    wait_for(rt, "desktop", |rt| rt.state.session(id).is_some_and(|(up, size)| up && size.0 > 0));
    rt.frame(1.);
    id
}

fn point_at(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_move(x, y);
    rt.frame(0.016);
}

fn shortcuts_follow_the_pointer(rt: &mut Runtime<State>, events: &mpsc::Receiver<String>, id: Uuid) {
    let desktop = format!("desktop/{id}");
    point_at(rt, "sidebar/add-machine");
    assert!(!rt.inhibits_shortcuts(), "captured with the pointer on the machine list");
    point_at(rt, &desktop);
    assert!(rt.inhibits_shortcuts());
    super_key_reaches_the_server(rt, events);
    rt.pointer_leave();
    rt.frame(0.016);
    assert!(!rt.inhibits_shortcuts(), "captured with the pointer outside the window");
}

/// Leaving releases what is held, keeps typing remote and leaves Super to this computer.
fn leaving_releases_held_keys(rt: &mut Runtime<State>, events: &mpsc::Receiver<String>, id: Uuid) {
    point_at(rt, &format!("desktop/{id}"));
    key(rt, PhysicalKeyCode::ShiftLeft, true);
    expect(rt, events, "Pressed { code: 42,");
    point_at(rt, "sidebar/add-machine");
    expect(rt, events, "Released { code: 42,");
    key(rt, PhysicalKeyCode::SuperLeft, true);
    key(rt, PhysicalKeyCode::KeyA, true);
    rt.frame(0.016);
    let mut next = std::iter::from_fn(|| events.recv_timeout(Duration::from_secs(3)).ok());
    let next = next.find(|event| !event.starts_with("Synchronize")).unwrap();
    assert!(next.contains("Pressed { code: 30,"), "Super was forwarded: {next}");
    key(rt, PhysicalKeyCode::KeyA, false);
}

fn background_window_keeps_shortcuts(rt: &mut Runtime<State>, id: Uuid) {
    let desktop = format!("desktop/{id}");
    point_at(rt, &desktop);
    rt.window_focus(false);
    rt.frame(0.016);
    point_at(rt, "sidebar/add-machine");
    point_at(rt, &desktop);
    assert!(!rt.inhibits_shortcuts(), "captured in the background");
    rt.window_focus(true);
    rt.frame(0.016);
    assert!(rt.inhibits_shortcuts());
}

fn super_key_reaches_the_server(rt: &mut Runtime<State>, events: &mpsc::Receiver<String>) {
    key(rt, PhysicalKeyCode::SuperLeft, true);
    expect(rt, events, "Pressed { code: 91, extended: true,");
    key(rt, PhysicalKeyCode::SuperLeft, false);
    expect(rt, events, "Released { code: 91, extended: true,");
}

fn leaving_the_desktop_returns_the_keyboard(rt: &mut Runtime<State>, id: Uuid) {
    click(rt, "sidebar/add-machine");
    assert!(!rt.inhibits_shortcuts(), "captured while a dialog is open");
    click(rt, "cancel");
    click(rt, &format!("desktop/{id}"));
    assert!(rt.inhibits_shortcuts());
}

fn chord(rt: &mut Runtime<State>, key: PhysicalKeyCode) {
    let mods = Mods { ctrl: true, alt: true, ..Mods::default() };
    for pressed in [true, false] {
        rt.physical_input(PhysicalInput::Key { key, mods, pressed, repeat: false, text: None, consumed_mods: mods });
        rt.frame(1.);
    }
}

fn client_chords_work_like_mstsc(rt: &mut Runtime<State>, events: &mpsc::Receiver<String>, id: Uuid) {
    point_at(rt, &format!("desktop/{id}"));
    for trigger in [PhysicalKeyCode::Insert, PhysicalKeyCode::End] {
        chord(rt, trigger);
        expect(rt, events, "Pressed { code: 83, extended: true,");
    }
    chord(rt, PhysicalKeyCode::Enter);
    assert!(rt.find("sidebar/add-machine").is_none(), "not fullscreen");
    chord(rt, PhysicalKeyCode::Enter);
    assert!(rt.find("sidebar/add-machine").is_some(), "still fullscreen");
    key(rt, PhysicalKeyCode::KeyB, true);
    expect(rt, events, "Pressed { code: 48,");
}

fn fullscreen_hides_the_machines(rt: &mut Runtime<State>) {
    click(rt, "fullscreen");
    rt.frame(1.);
    rt.pointer_move(600., 400.);
    rt.frame(0.016);
    assert!(rt.find("sidebar/add-machine").is_none() && rt.inhibits_shortcuts());
    let mods = Mods { ctrl: true, alt: true, ..Mods::default() };
    let (pressed, key) = (true, PhysicalKeyCode::Home);
    rt.physical_input(PhysicalInput::Key { key, mods, pressed, repeat: false, text: None, consumed_mods: mods });
    rt.frame(1.);
    assert!(rt.find("sidebar/add-machine").is_some() && !rt.inhibits_shortcuts());
}

#[test]
fn desktop_opens_in_the_main_window_and_takes_the_super_key() {
    let (address, _, events) = server();
    let dir = tempfile::tempdir().unwrap();
    let mut rt = app().headless_runtime((1200., 800.), Env::new(false, 1.));
    rt.state.load(dir.path().join("config.toml"));
    let id = open_session(&mut rt, address);
    assert!(rt.find("sidebar/add-machine").is_some() && rt.find(&format!("desktop/{id}")).is_some());
    shortcuts_follow_the_pointer(&mut rt, &events, id);
    leaving_releases_held_keys(&mut rt, &events, id);
    background_window_keeps_shortcuts(&mut rt, id);
    client_chords_work_like_mstsc(&mut rt, &events, id);
    leaving_the_desktop_returns_the_keyboard(&mut rt, id);
    fullscreen_hides_the_machines(&mut rt);
    disconnect(&mut rt, id);
    assert!(rt.find("connect").is_some() && !rt.inhibits_shortcuts());
    assert!(rt.find(&format!("tab/{id}")).is_none(), "disconnecting closes the tab");
}

#[test]
fn a_dropped_session_returns_the_keyboard() {
    let hang_up = Arc::new(Notify::new());
    let (address, _, _events) = server_with(hang_up.clone());
    let dir = tempfile::tempdir().unwrap();
    let mut rt = app().headless_runtime((1200., 800.), Env::new(false, 1.));
    rt.state.load(dir.path().join("config.toml"));
    let id = open_session(&mut rt, address);
    point_at(&mut rt, &format!("desktop/{id}"));
    assert!(rt.inhibits_shortcuts());
    hang_up.notify_one();
    wait_for(&mut rt, "disconnect", |rt| rt.state.session(id).is_none());
    rt.frame(1.);
    rt.frame(1.);
    assert!(!rt.inhibits_shortcuts(), "shortcuts stay captured with no desktop on screen");
    assert!(rt.find(&format!("tab/{id}")).is_some() && rt.find("close-tab").is_some(), "a drop keeps the tab");
}

#[test]
fn split_view_captures_only_the_pane_with_keyboard_and_pointer() {
    let mut rt = app().headless_runtime((1440., 900.), Env::new(false, 1.));
    rsrdp_app::split_scene(&mut rt.state);
    let [left, right] = [10, 20].map(|id| format!("desktop/{}", Uuid::from_u128(id)));
    rt.frame(1.);
    rt.frame(1.);
    point_at(&mut rt, &left);
    assert!(rt.inhibits_shortcuts());
    point_at(&mut rt, &right);
    assert!(!rt.inhibits_shortcuts(), "captured for a pane without the keyboard");
    click(&mut rt, &right);
    assert!(rt.inhibits_shortcuts());
}

/// Adds a second machine to the profile and connects it.
fn open_second_session(rt: &mut Runtime<State>, address: std::net::SocketAddr) -> Uuid {
    click(rt, "sidebar/add-machine");
    click(rt, "new-machine");
    rt.state.fields = ["Second", &address.to_string(), "test"].map(rune::TextEdit::new);
    click(rt, "save");
    let id = rt.state.config.machines[1].id;
    connect_and_trust(rt, id);
    id
}

fn connect_and_trust(rt: &mut Runtime<State>, id: Uuid) {
    click(rt, "connect");
    trust_after_sign_in(rt, id);
}

fn trust_after_sign_in(rt: &mut Runtime<State>, id: Uuid) {
    sign_in(rt, "test");
    wait_for(rt, "certificate prompt", |rt| rt.find("once").is_some());
    click(rt, "once");
    wait_for(rt, "desktop", |rt| rt.state.session(id).is_some_and(|(up, size)| up && size.0 > 0));
}

fn start(path: &std::path::Path) -> Runtime<State> {
    let mut rt = app().headless_runtime((1200., 800.), Env::new(false, 1.));
    rt.state.load(path.to_owned());
    rt
}

/// Two sessions, the first looked at last; then the window is closed.
fn close_with_two_tabs(path: &std::path::Path) -> [Uuid; 2] {
    let hang_up = Arc::new(Notify::new());
    let (first, second) = (server_with(hang_up.clone()), server());
    let mut rt = start(path);
    let a = open_session(&mut rt, first.0);
    let b = open_second_session(&mut rt, second.0);
    click(&mut rt, &format!("tab/{a}"));
    rt.request_close();
    hang_up.notify_one();
    [a, b]
}

#[test]
fn tabs_return_and_only_the_last_one_looked_at_reconnects() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let [a, b] = close_with_two_tabs(&path);
    let mut saved = State::default();
    saved.load(path.clone());
    assert_eq!(saved.config.general.open_tabs, [b, a]);
    let mut rt = start(&path);
    rt.state.resume();
    rt.frame(1.);
    assert!(rt.find("field/0").is_some(), "the last tab signs in by itself");
    trust_after_sign_in(&mut rt, a);
    click(&mut rt, &format!("tab/{b}"));
    assert!(rt.find("connect").is_some() && rt.state.session(b).is_none(), "the other tab waits");
    click(&mut rt, "close-tab");
    assert!(rt.find(&format!("tab/{b}")).is_none() && rt.find(&format!("tab/{a}")).is_some());
}
