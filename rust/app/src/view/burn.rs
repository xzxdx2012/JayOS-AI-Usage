const STEPS: usize = 48;
const DAY: i64 = 86400;
const SHORTEST: i64 = 3 * 3600;
const GRID: i64 = 600;
const FULL: f32 = 1.0;

pub fn burn(series: &[(i64, f32)], now: i64) -> Vec<f32> {
    let [(first, start), rest @ ..] = series else { return Vec::new() };
    if rest.is_empty() {
        return Vec::new();
    }
    let end = (now / GRID + 1) * GRID;
    let span = (end - first).clamp(SHORTEST, DAY);
    let step = span as f32 / STEPS as f32;
    let at = |t: i64| (t - (end - span)) as f32 / step;
    let mut used = [0.0f32; STEPS];
    let (mut from, mut high) = (*first, *start);
    for &(to, v) in rest {
        if v < high * 0.6 || v < high - 5.0 {
            high = 0.0;
        }
        let more = (v - high).max(0.0);
        high = high.max(v);
        let (a, b) = (at(from), at(to).max(at(from) + 0.01));
        for (i, u) in used.iter_mut().enumerate() {
            let share = (b.min(i as f32 + 1.0) - a.max(i as f32)).max(0.0);
            *u += more * share / (b - a);
        }
        from = to;
    }
    let near = |i: usize, d: isize| i.checked_add_signed(d).and_then(|j| used.get(j)).copied().unwrap_or(0.0);
    let soft: Vec<f32> = (0..STEPS).map(|i| [(-2, 1.0), (-1, 2.0), (0, 3.0), (1, 2.0), (2, 1.0)].iter().map(|(d, k)| near(i, *d) * k).sum::<f32>() / 9.0).collect();
    let top = soft.iter().copied().fold(FULL, f32::max);
    soft.into_iter().map(|v| v / top).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000 - 1;

    fn day(value: impl Fn(i64) -> f32) -> Vec<(i64, f32)> {
        (0..=480).map(|i| (NOW - DAY + i * 180, value(i))).collect()
    }

    #[test]
    fn hills_where_it_was_used_and_flat_where_it_was_not() {
        let b = burn(&day(|i| if i < 200 { 0.0 } else { ((i - 200) as f32).min(40.0) }), NOW);
        assert_eq!(b.len(), STEPS);
        let peak = b.iter().position(|v| *v == 1.0).unwrap();
        assert!((20..=24).contains(&peak), "{peak}");
        assert!(b[..16].iter().chain(&b[28..]).all(|v| *v == 0.0), "it comes back down: {b:?}");
    }

    #[test]
    fn a_reset_is_not_use_and_rounding_is_not_use() {
        assert!(burn(&day(|i| if i < 240 { 80.0 } else { 0.0 }), NOW).iter().all(|v| *v == 0.0));
        assert!(burn(&day(|i| 59.0 + (i % 2) as f32), NOW).iter().filter(|v| **v > 0.0).count() <= 5, "59, 60, 59, 60 is one step");
        let after = burn(&day(|i| if i < 240 { 80.0 } else { ((i - 240) as f32 / 4.0).min(20.0) }), NOW);
        assert!(after[26] > 0.5 && after[10] == 0.0);
    }

    #[test]
    fn little_use_stays_low_and_short_histories_work() {
        assert!(burn(&day(|i| (i / 240) as f32), NOW).iter().all(|v| *v < 0.5));
        assert!(burn(&[], NOW).is_empty() && burn(&[(NOW, 5.0)], NOW).is_empty());
        let new = burn(&[(NOW - 600, 0.0), (NOW, 10.0)], NOW);
        assert!(new[STEPS - 2] > 0.5 && new[0] == 0.0);
        let off = burn(&[(NOW - 10 * DAY, 10.0), (NOW, 30.0)], NOW);
        assert!(off.iter().all(|v| v.is_finite()));
    }
}
