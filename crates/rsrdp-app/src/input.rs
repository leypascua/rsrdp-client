//! Forwards local keyboard and mouse input to the remote session under it.
use super::{
    State,
    workspace::{self, Locks},
};
use rsrdp_core::scaling::Fit;
use rsrdp_rdp::input::{MouseButton, MousePosition, Operation, Operation::*, Scancode, WheelRotations};
use rune::{Drag, El, Phase, PhysicalInput, PhysicalKeyCode, PointerButton, Tx, WheelEvent};
use rune_window::keyboard::{PhysicalKey, scancode::to_win32_scancode};
use uuid::Uuid;

/// Wheel rotation units per notch, and per point of trackpad travel.
const NOTCH: f32 = 120.;
const PER_POINT: f32 = 3.;

/// Turns a point on the element showing the letterboxed desktop into desktop coordinates.
fn locate(remote: (u16, u16), (w, h): (f32, f32), (x, y): (f32, f32)) -> Option<(u16, u16)> {
    Fit::new((w as u32, h as u32), remote)?.pointer(x.into(), y.into())
}

/// Makes `view` a remote surface: pointer, wheel and physical keys go to session `id`.
pub fn interactive(view: El, id: Uuid, remote: (u16, u16)) -> El {
    let view = view
        .focusable(true)
        .pointer_buttons([PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle])
        .on_drag(move |s: &mut State, e, tx| press(s, id, remote, e, tx.button()))
        .on_pointer_move_local(move |s: &mut State, e, _| {
            if !e.pressing {
                send(s, id, moved(remote, (e.w, e.h), (e.x, e.y)).into_iter().collect());
            }
        });
    keys(view, id)
}

fn keys(view: El, id: Uuid) -> El {
    view.on_wheel(move |s: &mut State, e: WheelEvent, _| {
        wheel(s, id, e);
        true
    })
    .on_physical_input(move |s: &mut State, event, tx| key(s, id, event, tx))
    .on_focus_change(move |s: &mut State, focused, tx| workspace::focus(s, id, focused, tx))
    .on_hover_change(move |s: &mut State, hovered, tx| workspace::hover(s, id, hovered, tx))
}

fn send(s: &mut State, id: Uuid, operations: Vec<Operation>) {
    if operations.is_empty() {
        return;
    }
    if let Some(session) = s.desktop.sessions.get_mut(&id) {
        session.send(operations);
    }
}

fn moved(remote: (u16, u16), size: (f32, f32), point: (f32, f32)) -> Option<Operation> {
    let (x, y) = locate(remote, size, point)?;
    Some(MouseMove(MousePosition { x, y }))
}

fn press(s: &mut State, id: Uuid, remote: (u16, u16), e: &Drag, button: PointerButton) {
    let button = match button {
        PointerButton::Primary => MouseButton::Left,
        PointerButton::Secondary => MouseButton::Right,
        PointerButton::Middle => MouseButton::Middle,
        _ => return,
    };
    let mut operations: Vec<_> = moved(remote, (e.w, e.h), (e.x, e.y)).into_iter().collect();
    if matches!(e.phase, Phase::Down) && !operations.is_empty() {
        operations.push(MouseButtonPressed(button));
    }
    if matches!(e.phase, Phase::Up) {
        operations.push(MouseButtonReleased(button));
    }
    send(s, id, operations);
}

fn wheel(s: &mut State, id: Uuid, e: WheelEvent) {
    let Some(session) = s.desktop.sessions.get_mut(&id) else { return };
    // Content moving down is the wheel rolling away from the user; horizontal is mirrored.
    let vertical = e.ticks.map_or(e.dy * PER_POINT, |ticks| ticks * NOTCH);
    let horizontal = -e.ticks_x.map_or(e.dx * PER_POINT, |ticks| ticks * NOTCH);
    session.scroll((horizontal, vertical));
}

/// Takes the whole units out of an accumulating wheel delta.
pub fn rotations(pending: &mut f32, is_vertical: bool) -> Option<Operation> {
    let units = pending.clamp(-255., 255.) as i16;
    *pending -= f32::from(units);
    (units != 0).then_some(WheelRotations(WheelRotations { is_vertical, rotation_units: units }))
}

