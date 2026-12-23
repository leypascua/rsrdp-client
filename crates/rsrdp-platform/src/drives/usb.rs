//! Finds where USB drives are mounted, from the mount table and sysfs.
use std::{
    collections::HashSet,
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

pub fn mounted() -> Vec<PathBuf> {
    let table = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let mut seen = HashSet::new();
    let usb = entries(&table).filter(|(device, at)| !system(at) && on_usb(device) && seen.insert(device.clone()));
    usb.map(|(_, at)| at).collect()
}

/// `(device, mount point)` of every filesystem backed by a block device.
fn entries(table: &str) -> impl Iterator<Item = (PathBuf, PathBuf)> + '_ {
    table.lines().filter_map(|line| {
        let mut fields = line.split(' ');
        let (device, at) = (fields.next()?, fields.next()?);
        device.starts_with("/dev/").then(|| (unescape(device), unescape(at)))
    })
}

/// The mount table writes spaces and the like as `\040`.
fn unescape(field: &str) -> PathBuf {
    let mut parts = field.split('\\');
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        match part.get(..3).and_then(|code| u8::from_str_radix(code, 8).ok()) {
            Some(byte) => bytes.extend(std::iter::once(byte).chain(part.bytes().skip(3))),
            None => bytes.extend(std::iter::once(b'\\').chain(part.bytes())),
        }
    }
    OsString::from_vec(bytes).into()
}

/// A system installed on a USB disk is not a drive to share.
fn system(at: &Path) -> bool {
    at == Path::new("/") || ["/boot", "/usr", "/var"].iter().any(|root| at.starts_with(root))
}

fn on_usb(device: &Path) -> bool {
    let Ok(device) = device.canonicalize() else { return false };
    let Some(name) = device.file_name() else { return false };
    usb_block(&Path::new("/sys/class/block").join(name))
}

/// Whether the block device, or one underneath it (as with encrypted drives), hangs off USB.
fn usb_block(block: &Path) -> bool {
    let Ok(real) = block.canonicalize() else { return false };
    if real.components().any(|c| c.as_os_str().to_string_lossy().starts_with("usb")) {
        return true;
    }
    let Ok(under) = real.join("slaves").read_dir() else { return false };
    under.flatten().any(|entry| usb_block(&entry.path()))
}

#[test]
fn reads_block_devices_from_the_mount_table() {
    let table = "proc /proc proc rw 0 0\n/dev/sda1 /run/media/me/My\\040Stick vfat rw 0 0\n";
    let found: Vec<_> = entries(table).collect();
    assert_eq!(found, [("/dev/sda1".into(), "/run/media/me/My Stick".into())]);
    assert!(system(Path::new("/boot/efi")) && !system(Path::new("/run/media/me/x")));
}
