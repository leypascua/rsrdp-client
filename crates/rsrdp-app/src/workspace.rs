use super::{
    MachineProfile, Panel, State, hub,
    input::{self, rotations},
    tabs,
    theme::*,
};
use rsrdp_platform::{
    drives::folder_id,
    key_hook::{COMPOSITOR_INHIBIT, Shortcut},
};
use rsrdp_rdp::{
    Command, Input, Screen, Viewport,
    input::{Database, Operation, Operation::*, Scancode, synchronize_event},
};
use rune::{Color, Cx, El, Phase, Pixels, SurfaceFit, Tx, col, el, row, spacer};
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::watch;
use uuid::Uuid;

#[derive(Default)]
pub struct Desktop {
    capture: rsrdp_platform::key_hook::Capture,
    /// The session taking system shortcuts.
    capturing: Option<Uuid>,
    /// The session whose desktop element holds keyboard focus.
    keyboard: Option<Uuid>,
    /// The session whose desktop element is under the pointer.
    hovered: Option<Uuid>,
    pub in_background: bool,
    pub fullscreen: bool,
    reveal: bool,
    pub sessions: BTreeMap<Uuid, Session>,
    panes: [Option<Uuid>; 2],
    active: usize,
    split: bool,
    ratio: f32,
}

/// Which lock keys are on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Locks {
    pub scroll: bool,
    pub num: bool,
    pub caps: bool,
}

pub struct Session {
    pub folders: Vec<(String, bool)>,
    pub dynamic: bool,
    scroll_view: bool,
    name: String,
    pub input: Option<Input>,
    pub size: (u16, u16),
    pub pixels: Pixels,
    pub screen: Arc<parking_lot::Mutex<Screen>>,
    pub viewport: watch::Sender<Option<Viewport>>,
    keys: Database,
    /// The lock keys the server was last told about, if that still holds.
    locks: Option<Locks>,
    wheel: (f32, f32),
    pub connected: bool,
}

impl Session {
    pub fn new(m: &MachineProfile) -> Self {
        use rsrdp_core::config::{FixedPresentation, ScalingConfig};
        Self {
            scroll_view: matches!(m.scaling, ScalingConfig::Fixed { presentation: FixedPresentation::Scroll, .. }),
            folders: m.shared_folders.iter().map(|f| (f.share_name.clone(), f.auto_mount)).collect(),
            dynamic: matches!(m.scaling, ScalingConfig::Dynamic),
            name: m.display_name.clone(),
            input: None,
            size: (0, 0),
            pixels: Pixels::new(),
            screen: Arc::default(),
            viewport: watch::Sender::new(None),
            keys: Database::new(),
            locks: None,
            wheel: (0., 0.),
            connected: false,
        }
    }
    pub fn mount(&mut self, i: usize) {
        let Some(input) = &self.input else { return };
        let Some((name, mounted)) = self.folders.get_mut(i) else { return };
        let device_id = folder_id(i);
        let cmd = if *mounted {
            Command::RemoveRdpdrDrive { device_id }
        } else {
            Command::AddRdpdrDrive { device_id, name: name.clone() }
        };
        if input.rdpdr_drive_hotplug_available() && input.try_send(cmd).is_ok() {
            *mounted = !*mounted;
        }
    }
    pub fn send(&mut self, ops: Vec<Operation>) {
        if let Some(input) = &self.input {
            let _ = input.try_send(Command::FastPath(self.keys.apply(ops)));
        }
    }
    /// Adds to the pending `(horizontal, vertical)` wheel travel and sends the whole units.
    pub fn scroll(&mut self, (x, y): (f32, f32)) {
        self.wheel = (self.wheel.0 + x, self.wheel.1 + y);
        let ops = [rotations(&mut self.wheel.0, false), rotations(&mut self.wheel.1, true)];
        self.send(ops.into_iter().flatten().collect());
    }
    pub fn release(&mut self) {
        self.forget_locks();
        if let Some(input) = &self.input {
            let _ = input.try_send(Command::FastPath(self.keys.release_all()));
        }
    }
    /// Turns the server's lock keys on or off to match, unless it already does.
    /// The server also releases every held key when told, so only changes are sent.
    pub fn sync_locks(&mut self, locks: Locks) {
        if self.locks == Some(locks) {
            return;
        }
        let Some(input) = &self.input else { return };
        let event = synchronize_event(locks.scroll, locks.num, locks.caps, false);
        if input.try_send(Command::FastPath([event].into_iter().collect())).is_ok() {
            self.locks = Some(locks);
        }
    }
    pub fn forget_locks(&mut self) {
        self.locks = None;
    }
    fn chord(&mut self, codes: &[u16]) {
        let codes = codes.iter().map(|&c| Scancode::from_u16(c));
        let mut ops: Vec<_> = codes.clone().map(KeyPressed).collect();
        ops.extend(codes.rev().map(KeyReleased));
        self.send(ops);
    }
}

