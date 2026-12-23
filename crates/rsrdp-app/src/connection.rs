//! Opening a session: sign-in, the network thread, certificate prompts and how it ends.
use super::{Failure, Panel, State, clipboard, tabs, workspace::Session};
use rsrdp_core::{
    certs::{KnownHostsStore, Trust, fingerprint},
    config::MachineProfile,
};
use rsrdp_platform::{credentials, paths};
use rsrdp_rdp::{self as rdp, DesktopUpdate, Event, Screen, Viewport};
use rune::{AppHandle, Pixels, Tx};
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    time::Duration,
};
use tokio::sync::watch;
use uuid::Uuid;

type Verifier = dyn Fn(&[u8], &str, &str) -> bool + Send + Sync;

pub struct Challenge {
    pub endpoint: String,
    der: Vec<u8>,
    pub changed: bool,
    reply: mpsc::Sender<bool>,
}

impl Challenge {
    pub fn fingerprint(&self) -> String {
        fingerprint(&self.der)
    }
}

/// Shows the machine's session, or opens one. It connects with the saved password, and asks for
/// one if there is none or the last attempt failed.
pub fn login(s: &mut State) {
    if s.fixture {
        return;
    }
    let Some(m) = s.machine() else { return };
    let id = m.id;
    if s.desktop.sessions.contains_key(&id) {
        return s.desktop.select(id);
    }
    let failed = s.failure.as_ref().is_some_and(|f| f.machine == id);
    if m.remember_password && !failed {
        start(s, Secret::Saved);
    } else {
        s.open(Panel::Login);
    }
}

/// Saves a username edited in the sign-in dialog.
fn remember_username(s: &mut State) {
    let username = s.fields[1].text.trim().to_owned();
    let Some(m) = s.config.machines.get_mut(s.selected) else { return };
    if username.is_empty() || m.username == username {
        return;
    }
    m.username = username;
    s.persist();
}

/// Submits the sign-in dialog. An empty password means the saved one.
pub fn connect(s: &mut State) {
    remember_username(s);
    let password = s.fields[0].text.to_string();
    let Some(m) = s.machine() else { return };
    let (id, saved, remember) = (m.id, m.remember_password, s.remember);
    if saved && !remember {
        forget_password(s, id);
    }
    if saved && remember && password.is_empty() {
        return start(s, Secret::Saved);
    }
    start(s, Secret::Typed { password, remember });
}

fn start(s: &mut State, secret: Secret) {
    let Some(mut m) = s.machine().cloned() else { return };
    let Some(job) = prepare(s, &mut m, secret) else { return };
    s.open(Panel::Closed);
    s.message = format!("Connecting to {}…", job.machine.display_name);
    s.desktop.select(job.machine.id);
    std::thread::spawn(move || job.spawned());
}

/// Where a session's password comes from.
enum Secret {
    Saved,
    Typed { password: String, remember: bool },
}

impl Secret {
    /// The password to sign in with, and the one to store once that works.
    fn reveal(self, id: Uuid) -> Result<(String, Option<String>), String> {
        match self {
            Self::Saved => match credentials::load(id) {
                Ok(password) => Ok((password, None)),
                Err(e) => Err(format!("Couldn't read the saved password: {e}")),
            },
            Self::Typed { password, remember } => {
                let keep = remember.then(|| password.clone());
                Ok((password, keep))
            }
        }
    }
}

/// Stores a password that just worked, without blocking the session or the UI.
fn store_password(ui: AppHandle<State>, id: Uuid, password: String) {
    std::thread::spawn(move || {
        let result = credentials::save(id, &password);
        ui.update(move |s, _| stored(s, id, result));
    });
}

fn stored(s: &mut State, id: Uuid, result: Result<(), String>) {
    if let Err(e) = result {
        s.message = format!("Couldn't save the password: {e}");
        return;
    }
    set_remembered(s, id, true);
    if s.message.is_empty() {
        s.message = "Password saved".into();
    }
}

fn set_remembered(s: &mut State, id: Uuid, remember: bool) {
    let Some(m) = s.config.machines.iter_mut().find(|m| m.id == id) else { return };
    if m.remember_password != remember {
        m.remember_password = remember;
        s.persist();
    }
}

