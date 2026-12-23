//! Every dialog of the Hub, and the forms they submit.
use super::{Panel::*, State, connection, theme::*, workspace};
use rsrdp_core::config::*;
use rune::{Color, El, Icon, ScrollSpec, Tx, col, el, icon, row, spacer, text_input};
use rune_kit::glyphs;
use uuid::Uuid;

pub fn overlay(s: &State) -> Option<El> {
    if s.panel == Closed {
        return None;
    }
    Some(scrim(dialog(&title(s), content(s))))
}

fn scrim(content: El) -> El {
    col().absolute(0., 0.).w_full().h_full().center().fill(Color::srgb(0x05060a).alpha(0.72)).child(content)
}

fn title(s: &State) -> String {
    let machine = s.machine().map_or("", |m| m.display_name.as_str());
    match s.panel {
        Login => format!("Sign in to {machine}"),
        Options => "Connection settings".into(),
        Trust => "Verify the server".into(),
        Failed => "Couldn't connect".into(),
        Add => "Add".into(),
        Menu => machine.into(),
        Sessions => "Active sessions".into(),
        Folders => "Shared folders".into(),
        Group => "New group".into(),
        Rename => "Group".into(),
        Machine => "New machine".into(),
        _ => "Edit machine".into(),
    }
}

fn dialog(title: &str, content: El) -> El {
    let header = row()
        .w_full()
        .items_center()
        .child(label(title, HEADING, fg()).truncate().shrink())
        .child(spacer())
        .child(icon_button("cancel", &glyphs::CLOSE, "Close", |s| s.open(Closed)));
    card()
        .w(440.)
        .max_h(560.)
        .padding(22.)
        .gap(18.)
        .shadow(18., 60., Color::srgb(0x000000).alpha(0.55))
        .modal(false, |s: &mut State| s.open(Closed))
        .child(header)
        .child(col().min_h(0.).shrink().scroll(ScrollSpec { stick_bottom: false }).child(content))
}

fn content(s: &State) -> El {
    match s.panel {
        Login => login(s),
        Options => options(s),
        Trust => trust(s),
        Failed => failed(s),
        Add => add(),
        Menu => menu(),
        Sessions => sessions(s),
        Folders => folders(s),
        _ => profile(s),
    }
}

/// A full-width row with an icon, used for menus and lists.
fn item(key: &str, glyph: &'static Icon, name: &str, tint: Color, action: impl Fn(&mut State) + 'static) -> El {
    pressable(row(), key, name, action)
        .w_full()
        .h(46.)
        .px(10.)
        .gap(12.)
        .radius(10.)
        .items_center()
        .hover_fill(raised())
        .child(chip(glyph, tint, 30.))
        .child(label(name, BODY, fg()))
}

fn add() -> El {
    col().gap(4.).child(item("new-machine", &MONITOR, "New machine", accent(), |s| s.open(Machine))).child(item(
        "new-group",
        &glyphs::FOLDER,
        "New group",
        warn(),
        |s| s.open(Group),
    ))
}

fn menu() -> El {
    col()
        .gap(4.)
        .child(item("edit", &MONITOR, "Edit machine", accent(), |s| s.open(Edit)))
        .child(item("options", &glyphs::KEYBOARD, "Connection settings", muted(), |s| s.open(Options)))
        .child(item("folders", &glyphs::FOLDER_OPEN, "Shared folders", warn(), |s| s.open(Folders)))
        .child(item("delete", &glyphs::CIRCLE_X, "Delete machine", danger(), delete))
}

fn delete(s: &mut State) {
    if let Some(m) = s.machine() {
        let (id, remembered) = (m.id, m.remember_password);
        workspace::disconnect(s, id);
        if remembered {
            connection::forget_password(s, id);
        }
    }
    s.config.machines.remove(s.selected);
    s.selected = 0;
    s.commit();
}

