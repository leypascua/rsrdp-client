//! The main window: grouped machines, the selected machine or its desktop, and the status bar.
use super::{Panel, State, modals, tabs, theme::*, window, workspace};
use rsrdp_core::config::{MachineProfile, ScalingConfig};
use rune::{Color, Cx, El, ScrollSpec, col, el, icon, row, spacer};
use rune_kit::glyphs;
use uuid::Uuid;

const SIDEBAR: f32 = 256.;

const SCROLL: ScrollSpec = ScrollSpec { stick_bottom: false };

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let fullscreen = s.desktop.fullscreen && s.showing();
    let root = col().w_full().h_full().fill(bg()).on_layout_tx(window::record);
    let root = root.child(body(s, cx, fullscreen).key("body"));
    let root = if fullscreen { root } else { root.child(status(s).key("status")) };
    match modals::overlay(s) {
        Some(overlay) => root.child(overlay.key("overlay")),
        None => root,
    }
}

fn body(s: &State, cx: &mut Cx<State>, fullscreen: bool) -> El {
    let body = row().w_full().grow(1.).min_h(0.);
    let hidden = fullscreen || s.config.general.sidebar_collapsed;
    let body = if hidden { body } else { body.child(sidebar(s).key("sidebar")) };
    body.child(content(s, cx, fullscreen).key("content"))
}

/// The top bar over the selected machine or its desktop.
fn content(s: &State, cx: &mut Cx<State>, fullscreen: bool) -> El {
    let column = col().grow(1.).min_w(0.).min_h(0.).h_full();
    let column = if fullscreen { column } else { column.child(workspace::toolbar(s).key("toolbar")) };
    if !s.showing() {
        return column.child(detail(s).key("detail"));
    }
    column.child(workspace::view(s, cx).key("session"))
}

/// How much of the window's width the machine list takes.
pub fn sidebar_width(s: &State) -> f32 {
    let hidden = s.desktop.fullscreen || s.config.general.sidebar_collapsed;
    if hidden { 0. } else { SIDEBAR }
}

fn sidebar(s: &State) -> El {
    col()
        .w(SIDEBAR)
        .h_full()
        .min_h(0.)
        .fill(chrome())
        .border_sides([0., 1., 0., 0.], line())
        .child(brand())
        .child(groups(s))
}

fn brand() -> El {
    let logo = el()
        .size(30., 30.)
        .radius(9.)
        .center()
        .linear_gradient(135., [(0., accent()), (1., Color::srgb(0x8b5cf6))])
        .child(icon(&MONITOR, 16.).color(Color::srgb(0xffffff)));
    row()
        .w_full()
        .h(64.)
        .px(16.)
        .gap(10.)
        .items_center()
        .child(logo)
        .child(label("rsrdp", HEADING, fg()))
        .child(spacer())
        .child(icon_button("sidebar/add-machine", &glyphs::PLUS, "Add", |s| s.open(Panel::Add)))
}

fn groups(s: &State) -> El {
    let mut list = col().grow(1.).min_h(0.).px(10.).pb(10.).gap(2.).scroll(SCROLL);
    for (i, g) in s.config.groups.iter().enumerate() {
        list = list.child(group_header(i, &g.name));
        for (j, m) in s.config.machines.iter().enumerate() {
            if m.group_id == g.id {
                list = list.child(machine(s, j, i));
            }
        }
    }
    list
}

fn group_header(i: usize, name: &str) -> El {
    pressable(row(), &format!("group/{i}"), name, move |s| {
        s.group = i;
        s.open(Panel::Rename);
    })
    .w_full()
    .h(34.)
    .px(10.)
    .pt(10.)
    .items_center()
    .child(label(name.to_uppercase(), CAPTION, faint()))
}

fn machine(s: &State, i: usize, group: usize) -> El {
    let m = &s.config.machines[i];
    let names = col()
        .gap(2.)
        .grow(1.)
        .min_w(0.)
        .child(label(m.display_name.clone(), STRONG, fg()).truncate())
        .child(label(m.host.clone(), SMALL, muted()).truncate());
    let item = machine_row(i, group, &m.display_name).child(dot(presence(s, i))).child(names);
    if s.selected == i {
        item.fill(accent().alpha(0.18)).border(1., accent().alpha(0.4))
    } else {
        item.hover_fill(surface())
    }
}