impl Desktop {
    /// The session in the active pane.
    pub fn on_screen(&self) -> Option<Uuid> {
        self.panes[self.active]
    }
    pub fn count(&self) -> usize {
        self.sessions.values().filter(|v| v.connected).count()
    }
    /// Puts a session in the active pane, or activates the pane already showing it.
    pub fn select(&mut self, id: Uuid) {
        if let Some(pane) = self.panes.iter().position(|p| *p == Some(id)) {
            self.active = if self.split { pane } else { 0 };
            self.panes[self.active] = Some(id);
            return;
        }
        if let Some(old) = self.panes[self.active].and_then(|old| self.sessions.get_mut(&old)) {
            old.release();
        }
        self.panes[self.active] = Some(id);
    }
    fn hidden_session(&self) -> Option<Uuid> {
        self.sessions.keys().copied().find(|id| !self.panes.contains(&Some(*id)))
    }
    /// Forgets an ended session.
    pub fn remove(&mut self, id: Uuid) {
        self.forget_input(id);
        self.sessions.remove(&id);
        for pane in 0..2 {
            if self.panes[pane] == Some(id) {
                self.panes[pane] = self.hidden_session();
            }
        }
        if self.sessions.is_empty() {
            (self.panes, self.active, self.split) = ([None; 2], 0, false);
        }
    }
    /// Session ids are machine ids, so nothing may outlive the session into a reconnect.
    fn forget_input(&mut self, id: Uuid) {
        if self.capturing == Some(id) {
            self.stop_capture();
        }
        self.keyboard.take_if(|k| *k == id);
        self.hovered.take_if(|h| *h == id);
    }
    fn toggle_split(&mut self) {
        self.split = !self.split;
        self.ratio = 0.5;
        self.active = 0;
        self.panes[1] = if self.split { self.hidden_session() } else { None };
    }
    pub fn leave_fullscreen(&mut self, tx: &mut Tx) {
        self.fullscreen = false;
        self.stop_capture();
        tx.set_full_screen(false);
    }
    pub fn captures(&self, id: Uuid) -> bool {
        self.capturing == Some(id)
    }
    fn stop_capture(&mut self) {
        self.capture.stop();
        let id = self.capturing.take();
        self.release(id);
    }
    fn release(&mut self, id: Option<Uuid>) {
        if let Some(v) = id.and_then(|id| self.sessions.get_mut(&id)) {
            v.release();
        }
    }
}

pub fn fixture(s: &mut State) {
    s.desktop.ratio = 0.5;
    s.desktop.split = true;
    for (index, m) in s.config.machines.iter().take(2).enumerate() {
        let mut session = Session::new(m);
        session.connected = true;
        session.size = (800, 600);
        let color = if index == 0 { [22, 44, 76, 255] } else { [37, 66, 83, 255] };
        session.pixels.set(800, 600, color.repeat(800 * 600));
        s.desktop.sessions.insert(m.id, session);
        s.desktop.panes[index] = Some(m.id);
    }
}

/// The remote desktops, filling everything below the top bar.
pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let width = (cx.window_size().0 - hub::sidebar_width(s) - 4.).max(1.);
    let panes = panes(&s.desktop, width, cx.env().scale).key("panes");
    let root = col().w_full().grow(1.).min_w(0.).min_h(0.).fill(Color::srgb(0x000000));
    if s.desktop.fullscreen { root.child(panes).child(floating_toolbar(s).key("floating")) } else { root.child(panes) }
}

/// Hidden in fullscreen until the pointer touches the top edge.
fn floating_toolbar(s: &State) -> El {
    if !s.desktop.reveal {
        return el().key("reveal").absolute(0., 0.).w_full().h(3.).on_hover(|s: &mut State| s.desktop.reveal = true);
    }
    toolbar(s).absolute(0., 0.).w_full().on_hover_change(|s: &mut State, over, _| s.desktop.reveal = over)
}

/// Every open session, and what can be done with the one on screen.
pub fn toolbar(s: &State) -> El {
    let bar = row().w_full().h(46.).px(10.).gap(6.).items_center().fill(chrome());
    let bar = bar.border_sides([0., 0., 1., 0.], line());
    let bar = if s.desktop.fullscreen { bar } else { bar.child(sidebar_toggle()) };
    let bar = bar.child(tabs::strip(s)).child(spacer());
    if !s.showing() {
        return bar;
    }
    let menu = icon_button("detail/machine-menu", &DOTS, "Machine options", |s| s.open(Panel::Menu));
    bar.child(actions(&s.desktop)).child(menu)
}

