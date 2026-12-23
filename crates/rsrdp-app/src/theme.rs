//! Colors, type, icons and the few widgets every view shares.
use super::State;
use rune::{Color, Cursor, El, Icon, TextStyle, col, el, icon, row, text};

pub fn bg() -> Color {
    Color::srgb(0x0b0d12)
}
pub fn chrome() -> Color {
    Color::srgb(0x10131b)
}
pub fn surface() -> Color {
    Color::srgb(0x161b26)
}
pub fn raised() -> Color {
    Color::srgb(0x1f2634)
}
pub fn line() -> Color {
    Color::srgb(0xffffff).alpha(0.08)
}
pub fn fg() -> Color {
    Color::srgb(0xeef1f7)
}
pub fn muted() -> Color {
    Color::srgb(0x97a0b5)
}
pub fn faint() -> Color {
    Color::srgb(0x646d82)
}
pub fn accent() -> Color {
    Color::srgb(0x4f7dff)
}
pub fn ok() -> Color {
    Color::srgb(0x3ddc97)
}
pub fn warn() -> Color {
    Color::srgb(0xffb547)
}
pub fn danger() -> Color {
    Color::srgb(0xff6675)
}

pub const BODY: TextStyle = TextStyle::new(13.0, 400.0);
pub const SMALL: TextStyle = TextStyle::new(11.5, 400.0);
pub const STRONG: TextStyle = TextStyle::new(13.0, 600.0);
pub const CAPTION: TextStyle = TextStyle::new(10.5, 700.0);
pub const HEADING: TextStyle = TextStyle::new(16.0, 700.0);
pub const TITLE: TextStyle = TextStyle::new(22.0, 700.0);

pub fn label(value: impl Into<String>, style: TextStyle, color: Color) -> El {
    text(value.into()).font(style).color(color)
}

/// Gives any container button behaviour and semantics.
pub fn pressable(base: El, key: &str, name: &str, action: impl Fn(&mut State) + 'static) -> El {
    base.key(key.to_owned())
        .role("button")
        .label(name.to_owned())
        .focusable(true)
        .cursor(Cursor::Pointer)
        .on_press(action)
}

fn pill(key: &str, name: &str, color: Color, action: impl Fn(&mut State) + 'static) -> El {
    pressable(row(), key, name, action).h(34.).px(16.).gap(8.).radius(9.).center().child(label(name, STRONG, color))
}

pub fn button(key: &str, name: &str, action: impl Fn(&mut State) + 'static) -> El {
    pill(key, name, fg(), action).fill(raised()).border(1., line()).hover_fill(Color::srgb(0x2a3346))
}

pub fn primary(key: &str, name: &str, action: impl Fn(&mut State) + 'static) -> El {
    pill(key, name, Color::srgb(0xffffff), action).fill(accent()).hover_fill(Color::srgb(0x6a92ff))
}

pub fn icon_button(key: &str, glyph: &'static Icon, name: &str, action: impl Fn(&mut State) + 'static) -> El {
    pressable(el(), key, name, action)
        .size(32., 32.)
        .radius(8.)
        .center()
        .hover_fill(raised())
        .child(icon(glyph, 16.).color(muted()))
}

pub fn card() -> El {
    col().radius(14.).fill(surface()).border(1., line())
}

pub fn dot(color: Color) -> El {
    el().size(8., 8.).radius(4.).fill(color)
}

/// An icon on a tinted rounded square.
pub fn chip(glyph: &'static Icon, tint: Color, size: f32) -> El {
    el().size(size, size).radius(size * 0.28).center().fill(tint.alpha(0.16)).child(icon(glyph, size * 0.5).color(tint))
}

pub static MONITOR: Icon = Icon {
    name: "monitor",
    view: 16.0,
    body: r#"<path d="M2.5 3.5h11v7h-11zM6 13.5h4M8 10.5v3" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" stroke-linecap="round"/>"#,
};
pub static DOTS: Icon = Icon {
    name: "dots",
    view: 16.0,
    body: r#"<circle cx="3.5" cy="8" r="1.3" fill="currentColor"/><circle cx="8" cy="8" r="1.3" fill="currentColor"/><circle cx="12.5" cy="8" r="1.3" fill="currentColor"/>"#,
};
pub static SPLIT: Icon = Icon {
    name: "split",
    view: 16.0,
    body: r#"<path d="M2.5 3.5h11v9h-11zM8 3.5v9" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/>"#,
};
pub static EXPAND: Icon = Icon {
    name: "expand",
    view: 16.0,
    body: r#"<path d="M6 2.5H2.5V6M10 2.5h3.5V6M6 13.5H2.5V10M10 13.5h3.5V10" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" stroke-linecap="round"/>"#,
};
pub static POWER: Icon = Icon {
    name: "power",
    view: 16.0,
    body: r#"<path d="M8 2v6M4.8 4.3a5.5 5.5 0 1 0 6.4 0" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
};
pub static SIDEBAR_GLYPH: Icon = Icon {
    name: "sidebar",
    view: 16.0,
    body: r#"<path d="M2.5 3.5h11v9h-11zM6 3.5v9M3.8 6h.9M3.8 8h.9" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" stroke-linecap="round"/>"#,
};
