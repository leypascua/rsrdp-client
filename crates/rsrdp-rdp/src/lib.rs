//! Remote desktop session engine.
pub mod clipboard;
mod errors;
mod screen;
mod session;
mod viewport;
pub use errors::describe;
use ironrdp_client::config::{ClipboardType, Config, ConfigBuilder, Destination};
pub use ironrdp_client::rdp::RdpOutputEvent as Event;
pub use ironrdp_client::rdp::{DesktopUpdate, RdpInputEvent as Command, RdpInputSender as Input};
pub use ironrdp_input as input;
use ironrdp_pdu::gcc::ConnectionType;
use ironrdp_tls::{CertificateValidation, CertificateValidationCallback};
use rsrdp_core::config::{AuthPolicy, MachineProfile, ScalingConfig};
pub use screen::Screen;
pub use session::{Viewports, run};
use std::time::Duration;
pub use viewport::Viewport;

pub fn endpoint(m: &MachineProfile) -> String {
    if let Ok(ip) = m.host.parse::<std::net::Ipv6Addr>() {
        return format!("[{ip}]:{}", m.port);
    }
    format!("{}:{}", m.host, m.port)
}

fn base() -> ConfigBuilder {
    ConfigBuilder::new()
        .with_rdpdr(true)
        .with_client_build(1)
        .with_client_dir(r"C:\Windows\System32\mstscax.dll")
        .with_platform(ironrdp_pdu::rdp::capability_sets::MajorPlatformType::WINDOWS)
}

fn options(m: &MachineProfile, view: Viewport) -> anyhow::Result<ConfigBuilder> {
    let view = match m.scaling {
        ScalingConfig::Dynamic => view,
        ScalingConfig::Fixed { width, height, .. } => Viewport { width, height, scale: 100 },
    };
    let cfg = base()
        .with_destination(Destination::new(endpoint(m))?)
        .with_desktop_width(view.width)
        .with_desktop_height(view.height)
        .with_desktop_scale_factor(view.scale)
        .with_graphics_pipeline(true)
        .with_connection_type(ConnectionType::Lan)
        .with_certificate_validation(CertificateValidation::Strict);
    Ok(sign_in(cfg, m))
}

fn sign_in(cfg: ConfigBuilder, m: &MachineProfile) -> ConfigBuilder {
    let mut cfg = cfg
        .with_client_name("rsrdp-client")
        .with_username(m.username.clone())
        .with_tls(m.auth_policy == AuthPolicy::NlaOrTls)
        .with_credssp(true)
        .with_autologon(true)
        .with_tcp_connect_attempt_timeout(Duration::from_secs(10));
    if let Some(domain) = &m.domain {
        cfg = cfg.with_domain(domain.clone());
    }
    cfg
}

pub fn settings(
    m: &MachineProfile,
    password: String,
    verify: CertificateValidationCallback,
    view: Viewport,
) -> anyhow::Result<Config> {
    let clipboard = if m.enable_clipboard { ClipboardType::Enable } else { ClipboardType::Disable };
    let cfg = options(m, view)?;
    cfg.with_password(password).with_clipboard(clipboard).with_certificate_validation_callback(verify).build()
}
