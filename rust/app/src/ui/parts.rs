use std::time::Instant;

use windows_numerics::Matrix3x2;

pub use super::draw::faded;
use super::draw::{rect, v2};
use super::kit::{BOLD, Kit, R, REGULAR, SEMIBOLD};
use super::motion::{Ease, ease};
use crate::view::Icon;

pub const WHITE: u32 = 0xF5F5F7;
pub const LIGHT: u32 = 0xD1D1D6;
pub const PALE: u32 = 0xC7C7CC;
pub const SOFT: u32 = 0xAEAEB2;
pub const GREY: u32 = 0x8E8E93;
pub const CARD: u32 = 0x1C1C1E;
pub const RAISED: u32 = 0x2C2C2E;
pub const LIFTED: u32 = 0x3A3A3C;
pub const BLUE: u32 = 0x0A84FF;
pub const GREEN: u32 = 0x30D158;
pub const YELLOW: u32 = 0xFFD60A;
pub const ORANGE: u32 = 0xFF9F0A;
pub const RED: u32 = 0xFF453A;

pub const ID_ROW: u32 = 100;

pub fn opaque(c: u32) -> u32 {
    0xFF00_0000 | c
}

pub fn row_of(id: u32) -> Option<usize> {
    id.checked_sub(ID_ROW).map(|i| i as usize)
}

pub fn dot(k: &Kit, r: R, color: u32, mark: &str) {
    k.fill_rgb(r, 9.0, color);
    k.text(mark, 11.0, BOLD, 0xFFFFFF, r, 2);
}

pub fn tick(k: &Kit, x: f32, y: f32, color: Option<u32>) {
    let r = rect(x, y, 18.0, 18.0);
    match color {
        Some(c) => dot(k, r, c, "\u{2713}"),
        None => k.stroke(r, 9.0, 0xFF5A5A5E, 1.5),
    }
}

pub const SPIN_MS: f32 = 750.0;

pub fn spin_angle_at(ms: f32) -> f32 {
    360.0 * ease(Ease::InOut, (ms / SPIN_MS).fract())
}

pub fn spinner(k: &Kit, x: f32, y: f32, size: f32, since: Instant) {
    let ms = if super::kit::offscreen() { 0.0 } else { since.elapsed().as_secs_f32() * 1000.0 };
    let centre = v2(x + size / 2.0, y + size / 2.0);
    let old = k.push_transform(Matrix3x2::rotation_around(spin_angle_at(ms), centre));
    k.icon(Icon::Refresh, x, y, size, BLUE, 1.5);
    k.set_transform(old);
}

pub fn link(k: &mut Kit, label: &str, x: f32, y: f32, h: f32, id: u32) {
    let r = rect(x, y, k.measure(label, 12.0, REGULAR) + 4.0, h);
    k.text(label, 12.0, REGULAR, if k.is_hover(id) { 0x409CFF } else { BLUE }, r, 0);
    k.hit(r, id);
}

pub fn button_w(k: &Kit, label: &str) -> f32 {
    k.measure(label, 12.5, SEMIBOLD) + 28.0
}

pub fn rows(k: &mut Kit, view: R, radius: f32, n: usize, row_h: f32, scroll: f32, mut paint: impl FnMut(&mut Kit, usize, R)) {
    let w = view.right - view.left;
    let top = view.top - scroll;
    k.push_clip(view, radius);
    k.hit_clip = Some(view);
    k.fill_rgb(rect(view.left, top, w, n as f32 * row_h), radius, CARD);
    for i in 0..n {
        let r = rect(view.left, top + i as f32 * row_h, w, row_h);
        if r.bottom <= view.top || r.top >= view.bottom {
            continue;
        }
        let id = ID_ROW + i as u32;
        if k.is_hover(id) {
            k.fill(r, 0.0, 0x14FFFFFF);
        }
        paint(k, i, r);
        k.hit(r, id);
    }
    k.hit_clip = None;
    k.pop_clip();
}
