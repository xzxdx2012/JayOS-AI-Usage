use super::draw::{rect, rgb};
use super::kit::{Kit, Panel, PopupKind, R, REGULAR, SEMIBOLD, VK_BACKSPACE, VK_ENTER, VK_ESC};
use super::parts::*;
use super::settings::{BACKGROUNDS, hex, hex6};
use super::system::{Cmd, Ctx};
use crate::i18n::t;

pub const SIZE: (f32, f32) = (360.0, 570.0);
pub const MAX_LUM: f32 = 0.28;

const SV: R = R { left: 23.0, top: 53.0, right: 321.0, bottom: 219.0 };
const TRACK_X: f32 = 22.0;
const TRACK_W: f32 = 300.0;
const FIELD_W: u32 = 596;
const FIELD_H: u32 = 332;

const ID_CANCEL: u32 = 2;
const ID_APPLY: u32 = 3;
const ID_SV: u32 = 10;
const ID_HUE: u32 = 11;
const ID_BRI: u32 = 12;
const ID_HEX: u32 = 13;
const ID_PRESET: u32 = 100;
const ID_RECENT: u32 = 200;

pub fn hsv(h: f32, s: f32, v: f32) -> u32 {
    let (r, g, b) = hsv_f(h, s, v);
    let c = |x: f32| (x * 255.0).round().clamp(0.0, 255.0) as u32;
    (c(r) << 16) | (c(g) << 8) | c(b)
}

