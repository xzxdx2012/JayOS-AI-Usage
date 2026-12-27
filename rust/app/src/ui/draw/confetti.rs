use windows_numerics::Matrix3x2;

use super::{App, CX, Painter, rect, rgb};

pub const DURATION: f32 = 1.8;
const PIECES: u32 = 48;
const COLORS: [u32; 7] = [0x30D158, 0xFFD60A, 0xFF453A, 0x0A84FF, 0xBF5AF2, 0xFF9F0A, 0x64D2FF];

fn rnd(i: u32, salt: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ salt.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 65535.0
}

pub fn piece(i: u32, t: f32, cx: f32, w: f32, h: f32) -> Option<(f32, f32, f32, f32)> {
    if !(0.0..DURATION).contains(&t) {
        return None;
    }
    let t0 = rnd(i, 1) * 0.18;
    let t = t - t0;
    if t < 0.0 {
        return None;
    }
    let dir = if i.is_multiple_of(2) { -1.0 } else { 1.0 };
    let vx = dir * (0.25 + 0.55 * rnd(i, 2)) * w.max(160.0);
    let room = h.max(30.0);
    let vy = -0.2 * room + 0.9 * room * rnd(i, 3);
    let g = 1.6 * room.max(60.0);
    let x = cx + vx * (1.0 - (-2.2 * t).exp()) / 2.2;
    let y = 4.0 + vy * t + 0.5 * g * t * t;
    let angle = (rnd(i, 4) - 0.5) * 18.0 * t + rnd(i, 5) * std::f32::consts::TAU;
    let fade = ((DURATION - t0 - t) / 0.5).clamp(0.0, 1.0);
    Some((x, y, angle, fade))
}

pub(super) fn draw(p: &Painter, f: &App, t: f32) {
    let (w, h) = f.size();
    for i in 0..PIECES {
        let Some((x, y, a, fade)) = piece(i, t, CX, w, h) else { continue };
        let color = COLORS[(i as usize) % COLORS.len()];
        let (s, c) = a.sin_cos();
        let squeeze = 0.35 + 0.65 * (a * 1.7).cos().abs();
        let m = Matrix3x2 { m11: c * squeeze, m12: s * squeeze, m21: -s, m22: c, m31: x, m32: y };
        let old = p.push_transform(m);
        p.fill_rr(rect(-1.75, -3.5, 3.5, 7.0), 0.0, rgb(color, fade));
        p.set_transform(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_spread_fall_and_finish() {
        assert!(piece(0, -0.1, 100.0, 200.0, 32.0).is_none());
        assert!(piece(0, DURATION, 100.0, 200.0, 32.0).is_none());
        assert_eq!(piece(3, 0.5, 100.0, 200.0, 32.0), piece(3, 0.5, 100.0, 200.0, 32.0));
        let (xl, ..) = piece(2, 0.6, 100.0, 200.0, 32.0).unwrap();
        let (xr, ..) = piece(3, 0.6, 100.0, 200.0, 32.0).unwrap();
        assert!(xl < 100.0 && xr > 100.0);
        let (_, y1, _, a1) = piece(5, 0.4, 100.0, 200.0, 300.0).unwrap();
        let (_, y2, _, a2) = piece(5, 1.6, 100.0, 200.0, 300.0).unwrap();
        assert!(y2 > y1, "gravity");
        assert!(a1 == 1.0 && a2 < 1.0, "fades at the end");
    }
}