/// Stops using a machine's saved password and deletes it from the keyring.
pub fn forget_password(s: &mut State, id: Uuid) {
    set_remembered(s, id, false);
    let Some(ui) = s.handle.clone() else { return };
    std::thread::spawn(move || {
        if let Err(e) = credentials::forget(id) {
            ui.update(move |s, _| s.message = format!("Couldn't delete the saved password: {e}"));
        }
    });
}

struct Job {
    ui: AppHandle<State>,
    machine: MachineProfile,
    secret: Secret,
    known_hosts: PathBuf,
    peer: Option<rdp::clipboard::Endpoint>,
    viewports: watch::Receiver<Option<Viewport>>,
    frames: Frames,
}

/// Registers the session and collects what its network thread needs.
fn prepare(s: &mut State, m: &mut MachineProfile, secret: Secret) -> Option<Job> {
    let (ui, file) = (s.handle.clone()?, s.file.clone()?);
    m.mount_transfer_bridge &= s.config.general.enable_shared_bridge_drive;
    let session = Session::new(m);
    let viewports = session.viewport.subscribe();
    let frames = Frames::new(m.id, &session);
    s.desktop.sessions.insert(m.id, session);
    let shared = m.enable_clipboard && (s.direct || !cfg!(windows));
    let peer = shared.then(|| rdp::clipboard::Endpoint { id: m.id, hub: s.hub.clone() });
    let known_hosts = file.with_file_name("known_hosts.toml");
    Some(Job { ui, machine: m.clone(), secret, known_hosts, peer, viewports, frames })
}

impl Job {
    fn spawned(self) {
        let (ui, id) = (self.ui.clone(), self.machine.id);
        let result = self.run();
        ui.update(move |s, tx| ended(s, id, result, tx));
    }

    fn run(self) -> Result<(), String> {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
        runtime.map_err(|e| e.to_string())?.block_on(self.session())
    }

    async fn session(mut self) -> Result<(), String> {
        let view = self.first_layout().await;
        let mut drives = Default::default();
        rsrdp_platform::drives::prepare(&self.machine, &mut drives)?;
        let verify = self.verifier();
        let (password, keep) = self.secret.reveal(self.machine.id)?;
        let config = rdp::settings(&self.machine, password, verify, view).map_err(|e| format!("{e:#}"))?;
        let (ui, ready, frames, id) = (self.ui.clone(), self.ui, self.frames, self.machine.id);
        rdp::run(
            config,
            drives,
            self.peer,
            self.viewports,
            move |input| ready.update(move |s, _| attach(s, id, input)),
            receiver(ui, frames, keep),
        )
        .await
    }

    /// Waits for the window to report its size, so the desktop opens at it without a resize.
    async fn first_layout(&mut self) -> Viewport {
        if self.machine.scaling == rsrdp_core::config::ScalingConfig::Dynamic {
            let _ = tokio::time::timeout(Duration::from_secs(1), self.viewports.wait_for(Option::is_some)).await;
        }
        self.viewports.borrow_and_update().unwrap_or_default()
    }

    fn verifier(&self) -> Arc<Verifier> {
        let (ui, path) = (self.ui.clone(), self.known_hosts.clone());
        let target = rdp::endpoint(&self.machine);
        Arc::new(move |der: &[u8], _: &str, _: &str| verify(&ui, &target, &path, der))
    }
}

/// Hands an open session the channel its input is sent through.
pub fn attach(s: &mut State, id: Uuid, input: rdp::Input) {
    if let Some(session) = s.desktop.sessions.get_mut(&id) {
        session.input = Some(input);
    }
}

fn connected(s: &mut State, id: Uuid) {
    s.failure.take_if(|f| f.machine == id);
    if let Some(m) = s.config.machines.iter().find(|m| m.id == id) {
        s.message = format!("Connected to {}", m.display_name);
    }
    if let Some(session) = s.desktop.sessions.get_mut(&id) {
        session.connected = true;
        tabs::open(s, id);
        clipboard::sync(s);
    }
}