fn hsv_f(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let h = (h % 360.0 + 360.0) % 360.0 / 60.0;
    let i = h.floor();
    let f = h - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i as i32 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

pub fn to_hsv(c: u32) -> (f32, f32, f32) {
    let r = ((c >> 16) & 0xFF) as f32 / 255.0;
    let g = ((c >> 8) & 0xFF) as f32 / 255.0;
    let b = (c & 0xFF) as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let mut h = 0.0;
    if d > 0.0 {
        h = if max == r {
            60.0 * (((g - b) / d) % 6.0)
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
    }
    if h < 0.0 {
        h += 360.0;
    }
    (h, if max > 0.0 { d / max } else { 0.0 }, max)
}

fn lum(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn cap(h: f32, s: f32) -> f32 {
    let (r, g, b) = hsv_f(h, s, 1.0);
    let l = lum(r, g, b);
    if l > MAX_LUM { MAX_LUM / l } else { 1.0 }
}

pub fn final_color(h: f32, s: f32, v: f32) -> u32 {
    hsv(h, s, v.clamp(0.0, 1.0) * cap(h, s))
}

pub fn from_color(c: u32) -> (f32, f32, f32) {
    let (h, s, v) = to_hsv(c);
    (h, s, (v / cap(h, s)).min(1.0))
}

pub fn render_field(hue: f32, w: u32, h: u32) -> Vec<u8> {
    let mut px = vec![0u8; (w * h * 4) as usize];
    for x in 0..w {
        let s = x as f32 / (w - 1) as f32;
        let (r1, g1, b1) = hsv_f(hue, s, 1.0);
        let c = cap(hue, s);
        for y in 0..h {
            let k = (1.0 - y as f32 / (h - 1) as f32) * c;
            let o = ((y * w + x) * 4) as usize;
            px[o] = (b1 * k * 255.0).round() as u8;
            px[o + 1] = (g1 * k * 255.0).round() as u8;
            px[o + 2] = (r1 * k * 255.0).round() as u8;
            px[o + 3] = 255;
        }
    }
    px
}

pub fn add_recent(list: &[u32], c: u32) -> Vec<u32> {
    if BACKGROUNDS.iter().any(|(_, p)| *p == c) {
        return list.to_vec();
    }
    std::iter::once(c).chain(list.iter().copied().filter(|x| *x != c)).take(8).collect()
}

pub struct Picker {
    cx: Ctx,
    h: f32,
    s: f32,
    v: f32,
    hex: String,
    hex_focus: bool,
    field: Option<(f32, windows::Win32::Graphics::Direct2D::ID2D1Bitmap1)>,
    applied: bool,
}

impl Picker {
    pub fn new(cx: Ctx) -> Self {
        let (h, s, v) = from_color(cx.settings.panel_bg);
        Picker { cx, h, s, v, hex: hex(final_color(h, s, v)), hex_focus: false, field: None, applied: false }
    }

    fn final_color(&self) -> u32 {
        final_color(self.h, self.s, self.v)
    }

    fn changed(&mut self, from_hex: bool) -> Vec<Cmd> {
        if !from_hex {
            self.hex = hex(self.final_color());
        }
        vec![Cmd::Preview(Some(self.final_color()))]
    }

    fn set_color(&mut self, c: u32, from_hex: bool) -> Vec<Cmd> {
        (self.h, self.s, self.v) = from_color(c);
        self.changed(from_hex)
    }

    fn apply(&mut self) -> Vec<Cmd> {
        let c = self.final_color();
        let mut s = self.cx.settings.clone();
        (s.panel_bg, s.theme) = (c, "dark".into());
        s.panel_bg_recent = add_recent(&s.panel_bg_recent, c);
        self.applied = true;
        vec![Cmd::Settings(Box::new(s)), Cmd::Close(PopupKind::Picker)]
    }

    fn swatch(&self, k: &mut Kit, c: u32, x: f32, y: f32, id: u32) {
        let r = rect(x, y, 26.0, 26.0);
        k.swatch(r, 7.0, c, if k.is_hover(id) { 0xFFF5F5F7 } else { 0x55FFFFFF });
        k.hit(r, id);
    }
}

fn thumb(k: &Kit, cx: f32, cy: f32, fill: u32) {
    k.circle(cx, cy, 9.5, 0x55000000);
    k.circle(cx, cy, 8.0, 0xFF00_0000 | fill);
    k.ring(cx, cy, 6.75, rgb(0xFFFFFF, 1.0), 2.5);
}

fn heading(k: &Kit, text: &str, y: f32) {
    k.text(&t(text), 11.0, SEMIBOLD, GREY, rect(TRACK_X, y, 200.0, 15.0), 0);
}

#[allow(clippy::too_many_arguments)]
fn slider(k: &mut Kit, title: &str, y: f32, stops: &[(f32, u32)], border: u32, at: f32, fill: u32, id: u32) {
    heading(k, title, y);
    let track = rect(TRACK_X, y + 23.0, TRACK_W, 12.0);
    k.gradient(track, 6.0, stops, (track.left, 0.0), (track.right, 0.0));
    k.stroke(track, 6.0, border, 1.0);
    thumb(k, TRACK_X + at * TRACK_W, y + 29.0, fill);
    k.hit_drag(rect(TRACK_X - 6.0, y + 19.0, TRACK_W + 12.0, 20.0), id);
}

impl Panel for Picker {
    fn kind(&self) -> PopupKind {
        PopupKind::Picker
    }

    fn forget_device(&mut self) {
        self.field = None;
    }

    fn size(&self) -> (f32, f32) {
        SIZE
    }

    fn paint(&mut self, k: &mut Kit) {
        let (w, h) = SIZE;
        k.boxed(rect(0.5, 0.5, w - 1.0, h - 1.0), 18.0, 0xFF1C1C1F, 0xFF3A3A3D);
        k.text(&t("Custom background colour"), 14.0, SEMIBOLD, WHITE, rect(22.0, 18.0, 260.0, 22.0), 0);
        k.close_button(300.0, 18.0);

        if self.field.as_ref().is_none_or(|(hue, _)| (*hue - self.h).abs() > 0.01) {
            let px = render_field(self.h, FIELD_W, FIELD_H);
            self.field = k.g.bitmap(FIELD_W, FIELD_H, &px).ok().map(|b| (self.h, b));
        }
        let frame = rect(SV.left - 1.0, SV.top - 1.0, SV.right - SV.left + 2.0, SV.bottom - SV.top + 2.0);
        if let Some((_, bmp)) = &self.field {
            k.image(bmp, SV, 9.0);
        }
        k.stroke(frame, 10.0, 0x33FFFFFF, 1.0);
        let fin = self.final_color();
        thumb(k, SV.left + self.s * (SV.right - SV.left), SV.top + (1.0 - self.v) * (SV.bottom - SV.top), fin);
        k.hit_drag(frame, ID_SV);

        let rainbow: Vec<(f32, u32)> = (0..=6).map(|i| (i as f32 / 6.0, 0xFF00_0000 | hsv(i as f32 * 60.0, 1.0, 1.0))).collect();
        slider(k, "Hue", 234.0, &rainbow, 0, self.h / 360.0, hsv(self.h, 1.0, 1.0), ID_HUE);
        let dark_to_light = [(0.0, 0xFF000000), (1.0, 0xFF00_0000 | final_color(self.h, self.s, 1.0))];
        slider(k, "Brightness", 283.0, &dark_to_light, 0x33FFFFFF, self.v, fin, ID_BRI);
        k.text(&format!("{:.0}%", self.v * 100.0), 11.0, SEMIBOLD, PALE, rect(TRACK_X, 283.0, TRACK_W, 15.0), 1);

        let tile = rect(22.0, 336.0, 54.0, 54.0);
        k.fade(tile, 12.0, &[(0.0, 0xFF000000), (0.45, 0xFF00_0000 | fin), (1.0, 0xFF00_0000 | fin)]);
        k.stroke(tile, 12.0, 0x44FFFFFF, 1.0);
        let hb = rect(88.0, 349.0, 234.0, 28.0);
        k.boxed(hb, 8.0, opaque(RAISED), opaque(if self.hex_focus { BLUE } else { 0x3A3A3D }));
        let shown = if self.hex_focus { format!("{}|", self.hex) } else { self.hex.clone() };
        k.text(&shown, 13.0, REGULAR, WHITE, rect(hb.left + 9.0, hb.top, hb.right - hb.left - 18.0, 28.0), 0);
        k.hit(hb, ID_HEX);

        heading(k, "Presets", 406.0);
        for (i, (_, c)) in BACKGROUNDS.iter().enumerate() {
            self.swatch(k, *c, TRACK_X + i as f32 * 34.0, 429.0, ID_PRESET + i as u32);
        }
        let recent = &self.cx.settings.panel_bg_recent;
        if !recent.is_empty() {
            heading(k, "Recent", 469.0);
            for (i, c) in recent.iter().take(8).enumerate() {
                self.swatch(k, *c, TRACK_X + i as f32 * 34.0, 492.0, ID_RECENT + i as u32);
            }
        }

        let left = k.end_button(w - 22.0, h - 50.0, (36.0, 30.0), &t("Apply"), true, ID_APPLY);
        k.end_button(left - 8.0, h - 50.0, (32.0, 30.0), &t("Cancel"), false, ID_CANCEL);
    }

    fn click(&mut self, id: u32) -> Vec<Cmd> {
        self.hex_focus = id == ID_HEX;
        match id {
            ID_CANCEL => self.close(),
            ID_APPLY => self.apply(),
            _ => {
                let recent = id.checked_sub(ID_RECENT).and_then(|i| self.cx.settings.panel_bg_recent.get(i as usize).copied());
                let preset = id.checked_sub(ID_PRESET).and_then(|i| BACKGROUNDS.get(i as usize)).map(|b| b.1);
                recent.or(preset).map(|c| self.set_color(c, false)).unwrap_or_default()
            }
        }
    }

    fn drag(&mut self, id: u32, x: f32, y: f32) -> Vec<Cmd> {
        self.hex_focus = false;
        match id {
            ID_SV => {
                self.s = ((x - SV.left) / (SV.right - SV.left)).clamp(0.0, 1.0);
                self.v = (1.0 - (y - SV.top) / (SV.bottom - SV.top)).clamp(0.0, 1.0);
            }
            ID_HUE => self.h = ((x - TRACK_X) / TRACK_W * 360.0).clamp(0.0, 359.9),
            ID_BRI => self.v = ((x - TRACK_X) / TRACK_W).clamp(0.0, 1.0),
            _ => return Vec::new(),
        }
        self.changed(false)
    }

    fn wheel(&mut self, delta: i32) -> Vec<Cmd> {
        self.v = (self.v + delta.signum() as f32 * 0.02).clamp(0.0, 1.0);
        self.changed(false)
    }

    fn key(&mut self, vk: u32) -> Vec<Cmd> {
        match vk {
            VK_ESC => self.close(),
            VK_ENTER => self.apply(),
            VK_BACKSPACE if self.hex_focus => {
                self.hex.pop();
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn char(&mut self, c: char) -> Vec<Cmd> {
        if !self.hex_focus || !(c.is_ascii_hexdigit() || c == '#') {
            return Vec::new();
        }
        if c == '#' {
            self.hex = "#".into();
            return Vec::new();
        }
        if !self.hex.starts_with('#') {
            self.hex.insert(0, '#');
        }
        if self.hex.len() >= 7 {
            self.hex = "#".into();
        }
        self.hex.push(c.to_ascii_uppercase());
        match hex6(&self.hex[1..]) {
            Some(col) => self.set_color(col, true),
            None => Vec::new(),
        }
    }

    fn sync(&mut self, cx: &Ctx) {
        self.cx = cx.clone();
    }

    fn closing(&mut self) -> Vec<Cmd> {
        if self.applied { Vec::new() } else { vec![Cmd::Preview(None)] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum_of(c: u32) -> f32 {
        let f = |s: u32| ((c >> s) & 0xFF) as f32 / 255.0;
        lum(f(16), f(8), f(0))
    }

    #[test]
    fn hsv_round_trips() {
        for c in [0x1A1A1E, 0x121F3A, 0x33151C, 0x14281D, 0xFF0000, 0x00FF00] {
            let (h, s, v) = to_hsv(c);
            assert_eq!(hsv(h, s, v), c, "{c:06X}");
        }
        assert_eq!(hsv(0.0, 1.0, 1.0), 0xFF0000);
        assert_eq!(hsv(120.0, 1.0, 1.0), 0x00FF00);
    }

    #[test]
    fn luminance_is_capped() {
        for h in (0..360).step_by(15) {
            for s in [0.0, 0.3, 0.7, 1.0] {
                let c = final_color(h as f32, s, 1.0);
                assert!(lum_of(c) <= MAX_LUM + 0.01, "h {h} s {s} -> {c:06X}");
            }
        }
        let (h, s, v) = from_color(0x121F3A);
        assert_eq!(final_color(h, s, v), 0x121F3A);
        assert_eq!(from_color(0xFFFFFF).2, 1.0);
    }

    #[test]
    fn field_matches_the_final_colour() {
        let px = render_field(210.0, 50, 40);
        let o = (49 * 4) as usize;
        let c = ((px[o + 2] as u32) << 16) | ((px[o + 1] as u32) << 8) | px[o] as u32;
        assert_eq!(c, final_color(210.0, 1.0, 1.0));
        let o = ((39 * 50) * 4) as usize;
        assert_eq!(&px[o..o + 3], &[0, 0, 0]);
    }

    #[test]
    fn recent_colours() {
        assert_eq!(add_recent(&[0x111111, 0x222222], 0x222222), vec![0x222222, 0x111111]);
        assert_eq!(add_recent(&[0x111111], 0x1A1A1E), vec![0x111111], "presets are not recent");
        let many: Vec<u32> = (1..=8).collect();
        assert_eq!(add_recent(&many, 0x99).len(), 8);
    }
}