fn field(s: &State, i: usize, name: &str, hint: &str) -> El {
    let input = text_input(&s.fields[i], BODY)
        .key(format!("field/{i}"))
        .single_line()
        .label(name.to_owned())
        .placeholder(hint, faint())
        .caret(accent(), accent().alpha(0.35))
        .color(fg())
        .w_full()
        .px(12.)
        .py(11.)
        .radius(9.)
        .fill(bg())
        .border(1., line())
        .on_edit(move |s: &mut State| &mut s.fields[i])
        .on_submit(|s: &mut State, _| save(s));
    col().gap(6.).child(label(name, SMALL, muted())).child(input)
}

fn focus_on_open(view: El, key: &'static str) -> El {
    view.on_mount(move |_: &mut State, tx: &mut Tx| tx.focus(key, false))
}

fn footer(confirm: &str, action: impl Fn(&mut State) + 'static) -> El {
    row()
        .w_full()
        .pt(6.)
        .gap(8.)
        .child(spacer())
        .child(button("dismiss", "Cancel", |s| s.open(Closed)))
        .child(primary("save", confirm, action))
}

fn form(s: &State, fields: &[(&str, &str)], confirm: &str) -> El {
    let mut form = col().gap(12.);
    for (i, &(name, hint)) in fields.iter().enumerate() {
        form = form.child(field(s, i, name, hint));
    }
    focus_on_open(form.child(footer(confirm, save)), "field/0")
}

fn login(s: &State) -> El {
    let host = s.machine().map_or(String::new(), |m| format!("{}:{}", m.host, m.port));
    let username = field(s, 1, "Username", "user, DOMAIN\\user or user@example.com");
    let saved = s.remember && s.machine().is_some_and(|m| m.remember_password);
    let hint = if saved { "Saved. Leave empty to use it" } else { "" };
    let form = col().gap(12.).child(label(host, SMALL, muted())).child(username);
    let form = form.child(field(s, 0, "Password", hint).key("password"));
    let form = form.child(sign_in_options(s)).child(footer("Connect", connection::connect));
    let missing_user = s.machine().is_some_and(|m| m.username.is_empty());
    focus_on_open(form, if missing_user { "field/1" } else { "field/0" })
}

fn sign_in_options(s: &State) -> El {
    let remember = switch("remember", "Remember password", s.remember, |s| s.remember = !s.remember);
    let options = col().gap(2.).child(remember);
    if cfg!(windows) { options.child(direct_copy(s)) } else { options }
}

fn direct_copy(s: &State) -> El {
    switch("clipboard", "Copy files directly between sessions", s.direct, |s| s.direct = !s.direct)
}

/// A labelled on/off row.
fn switch(key: &str, name: &str, on: bool, action: impl Fn(&mut State) + 'static) -> El {
    let knob = el().size(14., 14.).radius(7.).fill(Color::srgb(0xffffff));
    let track = row().w(34.).h(20.).padding(3.).radius(10.).fill(if on { accent() } else { raised() });
    let track = if on { track.justify_end() } else { track.justify_start() };
    pressable(row(), key, name, action)
        .w_full()
        .h(38.)
        .items_center()
        .child(label(name, BODY, fg()))
        .child(spacer())
        .child(track.child(knob))
}

fn options(s: &State) -> El {
    let Some(m) = s.machine() else { return label("Select a machine", BODY, muted()) };
    let mut list = col()
        .gap(6.)
        .child(switch("toggle-clipboard", "Share the clipboard", m.enable_clipboard, toggle_clipboard))
        .child(switch("toggle-drive", "Shared transfer drive", m.mount_transfer_bridge, toggle_drive))
        .child(switch("toggle-local", LOCAL_DRIVES, m.share_local_drives, toggle_local))
        .child(button("resolution", &format!("Resolution: {}", resolution_name(m.scaling)), resolution));
    if cfg!(windows) {
        list = list.child(direct_copy(s));
    }
    if m.remember_password {
        list = list.child(button("forget", "Forget saved password", forget));
    }
    list
}

fn toggle_clipboard(s: &mut State) {
    let m = &mut s.config.machines[s.selected];
    m.enable_clipboard = !m.enable_clipboard;
    s.persist();
}

