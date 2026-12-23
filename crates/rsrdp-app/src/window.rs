//! The main window: its size is remembered between runs, and saved along with the open tabs.
use super::{State, clipboard, hub, scenes, workspace};
use rsrdp_core::config::{AppConfig, WindowState};
use rsrdp_platform::paths;
use rune::{AppSpec, Tx};

const MINIMUM: (f32, f32) = (820., 520.);
const DEFAULT: (f32, f32) = (1440., 900.);

/// The window as last closed, read before there is a window to show.
pub fn saved() -> Option<WindowState> {
    let mut dirs = None;
    paths::resolve(&mut dirs).ok()?;
    let mut raw = String::new();
    paths::load(&dirs?.config, &mut raw).ok()?;
    AppConfig::parse(&raw).ok()?.general.window
}

pub fn spec(window: Option<WindowState>) -> AppSpec<State> {
    AppSpec {
        min_size: Some(MINIMUM),
        scenes: scenes::SCENES,
        ..AppSpec::new("rsrdp-client", size(window), State::default, hub::view)
    }
}

fn size(window: Option<WindowState>) -> (f32, f32) {
    let saved = window.map(|w| (w.width as f32, w.height as f32));
    saved.filter(|s| s.0 >= MINIMUM.0 && s.1 >= MINIMUM.1).unwrap_or(DEFAULT)
}

/// Notes the window's size. Full screen and maximized sizes don't replace the one to restore to.
/// The root starts below a title bar drawn inside the window, which the window's size includes.
pub fn record(s: &mut State, [x, y, w, h]: [f32; 4], tx: &mut Tx) {
    if s.desktop.fullscreen {
        return;
    }
    let last = s.config.general.window.unwrap_or_default();
    let next = if tx.window_maximized() {
        WindowState { maximized: true, ..last }
    } else {
        WindowState { width: (x + w).round() as u32, height: (y + h).round() as u32, maximized: false }
    };
    s.unsaved |= s.config.general.window.replace(next) != Some(next);
}

/// Saves on losing focus too, so that a window that is killed rather than closed is remembered.
pub fn focus_changed(s: &mut State, focused: bool, tx: &mut Tx) {
    workspace::window_focus(s, focused, tx);
    if focused {
        clipboard::sync(s);
    } else {
        save(s);
    }
}

pub fn close(s: &mut State, _: &mut Tx) {
    save(s);
    clipboard::discard(s);
}

/// Writes changes to the profile, leaving the status message alone unless that fails.
fn save(s: &mut State) {
    if !std::mem::take(&mut s.unsaved) {
        return;
    }
    let message = std::mem::take(&mut s.message);
    s.persist();
    if s.message.is_empty() {
        s.message = message;
    }
}
