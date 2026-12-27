use super::*;
use crate::i18n::tf;
use crate::ui::settings::Settings;
use crate::view::{Card, provider_name};

pub const RING_D: f32 = 25.0;
pub fn ring_radii(n: usize, d: f32) -> (Vec<f32>, f32) {
    let n = n.clamp(1, 3);
    let stroke = [2.2, 1.8, 1.7][n - 1];
    let gap = 0.9;
    let r0 = d / 2.0 - stroke / 2.0;
    ((0..n).map(|i| r0 - i as f32 * (stroke + gap)).collect(), stroke)
}

pub fn arc_end(cx: f32, cy: f32, r: f32, frac: f32) -> (f32, f32, bool) {
    let a = frac.clamp(0.0, 1.0) * std::f32::consts::TAU;
    (cx + r * a.sin(), cy - r * a.cos(), frac > 0.5)
}

pub fn pct(text: &str) -> Option<f32> {
    text.trim().strip_suffix('%')?.trim().parse::<f32>().ok()
}

pub fn ring_values(c: &Card, nested: bool, remaining: bool) -> Vec<(f32, u32)> {
    let mut out: Vec<(f32, u32)> = c.metrics.iter().filter_map(|(_, text, color)| pct(text).map(|u| (u, *color))).collect();
    if out.is_empty()
        && let Some(u) = c.main_pct
    {
        let color = c.metrics.first().map(|m| m.2).unwrap_or_else(|| crate::view::band(u));
        out.push((u, color));
    }
    if nested {
        out.truncate(2);
    } else if let Some(top) = out.iter().copied().reduce(|a, b| if b.0 > a.0 { b } else { a }) {
        out = vec![top];
    }
    for r in &mut out {
        r.0 = crate::view::shown_pct(r.0, remaining);
    }
    out
}

fn amount(c: &Card) -> Option<&(String, String, u32)> {
    c.metrics.first().filter(|m| pct(&m.1).is_none() && m.1.chars().any(|ch| ch.is_ascii_digit()))
}

const AMOUNT_GAP: f32 = 5.0;
const ICON_D: f32 = 14.0;

pub fn item_width(g: &Gfx, c: &Card) -> f32 {
    RING_D + amount(c).map_or(0.0, |m| AMOUNT_GAP + measure(g, Face::Notch, &m.1, 13.0, SEMIBOLD))
}

pub fn notice(f: &App) -> Option<(ProviderId, u8, String)> {
    let (id, level) = f.look.notice.filter(|_| f.look_rings())?;
    f.view.cards.iter().any(|c| c.id == id).then(|| (id, level, tf("{0} passed {1}%", &[&provider_name(id), &level])))
}

fn arc(p: &Painter, cx: f32, cy: f32, r: f32, frac: f32, stroke: f32, c: D2D1_COLOR_F) {
    if frac <= 0.004 {
        return;
    }
    if frac >= 0.999 {
        return p.ring(cx, cy, r, c, stroke);
    }
    let (x, y, large) = arc_end(cx, cy, r, frac);
    p.figure(&format!("M{cx},{} A{r},{r} 0 {} 1 {x},{y}", cy - r, large as u8), c, Some((stroke, &p.res.round)));
}

