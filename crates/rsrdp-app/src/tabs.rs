//! Session tabs: they stay until closed, even across runs, and the last one looked at reconnects.
use super::{State, connection, theme::*};
use rsrdp_core::config::MachineProfile;
use rune::{El, Tx, row};
use uuid::Uuid;

/// Keeps a tab for a session that connected.
pub fn open(s: &mut State, id: Uuid) {
    if !s.config.general.open_tabs.contains(&id) {
        s.config.general.open_tabs.push(id);
        s.unsaved = true;
    }
    note_active(s);
}

pub fn close(s: &mut State, id: Uuid) {
    let tabs = &mut s.config.general.open_tabs;
    let before = tabs.len();
    tabs.retain(|&tab| tab != id);
    s.unsaved |= tabs.len() != before;
}

/// Moves the tab being looked at to the end of the list, which is where [`resume`] starts.
pub fn note_active(s: &mut State) {
    let Some(id) = s.machine().map(|m| m.id) else { return };
    let tabs = &mut s.config.general.open_tabs;
    if tabs.last() == Some(&id) || !tabs.contains(&id) {
        return;
    }
    tabs.retain(|&tab| tab != id);
    tabs.push(id);
    s.unsaved = true;
}

/// Reconnects the tab last looked at. The others wait for their Connect button.
pub fn resume(s: &mut State) {
    let position = |id: &Uuid| s.config.machines.iter().position(|m| m.id == *id);
    let Some(i) = s.config.general.open_tabs.iter().rev().find_map(position) else { return };
    let group = s.config.machines[i].group_id;
    (s.selected, s.group) = (i, s.config.groups.iter().position(|g| g.id == group).unwrap_or(0));
    connection::login(s);
}

/// Every tab and live session, in the order of the machine list.
pub fn strip(s: &State) -> El {
    let tabs = row().gap(6.).min_w(0.).shrink().scroll_x();
    let listed =
        |m: &&MachineProfile| s.desktop.sessions.contains_key(&m.id) || s.config.general.open_tabs.contains(&m.id);
    let mut machines = s.config.machines.iter().filter(listed).peekable();
    if machines.peek().is_none() {
        return tabs.px(6.).child(label("No active sessions", SMALL, faint()));
    }
    machines.fold(tabs, |tabs, m| tabs.child(tab(s, m)))
}

fn tab(s: &State, m: &MachineProfile) -> El {
    let (id, selected) = (m.id, s.machine().map(|m| m.id));
    let shown = if s.showing() { s.desktop.on_screen() } else { selected } == Some(id);
    let status = match s.desktop.sessions.get(&id) {
        Some(v) if v.connected => ok(),
        Some(_) => warn(),
        None => faint().alpha(0.5),
    };
    let tab = pill(id, &m.display_name).child(dot(status));
    let tab = tab.child(label(m.display_name.clone(), STRONG, if shown { fg() } else { muted() }));
    if shown { tab.fill(raised()).border(1., line()) } else { tab.hover_fill(surface()) }
}

/// Shows the tab's machine and hands its desktop, if it has one, the keyboard.
fn pill(id: Uuid, name: &str) -> El {
    let pill = pressable(row(), &format!("tab/{id}"), name, |_| {}).on_press(move |s: &mut State, tx: &mut Tx| {
        show(s, id);
        tx.focus(format!("desktop/{id}"), false);
    });
    pill.h(30.).px(12.).gap(8.).radius(8.).items_center()
}

/// Selects a machine by its session, putting its desktop in the active pane if it is connected.
pub fn show(s: &mut State, id: Uuid) {
    if let Some(i) = s.config.machines.iter().position(|m| m.id == id) {
        s.selected = i;
    }
    if s.desktop.sessions.contains_key(&id) {
        s.desktop.select(id);
    }
    note_active(s);
}