fn machine_row(i: usize, group: usize, name: &str) -> El {
    pressable(row(), &format!("machine/{i}"), name, move |s| select(s, i, group))
        .on_double_press(move |s: &mut State| {
            select(s, i, group);
            super::connection::login(s);
        })
        .w_full()
        .h(50.)
        .px(10.)
        .gap(11.)
        .radius(10.)
        .items_center()
}

/// Selects a machine, putting its desktop on screen if it has a session.
fn select(s: &mut State, i: usize, group: usize) {
    (s.selected, s.group) = (i, group);
    let id = s.config.machines[i].id;
    if s.desktop.sessions.contains_key(&id) {
        s.desktop.select(id);
    }
    tabs::note_active(s);
}

fn presence(s: &State, i: usize) -> Color {
    match s.desktop.sessions.get(&s.config.machines[i].id) {
        Some(v) if v.connected => ok(),
        Some(_) => warn(),
        None if s.active.contains(&i) => ok(),
        None => faint().alpha(0.5),
    }
}

/// The selected machine while it has no session.
fn detail(s: &State) -> El {
    let pane = col().w_full().grow(1.).min_h(0.).min_w(0.).center();
    let Some(m) = s.machine() else { return pane.child(empty().key("empty")) };
    pane.child(overview(s, m).key("overview"))
}

fn empty() -> El {
    col()
        .items_center()
        .gap(14.)
        .child(chip(&MONITOR, accent(), 64.))
        .child(label("Add your first machine", HEADING, fg()))
        .child(label("Save a host once, then connect with one click.", BODY, muted()))
        .child(primary("empty/new", "New machine", |s| s.open(Panel::Machine)))
}

fn summary(m: &MachineProfile) -> String {
    let size = match m.scaling {
        ScalingConfig::Dynamic => "Fits the window".into(),
        ScalingConfig::Fixed { width, height, .. } => format!("{width}×{height}"),
    };
    let user = if m.username.is_empty() { String::new() } else { format!("{}  ·  ", m.username) };
    format!("{user}{}:{}  ·  {size}", m.host, m.port)
}

fn overview(s: &State, m: &MachineProfile) -> El {
    col()
        .max_w(520.)
        .px(32.)
        .items_center()
        .gap(14.)
        .child(chip(&MONITOR, accent(), 64.))
        .child(label(m.display_name.clone(), TITLE, fg()).truncate().max_w(456.))
        .child(label(summary(m), SMALL, muted()).truncate().max_w(456.))
        .child(actions(s, m.id).mt(10.))
}

/// Connect, and for a machine whose tab is disconnected, a way to drop the tab.
fn actions(s: &State, id: Uuid) -> El {
    let connect = primary("connect", "Connect", super::connection::login).h(40.).px(32.);
    let menu = icon_button("detail/machine-menu", &DOTS, "Machine options", |s| s.open(Panel::Menu));
    let mut actions = row().gap(8.).items_center().child(connect);
    if s.config.general.open_tabs.contains(&id) {
        actions = actions.child(button("close-tab", "Close tab", move |s| tabs::close(s, id)).h(40.));
    }
    actions.child(menu)
}

fn status(s: &State) -> El {
    let count = s.active.len() + s.desktop.count();
    let sessions = format!("{count} active session{}", if count == 1 { "" } else { "s" });
    let message = if s.message.is_empty() { "Ready".to_owned() } else { s.message.clone() };
    row()
        .w_full()
        .h(34.)
        .px(14.)
        .gap(10.)
        .items_center()
        .fill(chrome())
        .border_sides([1., 0., 0., 0.], line())
        .child(dot(if count > 0 { ok() } else { faint() }))
        .child(label(message, SMALL, muted()).truncate().shrink())
        .child(spacer())
        .child(session_count(&sessions))
        .child(label("v0.1.0", SMALL, faint()))
}

fn session_count(name: &str) -> El {
    pressable(row(), "status/sessions", name, |s| s.open(Panel::Sessions))
        .h(24.)
        .px(10.)
        .radius(12.)
        .items_center()
        .fill(raised())
        .child(label(name, SMALL, fg()))
}