fn ended(s: &mut State, id: Uuid, result: Result<(), String>, tx: &mut Tx) {
    s.desktop.remove(id);
    if s.desktop.fullscreen && !s.showing() {
        s.desktop.leave_fullscreen(tx);
    }
    s.challenge = None;
    s.message = "Disconnected".into();
    if let Err(detail) = result {
        fail(s, Failure { machine: id, detail });
    }
}

fn fail(s: &mut State, failure: Failure) {
    s.message = rdp::describe(&failure.detail).into();
    s.open(Panel::Failed);
    s.failure = Some(failure);
    if let Some(handle) = &s.handle {
        handle.focus();
    }
}

fn verify(ui: &AppHandle<State>, endpoint: &str, path: &std::path::Path, der: &[u8]) -> bool {
    let mut raw = String::new();
    let store = match paths::load(path, &mut raw) {
        Ok(()) => KnownHostsStore::parse(&raw).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(KnownHostsStore::default()),
        _ => None,
    };
    let Some(store) = store else { return false };
    let trust = store.evaluate(endpoint, der);
    if trust == Trust::Match {
        return true;
    }
    let (reply, rx) = mpsc::channel();
    let challenge = Challenge { endpoint: endpoint.into(), der: der.into(), changed: trust == Trust::Changed, reply };
    ui.update(move |s, _| ask(s, challenge));
    rx.recv_timeout(Duration::from_secs(60)).unwrap_or(false)
}

fn ask(s: &mut State, challenge: Challenge) {
    if s.challenge.is_none() {
        s.open(Panel::Trust);
        s.challenge = Some(challenge);
    }
}

pub fn answer(s: &mut State, remember: bool) {
    let Some(c) = s.challenge.take() else { return };
    let accepted = !remember || save_trust(s, &c).is_ok();
    let _ = c.reply.send(accepted);
    s.open(Panel::Closed);
}

fn save_trust(s: &State, c: &Challenge) -> Result<(), String> {
    let path = s.file.as_ref().ok_or("No profile")?.with_file_name("known_hosts.toml");
    let mut raw = String::new();
    let mut store = match paths::load(&path, &mut raw) {
        Ok(()) => KnownHostsStore::parse(&raw).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => KnownHostsStore::default(),
        Err(e) => return Err(e.to_string()),
    };
    store.trust(&c.endpoint, &c.der);
    paths::save(&path, &store.encode().map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Delivers decoded frames from the network thread straight to the GPU surface.
struct Frames {
    id: Uuid,
    screen: Arc<parking_lot::Mutex<Screen>>,
    pixels: Pixels,
}

impl Frames {
    fn new(id: Uuid, session: &Session) -> Self {
        Self { id, screen: session.screen.clone(), pixels: session.pixels.clone() }
    }

    fn apply(&self, ui: &AppHandle<State>, update: &DesktopUpdate) {
        let (width, height) = (update.width().get(), update.height().get());
        let mut screen = self.screen.lock();
        let resized = (screen.width, screen.height) != (width, height);
        screen.apply(update);
        self.pixels.update_rects(width.into(), height.into(), &screen.rgba, &[Screen::rect(update)]);
        drop(screen);
        let id = self.id;
        if resized {
            ui.update(move |s, _| set_size(s, id, (width, height)));
        }
    }
}

fn set_size(s: &mut State, id: Uuid, size: (u16, u16)) {
    if let Some(session) = s.desktop.sessions.get_mut(&id) {
        session.size = size;
    }
}

fn receiver(ui: AppHandle<State>, frames: Frames, mut keep: Option<String>) -> impl FnMut(Event) {
    move |event| {
        if matches!(event, Event::Connected)
            && let Some(password) = keep.take()
        {
            store_password(ui.clone(), frames.id, password);
        }
        receive(&ui, &frames, event);
    }
}

fn receive(ui: &AppHandle<State>, frames: &Frames, event: Event) {
    let id = frames.id;
    match event {
        Event::DesktopUpdate(update) => frames.apply(ui, &update),
        Event::Connected => ui.update(move |s, _| connected(s, id)),
        _ => {}
    }
}
