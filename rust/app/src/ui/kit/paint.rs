use super::*;
use crate::ui::parts::*;
pub use crate::ui::draw::{BOLD, REGULAR, SEMIBOLD, ico_image, load_bitmap};
use crate::ui::draw::{Painter, faded};

pub const ID_CLOSE: u32 = 0;

pub type Kit<'a> = Painter<'a, u32>;

impl Kit<'_> {
    pub fn is_hover(&self, id: u32) -> bool {
        self.hover == Some(id)
    }
    pub fn is_pressed(&self, id: u32) -> bool {
        self.pressed == Some(id)
    }

    pub fn swatch(&self, r: R, radius: f32, c: u32, border: u32) {
        let lift = |shift: u32| (((c >> shift) & 0xFF) as f32 * 1.6 + 6.0).min(255.0) as u32;
        self.fade(r, radius, &[(0.0, 0xFF00_0000 | c), (1.0, 0xFF00_0000 | lift(16) << 16 | lift(8) << 8 | lift(0))]);
        self.stroke(r, radius, border, 1.0);
    }

    pub fn switch(&self, x: f32, y: f32, pos: f32) {
        let on = pos >= 0.5;
        self.fill_rgb(rect(x, y, 38.0, 23.0), 11.5, if on { crate::ui::look::theme::switch_on() } else { 0x39393D });
        let kx = x + 2.0 + 15.0 * pos.clamp(0.0, 1.0);
        self.circle(kx + 9.5, y + 11.5, 9.5, 0xFFFFFFFF);
    }

    pub fn close_button(&mut self, x: f32, y: f32) {
        let r = rect(x, y, 22.0, 22.0);
        self.fill_rgb(r, 11.0, if self.is_hover(ID_CLOSE) { LIFTED } else { RAISED });
        self.glyph('\u{E711}', 8.0, SOFT, r);
        self.hit(r, ID_CLOSE);
    }

    pub fn sheet(&self, w: f32, h: f32) {
        self.boxed(rect(2.0, 2.0, w - 4.0, h - 4.0), 16.0, 0xFF141416, 0xFF3A3A3E);
    }

    pub fn row(&mut self, r: R, radius: f32, id: u32) {
        if self.is_hover(id) {
            self.fill_rgb(r, radius, RAISED);
        }
        self.hit(r, id);
    }

    pub fn end_button(&mut self, right: f32, y: f32, size: (f32, f32), label: &str, primary: bool, id: u32) -> f32 {
        let w = self.measure(label, 12.5, SEMIBOLD) + size.0;
        self.button(rect(right - w, y, w, size.1), label, primary, id);
        right - w
    }

    pub fn button(&mut self, r: R, label: &str, primary: bool, id: u32) {
        faded(self, if self.is_hover(id) { 0.85 } else { 1.0 }, |k| {
            k.fill_rgb(r, 9.0, if primary { BLUE } else { RAISED });
            k.text(label, 12.5, SEMIBOLD, if primary { 0xFFFFFF } else { WHITE }, r, 2);
        });
        self.hit(r, id);
    }
}
