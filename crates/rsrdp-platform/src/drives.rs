//! Drive redirection: the transfer drive, configured folders and this computer's own drives.
use ironrdp_rdpdr::backend::RdpdrBackendFactory;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod router;
#[cfg(target_os = "linux")]
mod usb;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::{Hotplug, Watcher, prepare};
#[cfg(windows)]
pub use windows::{Hotplug, Watcher, prepare};

/// Device IDs of configured drives. Windows drive letters take `1..=26`.
pub const BRIDGE_ID: u32 = 27;

pub const fn folder_id(index: usize) -> u32 {
    BRIDGE_ID + 1 + index as u32
}

/// A local drive plugged in or removed during a session.
pub enum Change {
    Added { device_id: u32, name: String },
    Removed { device_id: u32 },
}

/// What one session redirects. [`Hotplug::watch`] reports later changes until its [`Watcher`] drops.
#[derive(Default)]
pub struct Drives {
    pub factory: Option<Box<dyn RdpdrBackendFactory + Send>>,
    pub hotplug: Hotplug,
}

#[cfg(not(any(windows, target_os = "linux")))]
pub use unsupported::{Hotplug, Watcher, prepare};
#[cfg(not(any(windows, target_os = "linux")))]
mod unsupported {
    #[derive(Default)]
    pub struct Hotplug;
    pub struct Watcher;
    impl Hotplug {
        pub fn watch(self, _: impl FnMut(super::Change) -> bool + Send + 'static) -> Watcher {
            Watcher
        }
    }
    pub fn prepare(_: &rsrdp_core::config::MachineProfile, _: &mut super::Drives) -> Result<(), String> {
        Ok(())
    }
}
