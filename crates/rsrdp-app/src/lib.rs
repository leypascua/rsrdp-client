mod clipboard;
mod connection;
pub use connection::attach;
mod hub;
mod input;
mod modals;
mod scenes;
pub use scenes::split as split_scene;
mod tabs;
mod theme;
mod window;
pub use window::saved as saved_window;
mod workspace;
use rsrdp_core::config::{AppConfig, MachineProfile, WindowState};
use rsrdp_platform::paths;
use rune::{App, TextEdit};
use std::path::PathBuf;

#[derive(Default, Clone, Copy, PartialEq)]
enum Panel {
    #[default]
    Closed,
    Add,
    Group,
    Rename,
    Machine,
    Edit,
    Menu,
    Folders,
    Sessions,
    Login,
    Options,
    Trust,
    Failed,
}

/// Why the last session to a machine ended.
struct Failure {
    machine: uuid::Uuid,
    detail: String,
}

#[derive(Default)]
pub struct State {
    remember: bool,
    hub: rsrdp_rdp::clipboard::SharedHub,
    /// Windows only: the session copies to and from other sessions rather than this computer.
    direct: bool,
    /// A session's copy waiting for the window to have focus, to go on the local clipboard.
    unwritten: Option<rune::ClipboardOffer>,
    /// Where files copied in a session are received.
    staging: Option<PathBuf>,
    desktop: workspace::Desktop,
    handle: Option<rune::AppHandle<State>>,
    challenge: Option<connection::Challenge>,
    failure: Option<Failure>,
    pub config: AppConfig,
    selected: usize,
    group: usize,
    panel: Panel,
    pub fields: [TextEdit; 3],
    file: Option<PathBuf>,
    message: String,
    fixture: bool,
    active: Vec<usize>,
    /// The window size or the tabs changed since they were last written to the profile.
    unsaved: bool,
}

impl State {
    /// `(connected, remote desktop size)` of the machine's open session.
    pub fn session(&self, id: uuid::Uuid) -> Option<(bool, (u16, u16))> {
        self.desktop.sessions.get(&id).map(|v| (v.connected, v.size))
    }
    fn machine(&self) -> Option<&MachineProfile> {
        self.config.machines.get(self.selected)
    }
    /// Whether the selected machine's desktop is what the window shows.
    fn showing(&self) -> bool {
        self.machine().is_some_and(|m| self.desktop.sessions.contains_key(&m.id))
    }
    fn open(&mut self, panel: Panel) {
        if panel != Panel::Trust {
            self.challenge = None;
        }
        self.panel = panel;
        self.fields = std::array::from_fn(|_| TextEdit::new(""));
        self.fill();
    }
    /// Prefills the dialog that was just opened.
    fn fill(&mut self) {
        match self.panel {
            Panel::Login => {
                self.remember = self.machine().is_some_and(|m| m.remember_password);
                let username = self.machine().map_or("", |m| &m.username);
                self.fields = [TextEdit::new("").secure(), TextEdit::new(username), TextEdit::new("")];
            }
            Panel::Rename => self.fields[0] = TextEdit::new(&self.config.groups[self.group].name),
            Panel::Edit => {
                if let Some(m) = self.machine() {
                    self.fields = [&m.display_name, &m.address(), &m.username].map(TextEdit::new);
                }
            }
            _ => {}
        }
    }
    pub fn load(&mut self, path: PathBuf) {
        let mut raw = String::new();
        match paths::load(&path, &mut raw) {
            Ok(()) => match AppConfig::parse(&raw) {
                Ok(config) => self.config = config,
                Err(e) => {
                    self.message = e.to_string();
                    return;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                self.message = e.to_string();
                return;
            }
        }
        self.file = Some(path);
        if raw.is_empty() {
            self.commit();
        }
    }
    fn commit(&mut self) {
        self.open(Panel::Closed);
        self.persist();
    }
    fn persist(&mut self) {
        let Some(path) = &self.file else { return };
        self.message = match self.config.encode() {
            Ok(raw) => paths::save(path, &raw).err().map(|e| e.to_string()).unwrap_or_default(),
            Err(e) => e.to_string(),
        };
    }
    fn startup(&mut self) {
        if self.fixture {
            return;
        }
        let mut dirs = None;
        if let Err(e) = paths::resolve(&mut dirs) {
            self.message = e.to_string();
        }
        if let Some(dirs) = dirs {
            self.load(dirs.config);
            clipboard::start(self);
            self.resume();
        }
    }
    /// Brings back last run's tabs by reconnecting the one last looked at.
    pub fn resume(&mut self) {
        tabs::resume(self);
    }
}

pub fn app() -> App<State> {
    app_at(None)
}

/// The app, its window reopened as it was last left.
pub fn app_at(window: Option<WindowState>) -> App<State> {
    let app = App::new(window::spec(window)).srgb_blend(true).app_id("rsrdp-client");
    let app = app.maximized(window.is_some_and(|w| w.maximized));
    let app = app.on_focus(window::focus_changed).on_close(window::close).on_quit(window::close);
    let app = if cfg!(windows) { app } else { app.on_clipboard_change(clipboard::changed) };
    let handle = app.handle();
    let ui = handle.clone();
    app.init(move || State { handle: Some(ui.clone()), ..State::default() }).on_ready(move |_| {
        handle.update(|s, tx| {
            tx.instant();
            s.startup();
        })
    })
}
