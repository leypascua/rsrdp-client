use super::{BRIDGE_ID, Change, Drives, folder_id};
use ironrdp_rdpdr_native::{
    LogicalDrive, LogicalDriveChange, LogicalDriveSelection, LogicalDriveSet, LogicalDriveWatcher, RedirectedDrive,
    WindowsRdpdrBackendFactory,
};
use rsrdp_core::config::MachineProfile;

#[derive(Default)]
pub struct Hotplug(Option<LogicalDriveSelection>);

pub struct Watcher(#[allow(dead_code)] Option<LogicalDriveWatcher>);

pub fn prepare(m: &MachineProfile, out: &mut Drives) -> Result<(), String> {
    let (mut roots, mut initial) = (vec![], vec![]);
    if m.mount_transfer_bridge {
        bridge(&mut roots)?;
        initial.push(BRIDGE_ID);
    }
    add_folders(m, &mut roots, &mut initial)?;
    let factory = WindowsRdpdrBackendFactory::from_drive_configuration(roots, initial).map_err(|e| format!("{e:?}"))?;
    let mut factory = factory.with_dynamic_drives(true);
    if m.share_local_drives {
        let selection = LogicalDriveSelection::new(LogicalDriveSet::ALL);
        factory = factory.with_logical_drives(selection.clone()).map_err(|e| format!("{e:?}"))?;
        out.hotplug = Hotplug(Some(selection));
    }
    out.factory = Some(Box::new(factory));
    Ok(())
}

impl Hotplug {
    pub fn watch(self, mut notify: impl FnMut(Change) -> bool + Send + 'static) -> Watcher {
        let spawn = |selection| LogicalDriveWatcher::spawn(selection, move |change| notify(convert(change))).ok();
        Watcher(self.0.and_then(spawn))
    }
}

fn convert(change: LogicalDriveChange) -> Change {
    let added = |d: LogicalDrive| Change::Added { device_id: d.device_id(), name: d.display_name() };
    match change {
        LogicalDriveChange::Arrived(drive) => added(drive),
        LogicalDriveChange::Removed(drive) => Change::Removed { device_id: drive.device_id() },
    }
}

fn add_folders(m: &MachineProfile, roots: &mut Vec<RedirectedDrive>, initial: &mut Vec<u32>) -> Result<(), String> {
    for (i, f) in m.shared_folders.iter().enumerate() {
        let id = folder_id(i);
        if !rsrdp_core::paths::safe_component(&f.share_name) {
            return Err("Invalid share name".into());
        }
        let root = RedirectedDrive::new(id, f.share_name.clone(), f.local_path.clone(), f.read_only);
        roots.push(root.map_err(|e| format!("{e:?}"))?);
        if f.auto_mount {
            initial.push(id);
        }
    }
    Ok(())
}

fn bridge(roots: &mut Vec<RedirectedDrive>) -> Result<(), String> {
    let mut dirs = None;
    crate::paths::resolve(&mut dirs).map_err(|e| e.to_string())?;
    let path = dirs.ok_or("No transfer directory")?.bridge;
    std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    let drive = RedirectedDrive::new(BRIDGE_ID, "transfer", path, false);
    roots.push(drive.map_err(|e| format!("{e:?}"))?);
    Ok(())
}