const LOCAL_DRIVES: &str = if cfg!(windows) { "Share local drives" } else { "Share home folder and USB drives" };

fn toggle_local(s: &mut State) {
    let m = &mut s.config.machines[s.selected];
    m.share_local_drives = !m.share_local_drives;
    s.persist();
}

fn toggle_drive(s: &mut State) {
    let m = &mut s.config.machines[s.selected];
    m.mount_transfer_bridge = !m.mount_transfer_bridge;
    s.persist();
}

fn forget(s: &mut State) {
    let Some(m) = s.machine() else { return };
    let id = m.id;
    s.open(Closed);
    connection::forget_password(s, id);
    s.message = "Password removed".into();
}

fn resolution_name(scaling: ScalingConfig) -> String {
    match scaling {
        ScalingConfig::Dynamic => "fit the window".into(),
        ScalingConfig::Fixed { width, height, .. } => format!("{width}×{height}"),
    }
}

fn resolution(s: &mut State) {
    use ScalingConfig::*;
    let m = &mut s.config.machines[s.selected];
    let fixed = |width, height| Fixed { width, height, presentation: FixedPresentation::Fit };
    m.scaling = match m.scaling {
        Dynamic => fixed(1280, 720),
        Fixed { width: 1280, .. } => fixed(1920, 1080),
        Fixed { width: 1920, .. } => fixed(2560, 1440),
        _ => Dynamic,
    };
    s.persist();
}

fn trust(s: &State) -> El {
    let Some(c) = &s.challenge else { return label("This request has expired.", BODY, muted()) };
    let (warning, color) = if c.changed {
        ("The certificate changed since you last connected. Verify it with your administrator.", danger())
    } else {
        ("This server's identity can't be verified automatically.", fg())
    };
    col()
        .gap(12.)
        .child(label(warning, BODY, color).wrap())
        .child(label(c.endpoint.clone(), STRONG, fg()))
        .child(label(format!("SHA-256 {}", c.fingerprint()), SMALL, muted()).wrap())
        .child(trust_choices())
}

fn trust_choices() -> El {
    row()
        .w_full()
        .gap(8.)
        .child(spacer())
        .child(button("once", "Trust once", |s| connection::answer(s, false)))
        .child(primary("always", "Trust and remember", |s| connection::answer(s, true)))
}

fn failed(s: &State) -> El {
    let Some(failure) = &s.failure else { return label("Nothing to report.", BODY, muted()) };
    let detail = card().padding(12.).child(label(failure.detail.clone(), SMALL, faint()).wrap());
    let id = failure.machine;
    col()
        .gap(14.)
        .child(label(rsrdp_rdp::describe(&failure.detail), BODY, fg()).wrap())
        .child(detail)
        .child(footer("Try again", move |s| retry(s, id)))
}

fn retry(s: &mut State, id: Uuid) {
    if let Some(i) = s.config.machines.iter().position(|m| m.id == id) {
        s.selected = i;
        s.open(Login);
    }
}

fn sessions(s: &State) -> El {
    let mut list = col().gap(4.);
    for (&id, v) in &s.desktop.sessions {
        let name = s.config.machines.iter().find(|m| m.id == id).map_or("Session", |m| &m.display_name);
        if v.input.is_some() {
            let name = format!("Disconnect {name}");
            list = list.child(item(&format!("end/{id}"), &POWER, &name, danger(), move |s| {
                workspace::disconnect(s, id);
            }));
        }
    }
    for m in s.active.iter().filter_map(|&i| s.config.machines.get(i)) {
        list = list.child(label(m.display_name.clone(), BODY, fg()));
    }
    if s.desktop.sessions.is_empty() && s.active.is_empty() {
        return list.child(label("No sessions are open.", BODY, muted()));
    }
    list
}