pub fn draw_ring(p: &Painter, c: &Card, x: f32, cy: f32, s: &Settings, halo: bool) {
    let cx = x + RING_D / 2.0;
    let vals = ring_values(c, s.rings_nested, s.show_remaining);
    let (radii, stroke) = ring_radii(vals.len(), RING_D);
    for (i, r) in radii.iter().enumerate() {
        p.ring(cx, cy, *r, vals.get(i).map_or(argb(0x26FFFFFF), |v| rgb(v.1, 0.28)), stroke);
    }
    for ((fill, color), r) in vals.iter().zip(&radii) {
        arc(p, cx, cy, *r, fill / 100.0, stroke, rgb(*color, 1.0));
    }
    if halo {
        p.ring(cx, cy, RING_D / 2.0 + 2.2, rgb(vals.first().map_or(0xFF9F0A, |v| v.1), 0.6), 1.4);
    }
    if s.ring_icon {
        p.provider_tile(c.id, cx - ICON_D / 2.0, cy - ICON_D / 2.0, ICON_D, ICON_D / 2.0);
    }
    if let Some((_, text, color)) = amount(c) {
        p.label(text, 13.0, SEMIBOLD, *color, x + RING_D + AMOUNT_GAP, cy - 10.0, 20.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(metrics: Vec<(&str, &str, u32)>, main: Option<f32>) -> Card {
        let mut s = jayos_core::model::ProviderSnapshot::new(ProviderId::Claude, jayos_core::model::ProviderStatus::Ok);
        s.windows = vec![crate::view::window("5h", 15.0, 2)];
        let mut c = crate::view::card(&s, chrono::Utc::now());
        c.metrics = metrics.into_iter().map(|(a, b, k)| (a.to_string(), b.to_string(), k)).collect();
        c.main_pct = main;
        c
    }

    #[test]
    fn radii_fit_the_box() {
        let (r, s) = ring_radii(1, RING_D);
        assert_eq!(r.len(), 1);
        assert!((r[0] + s / 2.0 - RING_D / 2.0).abs() < 1e-5, "outer edge touches the box");
        for n in 1..=3 {
            let (r, s) = ring_radii(n, RING_D);
            assert_eq!(r.len(), n);
            for w in r.windows(2) {
                assert!(w[0] - w[1] >= s, "{r:?}");
            }
            assert!(r.last().unwrap() - s / 2.0 > 1.0, "{r:?}");
        }
        assert_eq!(ring_radii(9, RING_D).0.len(), 3, "at most three rings");
    }

    #[test]
    fn arcs_start_at_the_top_and_run_clockwise() {
        let (x, y, large) = arc_end(10.0, 10.0, 5.0, 0.25);
        assert!((x - 15.0).abs() < 1e-4 && (y - 10.0).abs() < 1e-4 && !large);
        let (x, y, large) = arc_end(10.0, 10.0, 5.0, 0.5);
        assert!((x - 10.0).abs() < 1e-4 && (y - 15.0).abs() < 1e-4 && !large);
        let (x, _, large) = arc_end(10.0, 10.0, 5.0, 0.75);
        assert!((x - 5.0).abs() < 1e-4 && large);
        let (x, y, _) = arc_end(0.0, 0.0, 5.0, 2.0);
        assert!(x.abs() < 1e-3 && (y + 5.0).abs() < 1e-3, "clamped to a full turn");
    }

    #[test]
    fn ring_values_follow_the_readout() {
        let c = card(vec![("5h", "15%", 0x30D158), ("W", "65%", 0xFFD60A)], Some(15.0));
        assert_eq!(ring_values(&c, false, false), vec![(65.0, 0xFFD60A)], "the limit closest to running out");
        assert_eq!(ring_values(&c, true, false), vec![(15.0, 0x30D158), (65.0, 0xFFD60A)]);
        assert_eq!(ring_values(&c, true, true), vec![(85.0, 0x30D158), (35.0, 0xFFD60A)]);
        let d = card(vec![("", "¥25.88", 0x30D158)], Some(40.0));
        assert_eq!(ring_values(&d, true, false), vec![(40.0, 0x30D158)]);
        assert_eq!(amount(&d).map(|m| m.1.as_str()), Some("¥25.88"), "a balance is written out");
        assert!(amount(&c).is_none() && amount(&card(vec![("", "--", 0x8E8E93)], None)).is_none());
        let e = card(vec![("", "--", 0x8E8E93)], None);
        assert!(ring_values(&e, false, false).is_empty());
        let four = card(vec![("a", "1%", 1), ("b", "2%", 2), ("c", "3%", 3), ("d", "4%", 4)], None);
        assert_eq!(ring_values(&four, true, false).len(), 2);
    }
}