fn sidebar_toggle() -> El {
    icon_button("sidebar/toggle", &SIDEBAR_GLYPH, "Show or hide the machine list", |s| {
        s.config.general.sidebar_collapsed = !s.config.general.sidebar_collapsed;
        s.persist();
    })
}

fn actions(d: &Desktop) -> El {
    let id = d.panes[d.active].unwrap_or_default();
    let mut actions = row().gap(4.).items_center();
    if d.sessions.get(&id).is_some_and(|v| !v.dynamic) {
        actions = actions.child(scale_toggle(d, id));
    }
    actions
        .child(cad_button(id))
        .child(icon_button("split", &SPLIT, "Split view", |s| s.desktop.toggle_split()))
        .child(fullscreen_button(id))
        .child(icon_button("disconnect", &POWER, "Disconnect", move |s| disconnect(s, id)))
}

fn scale_toggle(d: &Desktop, id: Uuid) -> El {
    let scrolling = d.sessions.get(&id).is_some_and(|v| v.scroll_view);
    button("scale", if scrolling { "Fit" } else { "1:1" }, move |s| {
        if let Some(v) = s.desktop.sessions.get_mut(&id) {
            v.scroll_view = !v.scroll_view;
        }
    })
}

/// Sends the chord, then returns the keyboard to the desktop so the password can be typed.
fn cad_button(id: Uuid) -> El {
    button("cad", "Ctrl+Alt+Del", |_| {}).on_press(move |s: &mut State, tx: &mut Tx| {
        send_cad(s, id);
        tx.focus(format!("desktop/{id}"), false);
    })
}

fn fullscreen_button(id: Uuid) -> El {
    el().key("fullscreen")
        .role("button")
        .label("Fullscreen")
        .size(32., 32.)
        .radius(8.)
        .center()
        .hover_fill(raised())
        .child(rune::icon(&EXPAND, 16.).color(muted()))
        .on_press(move |s: &mut State, tx: &mut Tx| toggle_fullscreen(s, id, tx))
}

pub fn toggle_fullscreen(s: &mut State, id: Uuid, tx: &mut Tx) {
    s.desktop.fullscreen = !s.desktop.fullscreen;
    tx.set_full_screen(s.desktop.fullscreen);
    tx.focus(format!("desktop/{id}"), false);
}

pub fn send_cad(s: &mut State, id: Uuid) {
    if let Some(v) = s.desktop.sessions.get_mut(&id) {
        v.chord(&[0x1d, 0x38, 0xe053]);
    }
}

/// Ends a session because the user asked to, which also closes its tab.
pub fn disconnect(s: &mut State, id: Uuid) {
    tabs::close(s, id);
    if let Some(input) = s.desktop.sessions.get(&id).and_then(|v| v.input.as_ref()) {
        input.request_graceful_close();
    }
}

fn panes(d: &Desktop, width: f32, scale: f32) -> El {
    let root = row().w_full().grow(1.).min_h(0.).child(pane(d, 0, scale));
    if !d.split {
        return root;
    }
    let divider =
        el().key("splitter").w(4.).h_full().fill(raised()).hover_fill(accent()).on_drag(move |s: &mut State, e, _| {
            if matches!(e.phase, Phase::Down) {
                e.data = s.desktop.ratio;
            }
            s.desktop.ratio = (e.data + e.dx / width).clamp(0.2, 0.8);
        });
    root.child(divider).child(pane(d, 1, scale))
}

fn pane(d: &Desktop, i: usize, scale: f32) -> El {
    let weight = if i == 0 { d.ratio } else { 1. - d.ratio };
    let pane = col().w(0.).min_w(0.).min_h(0.).h_full().grow(if d.split { weight } else { 1. });
    let pane = if d.split && d.active == i { pane.border(1., accent().alpha(0.6)) } else { pane };
    let pane = pane.on_any_press(move |s: &mut State, _, _, _| activate(s, i));
    let Some((id, session)) = d.panes[i].and_then(|id| Some((id, d.sessions.get(&id)?))) else {
        return pane.center().child(label("Connect to another machine to fill this side", BODY, faint()));
    };
    let pane = pane.child(screen_view(id, session, scale, d.active == i));
    if session.size.0 == 0 { pane.child(waiting(session)) } else { pane }
}

fn activate(s: &mut State, i: usize) {
    if !s.desktop.split {
        return;
    }
    s.desktop.active = i;
    if let Some(id) = s.desktop.panes[i] {
        tabs::show(s, id);
    }
}

