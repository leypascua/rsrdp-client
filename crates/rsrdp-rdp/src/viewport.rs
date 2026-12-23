use rsrdp_core::scaling::dynamic_dimension;

/// Remote desktop size in physical pixels, plus the UI scale percentage Windows should render at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    pub width: u16,
    pub height: u16,
    pub scale: u32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self { width: 1440, height: 900, scale: 100 }
    }
}

impl Viewport {
    pub fn from_layout((width, height): (f32, f32), factor: f32) -> Self {
        Self {
            width: dynamic_dimension((width * factor).round() as u32),
            height: dynamic_dimension((height * factor).round() as u32),
            scale: ((factor * 100.0).round() as u32).clamp(100, 500),
        }
    }
}

#[test]
fn hidpi_layout() {
    let view = Viewport::from_layout((800.5, 450.0), 2.0);
    assert_eq!(view, Viewport { width: 1600, height: 900, scale: 200 });
}
