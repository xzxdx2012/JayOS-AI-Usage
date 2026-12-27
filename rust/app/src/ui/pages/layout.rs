pub fn dot_widths(n: usize, pos: f32) -> Vec<f32> {
    let pos = pos.clamp(0.0, n.saturating_sub(1) as f32);
    (0..n).map(|i| 7.0 + 15.0 * (1.0 - (i as f32 - pos).abs()).max(0.0)).collect()
}

pub fn dots_row_w(n: usize) -> f32 {
    n.saturating_sub(1) as f32 * 17.0 + 32.0
}

pub(super) fn pager_w(n: usize) -> f32 {
    26.0 + 4.0 + dots_row_w(n) + 4.0 + 26.0
}

pub fn wrap_chips(widths: &[f32], w: f32) -> (Vec<(f32, f32)>, f32) {
    let inner = (w - 12.0).max(10.0);
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let mut out = Vec::with_capacity(widths.len());
    for &cw in widths {
        let full = cw + 6.0;
        if x > 0.0 && x + full > inner {
            x = 0.0;
            y += CHIP_ROW;
        }
        out.push((6.0 + x + 3.0, 6.0 + y + 3.0));
        x += full;
    }
    let h = if widths.is_empty() { 0.0 } else { 12.0 + y + CHIP_ROW };
    (out, h)
}

pub(super) fn chip_fits(top: f32, area_h: f32) -> bool {
    top >= 0.0 && top + CHIP_H <= area_h
}

pub(super) fn rows_below(h: f32) -> usize {
    ((h - AREA_MAX) / CHIP_ROW).ceil().max(0.0) as usize
}

pub(super) const CHIP_H: f32 = 32.0;
pub(super) const CHIP_ROW: f32 = CHIP_H + 6.0;
pub(super) const CARD_HEAD: f32 = 10.0 + 19.0 + 8.0;
pub(super) const CARD_PAD_B: f32 = 12.0;
pub(super) const AREA_MIN: f32 = 96.0;
pub(super) const AREA_MAX: f32 = 12.0 + 8.0 * CHIP_ROW;
pub(super) const CLIP_ROW: f32 = 28.0;
const CLIP_EMPTY: f32 = 76.0;

pub(super) fn body_min(compact: bool, page: super::Page, pages_h: f32) -> f32 {
    if compact && page == super::Page::Ai { 0.0 } else { pages_h.ceil() }
}

pub fn music_height(active: bool, lyrics: bool) -> f32 {
    match (active, lyrics) {
        (false, _) => 26.0 + 54.0 + 12.0 + 19.0 + 30.0,
        (true, false) => 2.0 + 88.0 + 4.0,
        (true, true) => 2.0 + 88.0 + 16.0 + 72.0 + 4.0,
    }
}

pub(super) fn clip_list_h(rows: usize) -> f32 {
    if rows == 0 { CLIP_EMPTY } else { rows as f32 * (CLIP_ROW + 4.0) - 4.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::pages::shared_body;

    #[test]
    fn dot_row_never_changes_width() {
        for n in 1..=3 {
            let full: f32 = 7.0 * n as f32 + 15.0;
            for k in 0..=40 {
                let pos = k as f32 / 40.0 * (n as f32 - 1.0);
                let sum: f32 = dot_widths(n, pos).iter().sum();
                assert!((sum - full).abs() < 1e-3, "n={n} pos={pos} sum={sum}");
            }
            assert!((10.0 + full + 10.0 * (n as f32 - 1.0) - dots_row_w(n)).abs() < 1e-3);
        }
        assert_eq!(dot_widths(3, 1.0), vec![7.0, 22.0, 7.0]);
        assert_eq!(dot_widths(3, 0.5), vec![14.5, 14.5, 7.0]);
        assert_eq!(dot_widths(3, -0.2), vec![22.0, 7.0, 7.0]);
    }

    #[test]
    fn chips_wrap_inside_the_area() {
        let (pos, h) = wrap_chips(&[100.0, 100.0, 100.0], 240.0);
        assert_eq!(pos, vec![(9.0, 9.0), (115.0, 9.0), (9.0, 47.0)]);
        assert_eq!(h, 12.0 + 38.0 + 38.0);
        assert_eq!(wrap_chips(&[], 240.0).1, 0.0);
        assert_eq!(wrap_chips(&[500.0, 10.0], 240.0).0[1], (9.0, 47.0));
        let (rows, h) = wrap_chips(&[500.0; 9], 240.0);
        assert!(h > AREA_MAX && wrap_chips(&[500.0; 8], 240.0).1 == AREA_MAX);
        assert_eq!(rows.iter().filter(|r| chip_fits(r.1, AREA_MAX)).count(), 8);
        assert_eq!((rows_below(h), rows_below(AREA_MAX), rows_below(0.0)), (1, 0, 0));
        assert_eq!(rows.iter().filter(|r| chip_fits(r.1 - CHIP_ROW, AREA_MAX)).count(), 8, "one row further down");
    }

    #[test]
    fn music_heights() {
        assert_eq!(music_height(false, true), 141.0);
        assert_eq!(music_height(true, false), 94.0);
        assert_eq!(music_height(true, true), 182.0);
        assert!(shared_body(100.0) >= 100.0);
    }

    #[test]
    fn compact_keeps_only_the_ai_page_short() {
        use crate::ui::pages::Page;
        assert_eq!(body_min(true, Page::Ai, 181.2), 0.0);
        assert_eq!(body_min(true, Page::Music, 181.2), 182.0);
        assert_eq!(body_min(false, Page::Ai, 181.2), 182.0);
    }
}