fn waiting(v: &Session) -> El {
    let status = if v.connected { "Signing in…" } else { "Connecting…" };
    col()
        .absolute(0., 0.)
        .w_full()
        .h_full()
        .center()
        .gap(10.)
        .child(chip(&MONITOR, accent(), 56.))
        .child(label(v.name.clone(), HEADING, fg()))
        .child(label(status, BODY, muted()))
}

/// The remote desktop itself; its laid-out size is what the server is asked to render.
fn screen_view(id: Uuid, v: &Session, scale: f32, active: bool) -> El {
    let screen = el().key(format!("desktop/{id}")).pixels_fit(&v.pixels, SurfaceFit::Fit);
    let mut screen = input::interactive(screen, id, v.size);
    if active {
        screen = screen.on_mount(move |_: &mut State, tx: &mut Tx| tx.focus(format!("desktop/{id}"), false));
    }
    if v.dynamic {
        let viewport = v.viewport.clone();
        return screen.w_full().grow(1.).min_h(0.).on_layout(move |_: &mut State, [_, _, w, h]| {
            publish(&viewport, Viewport::from_layout((w, h), scale));
        });
    }
    if !v.scroll_view {
        return screen.w_full().grow(1.).min_h(0.);
    }
    let size = (f32::from(v.size.0) / scale, f32::from(v.size.1) / scale);
    col().w_full().grow(1.).min_h(0.).scroll_xy().child(screen.size(size.0, size.1))
}

fn publish(viewport: &watch::Sender<Option<Viewport>>, next: Viewport) {
    viewport.send_if_modified(|current| current.replace(next) != Some(next));
}

pub fn focus(s: &mut State, id: Uuid, focused: bool, tx: &mut Tx) {
    if focused {
        s.desktop.keyboard = Some(id);
    } else {
        s.desktop.keyboard.take_if(|k| *k == id);
        s.desktop.release(Some(id));
    }
    sync_capture(s, tx);
}

pub fn hover(s: &mut State, id: Uuid, hovered: bool, tx: &mut Tx) {
    if hovered {
        s.desktop.hovered = Some(id);
    } else {
        s.desktop.hovered.take_if(|h| *h == id);
    }
    sync_capture(s, tx);
}

/// Stops intercepting keys in the background, and resumes on return.
pub fn window_focus(s: &mut State, focused: bool, tx: &mut Tx) {
    s.desktop.in_background = !focused;
    if !focused {
        s.desktop.release(s.desktop.keyboard);
    }
    sync_capture(s, tx);
}

fn captures_system_keys(s: &State, id: Uuid) -> bool {
    use rsrdp_core::config::KeyboardHookMode::*;
    let machine = s.config.machines.iter().find(|m| m.id == id);
    let own = machine.and_then(|m| m.keyboard_hook_override);
    match own.unwrap_or(s.config.general.keyboard_hook_mode) {
        WhenFocused => true,
        FullscreenOnly => s.desktop.fullscreen,
        Never => false,
    }
}

/// The session that should take system shortcuts: it has the keyboard and the pointer.
fn capture_target(s: &State) -> Option<Uuid> {
    let d = &s.desktop;
    let id = d.keyboard.filter(|&id| !d.in_background && d.hovered == Some(id))?;
    (d.sessions.contains_key(&id) && captures_system_keys(s, id)).then_some(id)
}

/// The compositor is told every time, as capture may already have been stopped without a `Tx`.
fn sync_capture(s: &mut State, tx: &mut Tx) {
    let target = capture_target(s);
    tx.set_inhibit_shortcuts(target.is_some() && COMPOSITOR_INHIBIT);
    if target == s.desktop.capturing {
        return;
    }
    s.desktop.stop_capture();
    if let Some(id) = target {
        capture(s, id);
    }
}

fn capture(s: &mut State, id: Uuid) {
    s.desktop.capturing = Some(id);
    let Some(handle) = s.handle.clone() else { return };
    if !s.fixture {
        s.desktop.capture.start(move |key| handle.update(move |s, _| shortcut(s, id, key)));
    }
}

fn shortcut(s: &mut State, id: Uuid, key: Shortcut) {
    use Shortcut::*;
    if !s.desktop.captures(id) {
        return;
    }
    let Some(v) = s.desktop.sessions.get_mut(&id) else { return };
    let win = Scancode::from_u16(0xe05b);
    match key {
        Windows(true) => v.send(vec![KeyPressed(win)]),
        Windows(false) => v.send(vec![KeyReleased(win)]),
        AltTab => v.chord(&[0x38, 0x0f]),
        TaskManager => v.chord(&[0x1d, 0x2a, 1]),
        Escape => s.desktop.stop_capture(),
    }
}
