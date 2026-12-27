use chrono::DateTime;

use crate::model::UsageWindow;
use crate::pace::{Outlook, pace, window_bounds};

#[derive(Clone, Debug, PartialEq)]
pub struct Burn {
    pub start: i64,
    pub reset: i64,
    pub now: i64,
    pub points: Vec<(i64, f32)>,
    pub used: f32,
    pub delta: f32,
    pub runs_out: Option<i64>,
}

pub fn burndown(label: &str, used: f32, reset: Option<i64>, now: i64, samples: &[(i64, f32)]) -> Option<Burn> {
    let reset = reset?;
    let resets_at = DateTime::from_timestamp(reset, 0)?;
    let (_, span) = window_bounds(label, resets_at)?;
    if reset <= now || reset - now > span + 3600 {
        return None;
    }
    let start = reset - span;
    let mut points: Vec<(i64, f32)> = Vec::new();
    let mut sorted: Vec<(i64, f32)> = samples.iter().copied().filter(|(t, _)| *t >= start && *t < now).collect();
    sorted.sort_by_key(|p| p.0);
    for p in sorted {
        if points.last().is_some_and(|l| p.1 + 10.0 < l.1) {
            points.clear();
        }
        points.push((p.0, p.1.clamp(0.0, 100.0)));
    }
    if points.last().is_some_and(|l| used + 10.0 < l.1) {
        points.clear();
    }
    let used = used.clamp(0.0, 100.0);
    let window = UsageWindow { label: label.into(), used_pct: used, resets_at: Some(resets_at) };
    let p = pace(&window, samples, DateTime::from_timestamp(now, 0)?)?;
    let runs_out = match p.outlook {
        Outlook::RunsOut(secs) if p.delta > 0.0 && p.expected >= 2.0 => Some(now + secs),
        _ => None,
    };
    points.push((now, used));
    let delta = used - 100.0 * ((now - start) as f32 / span as f32).clamp(0.0, 1.0);
    Some(Burn { start, reset, now, points, used, delta, runs_out })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pace_against_even_use() {
        let reset = 100_000;
        let start = reset - 18_000;
        let now = start + 9_000;
        let b = burndown("5h", 75.0, Some(reset), now, &[(start + 1_800, 10.0), (start + 5_400, 40.0), (start - 60, 99.0)]).unwrap();
        assert_eq!(b.start, start);
        assert!((b.delta - 25.0).abs() < 1e-4);
        assert_eq!(b.runs_out, Some(start + 12_000));
        assert_eq!(b.points, vec![(start + 1_800, 10.0), (start + 5_400, 40.0), (now, 75.0)]);
    }

    #[test]
    fn a_billing_month_has_its_real_length() {
        let at = |y, m, d, h| chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, 0, 0).unwrap().and_utc().timestamp();
        let b = burndown("Plan", 1.0, Some(at(2027, 1, 5, 0)), at(2026, 12, 5, 1), &[]).expect("31 days");
        assert_eq!(b.start, at(2026, 12, 5, 0));
        let b = burndown("Plan", 10.0, Some(at(2027, 3, 5, 0)), at(2027, 2, 6, 0), &[]).expect("28 days");
        assert_eq!(b.start, at(2027, 2, 5, 0));
        assert!(b.runs_out.is_some());
        assert!(burndown("Plan", 1.0, Some(at(2027, 3, 5, 0)), at(2027, 2, 3, 0), &[]).is_none(), "reset too far for February");
    }

    #[test]
    fn behind_pace_never_runs_out() {
        let reset = 1_000_000;
        let now = reset - 3 * 86_400;
        let b = burndown("Week", 20.0, Some(reset), now, &[]).unwrap();
        assert!(b.delta < -30.0);
        assert_eq!(b.runs_out, None);
        assert_eq!(b.points.len(), 1);
    }

    #[test]
    fn early_reset_drops_older_samples() {
        let reset = 50_000;
        let now = reset - 3_600;
        let b = burndown("5h", 12.0, Some(reset), now, &[(now - 9_000, 80.0), (now - 5_000, 5.0), (now - 1_000, 9.0)]).unwrap();
        assert_eq!(b.points.iter().map(|p| p.1).collect::<Vec<_>>(), vec![5.0, 9.0, 12.0]);
    }

    #[test]
    fn unknown_or_inconsistent_windows() {
        assert!(burndown("Credits", 1.0, Some(10), 0, &[]).is_none());
        assert!(burndown("5h", 1.0, None, 0, &[]).is_none());
        assert!(burndown("5h", 1.0, Some(100), 200, &[]).is_none(), "reset passed");
        assert!(burndown("5h", 1.0, Some(100_000), 0, &[]).is_none(), "reset too far for 5 h");
    }
}
