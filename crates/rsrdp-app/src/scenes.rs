use super::*;
use uuid::Uuid;

type Scene = (&'static str, fn(&mut State));
pub const SCENES: &[Scene] = &[
    ("workspace-split", split),
    ("workspace-connecting", connecting),
    ("wireframe-default", populate),
    ("add-machine-modal", |s| {
        populate(s);
        s.open(Panel::Machine)
    }),
    ("login", |s| {
        populate(s);
        s.config.machines[0].username = "CORP\\admin".into();
        s.open(Panel::Login)
    }),
    ("connect-failed", |s| {
        populate(s);
        let detail = "[CredSSP] CredSSP: InvalidToken: status is STATUS_LOGON_FAILURE [0xc000006d]".into();
        s.open(Panel::Failed);
        s.failure = Some(Failure { machine: s.config.machines[0].id, detail });
    }),
    ("empty", |s| s.fixture = true),
    ("active-sessions-popover", |s| {
        populate(s);
        s.open(Panel::Sessions)
    }),
];
pub fn split(s: &mut State) {
    populate(s);
    s.active.clear();
    super::workspace::fixture(s);
}

fn connecting(s: &mut State) {
    populate(s);
    s.active.clear();
    let m = &s.config.machines[0];
    s.desktop.sessions.insert(m.id, super::workspace::Session::new(m));
    s.desktop.select(m.id);
}

fn populate(s: &mut State) {
    s.fixture = true;
    s.config = AppConfig::default();
    for (i, name) in ["server-win01-ph", "pc-home", "VM-IIS1-STGT"].iter().enumerate() {
        let id = 10 + i as u128 * 10;
        let group = s.config.groups[i / 2].id;
        s.config.machines.push(MachineProfile::new(Uuid::from_u128(id), group, name.to_string()));
    }
    s.active = vec![0, 2];
}
