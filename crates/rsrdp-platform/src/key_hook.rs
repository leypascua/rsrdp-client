/// Whether the compositor can be asked to pass system shortcuts, such as Super, to the focused
/// window. Elsewhere [`Capture`] intercepts them.
pub const COMPOSITOR_INHIBIT: bool = cfg!(target_os = "linux");

#[derive(Clone, Copy)]
pub enum Shortcut {
    Windows(bool),
    AltTab,
    Escape,
    TaskManager,
}

#[cfg(windows)]
mod windows_hook;
#[cfg(windows)]
pub use windows_hook::Capture;

#[cfg(not(windows))]
#[derive(Default)]
pub struct Capture;
#[cfg(not(windows))]
impl Capture {
    pub fn start(&mut self, _: impl Fn(Shortcut) + Send + 'static) {}
    pub fn stop(&mut self) {}
}