fn scancode(key: PhysicalKeyCode) -> Option<Scancode> {
    match key {
        // Rune gives the codes Windows uses internally, which RDP reads differently.
        PhysicalKeyCode::NumLock => Some(Scancode::from_u8(false, 0x45)),
        // Pause is a key sequence in RDP; its bare code would toggle NumLock.
        PhysicalKeyCode::Pause => None,
        _ => {
            let code = to_win32_scancode(PhysicalKey::Code(key))?;
            Some(Scancode::from_u16(u16::try_from(code).ok()?))
        }
    }
}

fn is_lock(key: PhysicalKeyCode) -> bool {
    use PhysicalKeyCode::{CapsLock, NumLock, ScrollLock};
    matches!(key, CapsLock | NumLock | ScrollLock)
}

/// Passes a key on, first making sure the server has the same lock keys on as this computer.
fn forward(s: &mut State, id: Uuid, key: PhysicalKeyCode, pressed: bool, tx: &mut Tx) -> bool {
    let Some(code) = scancode(key) else { return false };
    let Some(session) = s.desktop.sessions.get_mut(&id) else { return true };
    if pressed {
        let state = tx.key_modifier_state();
        session.sync_locks(Locks { scroll: state.scroll_lock(), num: state.num_lock(), caps: state.caps_lock() });
    }
    session.send(vec![if pressed { KeyPressed(code) } else { KeyReleased(code) }]);
    // This computer's state may not show the toggle yet, so the next key checks again.
    if pressed && is_lock(key) {
        session.forget_locks();
    }
    true
}

fn key(s: &mut State, id: Uuid, event: &PhysicalInput, tx: &mut Tx) -> bool {
    match event {
        PhysicalInput::Key { key, mods, pressed, repeat, .. } => {
            if *pressed && mods.ctrl && mods.alt && local_chord(s, id, *key, *repeat, tx) {
                return true;
            }
            if *pressed && stays_local(s, id, *key) {
                return false;
            }
            forward(s, id, *key, *pressed, tx)
        }
        PhysicalInput::FocusLost => {
            release(s, id);
            false
        }
        _ => false,
    }
}

/// Acts on the Ctrl+Alt chords this client keeps for itself, as `mstsc` does.
fn local_chord(s: &mut State, id: Uuid, key: PhysicalKeyCode, repeat: bool, tx: &mut Tx) -> bool {
    use PhysicalKeyCode::{End, Enter, Home, Insert, NumpadEnter};
    match key {
        // Hands the keyboard, system shortcuts included, back to this computer.
        Home => {
            tx.blur();
            s.desktop.leave_fullscreen(tx);
        }
        Insert | End if !repeat => workspace::send_cad(s, id),
        Enter | NumpadEnter if !repeat => workspace::toggle_fullscreen(s, id, tx),
        Insert | End | Enter | NumpadEnter => {}
        _ => return false,
    }
    true
}

/// Super belongs to this computer unless the desktop is taking system shortcuts.
fn stays_local(s: &State, id: Uuid, key: PhysicalKeyCode) -> bool {
    matches!(key, PhysicalKeyCode::SuperLeft | PhysicalKeyCode::SuperRight) && !s.desktop.captures(id)
}

fn release(s: &mut State, id: Uuid) {
    if let Some(session) = s.desktop.sessions.get_mut(&id) {
        session.release();
    }
}

#[test]
fn extended_keys_keep_their_prefix() {
    assert_eq!(scancode(PhysicalKeyCode::KeyA), Some(Scancode::from_u16(0x1e)));
    assert_eq!(scancode(PhysicalKeyCode::ArrowLeft), Some(Scancode::from_u16(0xe04b)));
    assert_eq!(scancode(PhysicalKeyCode::SuperLeft), Some(Scancode::from_u16(0xe05b)));
}

#[test]
fn lock_and_numpad_keys_use_the_rdp_codes() {
    use PhysicalKeyCode::*;
    assert_eq!(scancode(NumLock), Some(Scancode::from_u8(false, 0x45)));
    assert_eq!(scancode(Pause), None);
    assert_eq!(scancode(Numpad4), Some(Scancode::from_u8(false, 0x4b)));
    assert_eq!(scancode(NumpadDivide), Some(Scancode::from_u8(true, 0x35)));
    assert_eq!(scancode(NumpadEnter), Some(Scancode::from_u8(true, 0x1c)));
}

#[test]
fn coordinates_follow_letterboxing() {
    assert_eq!(locate((1600, 900), (800., 600.), (400., 300.)), Some((800, 450)));
}
