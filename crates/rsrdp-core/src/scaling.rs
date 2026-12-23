pub fn dynamic_dimension(value: u32) -> u16 {
    (value.clamp(200, 8192) & !1) as u16
}

pub struct Fit {
    pub origin: (f64, f64),
    pub scale: f64,
    remote: (u16, u16),
}

impl Fit {
    pub fn new((w, h): (u32, u32), remote: (u16, u16)) -> Option<Self> {
        if w == 0 || h == 0 || remote.0 == 0 || remote.1 == 0 {
            return None;
        }
        let (x, y) = (remote.0 as f64, remote.1 as f64);
        let scale = (w as f64 / x).min(h as f64 / y);
        let origin = ((w as f64 - x * scale) / 2., (h as f64 - y * scale) / 2.);
        Some(Self { origin, scale, remote })
    }
    pub fn pointer(&self, x: f64, y: f64) -> Option<(u16, u16)> {
        let x = (x - self.origin.0) / self.scale;
        let y = (y - self.origin.1) / self.scale;
        let (w, h) = self.remote;
        if !(0.0..=w as f64).contains(&x) || !(0.0..=h as f64).contains(&y) {
            return None;
        }
        Some(((x as u16).min(w - 1), (y as u16).min(h - 1)))
    }
}

pub fn scroll_pointer(point: (u32, u32), offset: (u32, u32), size: (u16, u16)) -> Option<(u16, u16)> {
    let x = point.0.checked_add(offset.0)?;
    let y = point.1.checked_add(offset.1)?;
    (x < size.0.into() && y < size.1.into()).then_some((x as u16, y as u16))
}

#[test]
fn letterboxing() {
    let fit = Fit::new((800, 600), (1600, 900)).unwrap();
    assert_eq!(fit.origin, (0., 75.));
    assert_eq!(fit.pointer(400., 300.), Some((800, 450)));
    assert_eq!(fit.pointer(0., 74.), None);
    assert_eq!(fit.pointer(800., 525.), Some((1599, 899)));
    assert_eq!([0, 701, 9000].map(dynamic_dimension), [200, 700, 8192]);
}
