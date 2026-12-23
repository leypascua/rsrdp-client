//! The session's drive table, and the watch for USB drives plugged in or removed.
use super::{BRIDGE_ID, Change, Drives, folder_id, router, usb};
use parking_lot::Mutex;
use rsrdp_core::{config::MachineProfile, paths::safe_component};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::Duration,
};

const POLL: Duration = Duration::from_secs(2);
/// Home and USB drives count up from here, so a replugged drive never reuses a live ID.
const FIRST_LOCAL_ID: u32 = 1_000;

pub(super) struct Share {
    pub name: String,
    pub root: PathBuf,
    pub read_only: bool,
    /// Announced as soon as the channel opens.
    pub announce: bool,
    usb: bool,
}

pub(super) struct Table {
    pub drives: BTreeMap<u32, Share>,
    next: u32,
}

pub(super) type Shares = Arc<Mutex<Table>>;

impl Default for Table {
    fn default() -> Self {
        Self { drives: BTreeMap::new(), next: FIRST_LOCAL_ID }
    }
}

impl Table {
    fn unused_name(&self, wanted: &str) -> String {
        let taken = |name: &str| self.drives.values().any(|s| s.name.eq_ignore_ascii_case(name));
        let mut numbered = (2..).map(|n| format!("{wanted}-{n}"));
        std::iter::once(wanted.to_owned()).chain(&mut numbered).find(|n| !taken(n)).unwrap_or_default()
    }

    fn add_local(&mut self, wanted: &str, root: PathBuf, usb: bool) -> (u32, String) {
        let (id, name) = (self.next, self.unused_name(wanted));
        self.next += 1;
        let share = Share { name: name.clone(), root, read_only: false, announce: true, usb };
        self.drives.insert(id, share);
        (id, name)
    }

    fn unplugged(&self, mounted: &[PathBuf]) -> Vec<u32> {
        let gone = self.drives.iter().filter(|(_, s)| s.usb && !mounted.contains(&s.root));
        gone.map(|(&id, _)| id).collect()
    }

    fn plugged<'a>(&self, mounted: &'a [PathBuf]) -> Vec<&'a PathBuf> {
        let known = |path: &Path| self.drives.values().any(|s| s.usb && s.root == path);
        mounted.iter().filter(|path| !known(path)).collect()
    }
}

/// A USB drive is named after its volume, the last part of where it is mounted.
fn volume_name(mount: &Path) -> String {
    let name = mount.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    let clean: String = name.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    if safe_component(&clean) { clean } else { "usb".into() }
}

pub fn prepare(m: &MachineProfile, out: &mut Drives) -> Result<(), String> {
    let mut table = Table::default();
    add_bridge(m, &mut table)?;
    add_folders(m, &mut table)?;
    if m.share_local_drives {
        add_local_drives(&mut table);
    }
    if table.drives.is_empty() && !m.share_local_drives {
        return Ok(());
    }
    let shares = Arc::new(Mutex::new(table));
    out.hotplug = Hotplug(m.share_local_drives.then(|| shares.clone()));
    out.factory = Some(Box::new(router::Factory(shares)));
    Ok(())
}

fn add_bridge(m: &MachineProfile, table: &mut Table) -> Result<(), String> {
    if !m.mount_transfer_bridge {
        return Ok(());
    }
    let mut dirs = None;
    crate::paths::resolve(&mut dirs).map_err(|e| e.to_string())?;
    let root = dirs.ok_or("No transfer directory")?.bridge;
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let share = Share { name: "transfer".into(), root, read_only: false, announce: true, usb: false };
    table.drives.insert(BRIDGE_ID, share);
    Ok(())
}

fn add_folders(m: &MachineProfile, table: &mut Table) -> Result<(), String> {
    for (i, f) in m.shared_folders.iter().enumerate() {
        if !safe_component(&f.share_name) {
            return Err("Invalid share name".into());
        }
        if !f.local_path.is_dir() {
            return Err(format!("The shared folder {} is not available", f.share_name));
        }
        let (name, root) = (f.share_name.clone(), f.local_path.clone());
        let share = Share { name, root, read_only: f.read_only, announce: f.auto_mount, usb: false };
        table.drives.insert(folder_id(i), share);
    }
    Ok(())
}

fn add_local_drives(table: &mut Table) {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if let Some(home) = home.filter(|h| h.is_dir() && h != Path::new("/")) {
        table.add_local("home", home, false);
    }
    for mount in usb::mounted() {
        table.add_local(&volume_name(&mount), mount, true);
    }
}

/// Announces drives plugged in or removed since the last look.
fn rescan(table: &mut Table, mounted: &[PathBuf], notify: &mut impl FnMut(Change) -> bool) {
    for device_id in table.unplugged(mounted) {
        if notify(Change::Removed { device_id }) {
            table.drives.remove(&device_id);
        }
    }
    for mount in table.plugged(mounted) {
        let (device_id, name) = table.add_local(&volume_name(mount), mount.clone(), true);
        if !notify(Change::Added { device_id, name }) {
            table.drives.remove(&device_id);
        }
    }
}

#[derive(Default)]
pub struct Hotplug(Option<Shares>);

/// Stops watching when dropped.
pub struct Watcher(#[allow(dead_code)] Option<mpsc::Sender<()>>);

impl Hotplug {
    pub fn watch(self, mut notify: impl FnMut(Change) -> bool + Send + 'static) -> Watcher {
        let Some(shares) = self.0 else { return Watcher(None) };
        let (stop, stopped) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            while stopped.recv_timeout(POLL) == Err(mpsc::RecvTimeoutError::Timeout) {
                let mounted = usb::mounted();
                rescan(&mut shares.lock(), &mounted, &mut notify);
            }
        });
        Watcher(Some(stop))
    }
}

#[test]
fn a_drive_is_announced_once_and_gets_a_new_id_when_replugged() {
    let (mut table, mut seen) = (Table::default(), vec![]);
    let mut notify = |change| {
        seen.push(match change {
            Change::Added { device_id, name } => format!("+{device_id} {name}"),
            Change::Removed { device_id } => format!("-{device_id}"),
        });
        true
    };
    let stick = [PathBuf::from("/run/media/me/STICK")];
    for mounted in [&stick[..], &stick[..], &[], &stick[..]] {
        rescan(&mut table, mounted, &mut notify);
    }
    assert_eq!(seen, ["+1000 STICK", "-1000", "+1001 STICK"]);
}

#[test]
fn names_stay_unique_and_an_undelivered_drive_is_retried() {
    let mut table = Table::default();
    table.add_local("home", "/home/me".into(), false);
    let mounted = [PathBuf::from("/run/media/me/Home")];
    rescan(&mut table, &mounted, &mut |_| false);
    assert_eq!(table.drives.len(), 1);
    rescan(&mut table, &mounted, &mut |_| true);
    assert_eq!(table.drives.values().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["home", "Home-2"]);
}
