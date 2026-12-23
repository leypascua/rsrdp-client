use ironrdp_client::rdp::DesktopUpdate;

/// The client copy of the remote framebuffer, as RGBA bytes.
#[derive(Default)]
pub struct Screen {
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
}

impl Screen {
    /// The changed area of an update as `[x, y, width, height]`.
    pub fn rect(update: &DesktopUpdate) -> [u32; 4] {
        let r = update.region();
        [r.left, r.top, r.right - r.left + 1, r.bottom - r.top + 1].map(u32::from)
    }

    /// Composites one changed region. A new desktop size starts from a blank frame.
    pub fn apply(&mut self, update: &DesktopUpdate) {
        self.resize(update.width().get(), update.height().get());
        let [x, y, width, _] = Self::rect(update).map(|v| v as usize);
        let stride = usize::from(self.width) * 4;
        for (row, line) in update.buffer().chunks_exact(width).enumerate() {
            let start = (y + row) * stride + x * 4;
            convert(line, &mut self.rgba[start..start + width * 4]);
        }
    }

    fn resize(&mut self, width: u16, height: u16) {
        if (width, height) == (self.width, self.height) {
            return;
        }
        (self.width, self.height) = (width, height);
        self.rgba = vec![0; usize::from(width) * usize::from(height) * 4];
    }
}

/// `0x00RRGGBB` words to opaque RGBA bytes.
fn convert(pixels: &[u32], out: &mut [u8]) {
    for (pixel, bytes) in pixels.iter().zip(out.as_chunks_mut::<4>().0) {
        *bytes = ((pixel.swap_bytes() >> 8) | 0xff00_0000).to_le_bytes();
    }
}

#[test]
fn composites_region() {
    use ironrdp_pdu::geometry::InclusiveRectangle;
    let side = std::num::NonZeroU16::new(2).unwrap();
    let region = InclusiveRectangle { left: 1, top: 1, right: 1, bottom: 1 };
    let update = DesktopUpdate::new(vec![0x0011_2233], side, side, region).unwrap();
    let mut screen = Screen::default();
    screen.apply(&update);
    assert_eq!(screen.rgba[12..], [0x11, 0x22, 0x33, 0xff]);
    assert_eq!(screen.rgba[..12], [0; 12]);
}
