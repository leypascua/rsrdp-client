use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

impl Default for AppConfig {
    fn default() -> Self {
        let groups = ["Local", "Work"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| MachineGroup {
                id: Uuid::from_u128(i as u128 + 1),
                name: name.into(),
                sort_order: i as i32,
            })
            .collect();
        Self { version: 1, general: GeneralSettings::default(), groups, machines: vec![] }
    }
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            keyboard_hook_mode: KeyboardHookMode::WhenFocused,
            fullscreen_escape_chord: "Ctrl+Alt+Home".into(),
            enable_shared_bridge_drive: true,
            clear_bridge_drive_on_exit: false,
            sidebar_collapsed: false,
            open_tabs: vec![],
            window: None,
        }
    }
}

fn enabled() -> bool {
    true
}

impl AppConfig {
    pub fn encode(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }
}

impl MachineProfile {
    pub fn new(id: Uuid, group_id: Uuid, host: String) -> Self {
        Self {
            id,
            group_id,
            display_name: host.clone(),
            host,
            port: 3389,
            username: String::new(),
            domain: None,
            auth_policy: AuthPolicy::NlaRequired,
            scaling: ScalingConfig::Dynamic,
            keyboard_hook_override: None,
            enable_clipboard: true,
            mount_transfer_bridge: true,
            share_local_drives: true,
            remember_password: false,
            shared_folders: vec![],
        }
    }
}

impl MachineProfile {
    /// `host`, or `host:port` when the port isn't the default.
    pub fn address(&self) -> String {
        match (self.port, self.host.contains(':')) {
            (3389, _) => self.host.clone(),
            (port, true) => format!("[{}]:{port}", self.host),
            (port, false) => format!("{}:{port}", self.host),
        }
    }

    /// Accepts `host`, `host:port`, an IPv6 address or `[ipv6]:port`.
    pub fn set_address(&mut self, address: &str) {
        let parts = match address.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
            Some((host, rest)) => Some((host, rest.strip_prefix(':'))),
            None => address.split_once(':').filter(|(_, port)| !port.contains(':')).map(|(h, p)| (h, Some(p))),
        };
        let (host, port) = parts.unwrap_or((address, None));
        self.host = host.into();
        self.port = port.and_then(|p| p.parse().ok()).unwrap_or(3389);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses() {
        let mut m = MachineProfile::new(Uuid::nil(), Uuid::nil(), String::new());
        for (input, host, port) in [
            ("pc", "pc", 3389),
            ("pc:3390", "pc", 3390),
            ("fe80::1", "fe80::1", 3389),
            ("[fe80::1]:3390", "fe80::1", 3390),
        ] {
            m.set_address(input);
            assert_eq!((m.host.as_str(), m.port, m.address()), (host, port, input.to_owned()));
        }
    }
    #[test]
    fn profile_round_trip() {
        let mut config = AppConfig::default();
        let id = Uuid::from_u128(3);
        config.machines.push(MachineProfile::new(id, config.groups[0].id, "host".into()));
        let text = config.encode().unwrap();
        assert!(!text.contains("password"));
        assert_eq!(AppConfig::parse(&text).unwrap(), config);
    }
    #[test]
    fn profiles_saved_with_applications_still_load() {
        let mut config = AppConfig::default();
        config.machines.push(MachineProfile::new(Uuid::nil(), config.groups[0].id, "host".into()));
        let old = config.encode().unwrap() + "\n[[machines.applications]]\nname = \"Notepad\"\n";
        assert_eq!(AppConfig::parse(&old).unwrap(), config);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    pub version: u32, // 1
    pub general: GeneralSettings,
    pub groups: Vec<MachineGroup>,
    pub machines: Vec<MachineProfile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneralSettings {
    pub keyboard_hook_mode: KeyboardHookMode, // default: WhenFocused
    pub fullscreen_escape_chord: String,      // default: "Ctrl+Alt+Home"
    pub enable_shared_bridge_drive: bool,     // default: true (mounts \\tsclient\transfer)
    pub clear_bridge_drive_on_exit: bool,     // default: false
    #[serde(default)]
    pub sidebar_collapsed: bool,
    /// Machines with a session tab, the one last looked at at the end.
    #[serde(default)]
    pub open_tabs: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowState>,
}

/// The main window as last left: its size when not maximized, in logical points.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowState {
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyboardHookMode {
    WhenFocused,
    FullscreenOnly,
    Never,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineGroup {
    pub id: Uuid,
    pub name: String, // e.g., "Local", "Work"
    pub sort_order: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineProfile {
    pub id: Uuid,
    pub group_id: Uuid,
    pub display_name: String, // e.g., "server-win01-ph"
    pub host: String,         // hostname or IP
    pub port: u16,            // default: 3389
    pub username: String,
    pub domain: Option<String>,
    pub auth_policy: AuthPolicy,
    pub scaling: ScalingConfig,
    pub keyboard_hook_override: Option<KeyboardHookMode>,
    pub enable_clipboard: bool,      // default: true
    pub mount_transfer_bridge: bool, // default: true
    /// Share this computer's home folder and USB drives (on Windows, every drive).
    #[serde(default = "enabled")]
    pub share_local_drives: bool,
    /// A password for this machine is stored in the OS keyring.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remember_password: bool,
    pub shared_folders: Vec<SharedFolderConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthPolicy {
    /// CredSSP / NLA (uses Windows native SSPI on Windows when possible, or pure-Rust sspi crate)
    NlaRequired,
    /// Offer CredSSP and fall back to TLS + INFO_AUTOLOGON
    NlaOrTls,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScalingConfig {
    /// Uses MS-RDPEDISP (debounced 200ms) to resize remote desktop to exact pane pixel size & DPI
    Dynamic,
    /// Fixed remote desktop dimensions with client-side presentation policy
    Fixed { width: u16, height: u16, presentation: FixedPresentation },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FixedPresentation {
    /// Aspect-ratio preserving GPU scale (letterboxed)
    Fit,
    /// 1:1 unscaled pixels with pan/scrollbars
    Scroll,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedFolderConfig {
    pub id: Uuid,
    pub share_name: String, // Visible as \\tsclient\<share_name> (ASCII/Unicode non-empty, no NUL/slashes)
    pub local_path: PathBuf,
    pub read_only: bool,  // Enforced at RdpdrBackend IRP layer
    pub auto_mount: bool, // Mounted on session connect
}