fn profile(s: &State) -> El {
    if s.panel == Group {
        return form(s, &[("Group name", "Production")], "Create");
    }
    if s.panel == Rename {
        let add = button("add-here", "Add machine to this group", |s| s.open(Machine));
        return col().gap(12.).child(form(s, &[("Group name", "")], "Rename")).child(add);
    }
    let fields = [
        ("Display name", "Build server"),
        ("Host", "server.local or 10.0.0.5:3389"),
        ("Username", "user, DOMAIN\\user or user@example.com"),
    ];
    form(s, &fields, "Save")
}

fn folders(s: &State) -> El {
    let Some(machine) = s.machine() else { return label("Select a machine", BODY, muted()) };
    let mut list = col().gap(8.);
    for (i, f) in machine.shared_folders.iter().enumerate() {
        list = list.child(folder(s, machine.id, i, f));
    }
    list.child(form(s, &[("Share name", "projects"), ("Local directory", "C:\\Projects")], "Share"))
}

fn folder(s: &State, id: Uuid, i: usize, f: &SharedFolderConfig) -> El {
    let names = col()
        .grow(1.)
        .min_w(0.)
        .child(label(f.share_name.clone(), STRONG, fg()).truncate())
        .child(label(f.local_path.display().to_string(), SMALL, faint()).truncate());
    let live = s.desktop.sessions.get(&id).and_then(|v| v.folders.get(i));
    let action = match live {
        Some((_, mounted)) => mount_button(id, i, *mounted),
        None => folder_mode(i, f.read_only),
    };
    row().w_full().gap(10.).items_center().child(icon(&glyphs::FOLDER, 16.).color(warn())).child(names).child(action)
}

fn mount_button(id: Uuid, i: usize, mounted: bool) -> El {
    button(&format!("mount/{i}"), if mounted { "Unmount" } else { "Mount" }, move |s| {
        if let Some(v) = s.desktop.sessions.get_mut(&id) {
            v.mount(i);
        }
    })
}

fn folder_mode(i: usize, read_only: bool) -> El {
    let mode = if read_only { "Read only" } else { "Read/write" };
    button(&format!("mode/{i}"), mode, move |s| {
        let folder = &mut s.config.machines[s.selected].shared_folders[i];
        folder.read_only = !folder.read_only;
        s.persist();
    })
}

fn save(s: &mut State) {
    if s.panel == Login {
        return connection::connect(s);
    }
    let [name, value, extra] = s.fields.each_ref().map(|e| e.text.trim().to_owned());
    if name.is_empty() {
        return;
    }
    match s.panel {
        Group => {
            s.config.groups.push(MachineGroup { id: Uuid::new_v4(), name, sort_order: s.config.groups.len() as i32 })
        }
        Rename => s.config.groups[s.group].name = name,
        _ if value.is_empty() => return,
        Machine | Edit => save_machine(s, name, value, extra),
        Folders => return add_folder(s, name, value),
        _ => return,
    }
    s.commit();
}

fn save_machine(s: &mut State, name: String, address: String, user: String) {
    if s.panel == Machine {
        let Some(group) = s.config.groups.get(s.group).map(|g| g.id) else { return };
        s.selected = s.config.machines.len();
        s.config.machines.push(MachineProfile::new(Uuid::new_v4(), group, address.clone()));
    }
    let m = &mut s.config.machines[s.selected];
    let before = (m.host.clone(), m.port, m.username.clone());
    m.display_name = name;
    m.set_address(&address);
    m.username = user;
    let moved = before != (m.host.clone(), m.port, m.username.clone());
    if moved && m.remember_password {
        let id = m.id;
        connection::forget_password(s, id);
    }
}

fn add_folder(s: &mut State, share_name: String, path: String) {
    let machine = &s.config.machines[s.selected];
    if !rsrdp_core::paths::safe_component(&share_name)
        || share_name.eq_ignore_ascii_case("transfer")
        || machine.shared_folders.iter().any(|f| f.share_name.eq_ignore_ascii_case(&share_name))
    {
        return;
    }
    let folder = SharedFolderConfig {
        id: Uuid::new_v4(),
        share_name,
        local_path: path.into(),
        read_only: true,
        auto_mount: true,
    };
    s.config.machines[s.selected].shared_folders.push(folder);
    s.commit();
}
