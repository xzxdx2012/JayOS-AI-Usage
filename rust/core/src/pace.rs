use chrono::{DateTime, Months, Utc};

use crate::model::UsageWindow;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pace {
    pub expected: f32,
    pub delta: f32,
    pub projected: f32,
    pub outlook: Outlook,
    pub measured: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outlook {
    Lasts,
    RunsOut(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tone {
    Good,
    Watch,
    Bad,
}

impl Pace {
    pub fn tone(&self) -> Tone {
        match self.outlook {
            _ if self.delta <= 0.0 => Tone::Good,
            Outlook::RunsOut(_) => Tone::Bad,
            Outlook::Lasts => Tone::Watch,
        }
    }

    pub fn forecast(&self) -> f32 {
        let used = self.expected + self.delta;
        let line = if self.expected >= 1.0 { used / self.expected * 100.0 } else { 0.0 };
        self.projected.max(line)
    }
}

const DAY: i64 = 86_400;
const MONTH: i64 = 30 * DAY;

pub fn span_secs(label: &str) -> Option<i64> {
    let l = label.to_ascii_lowercase();
    match l.rsplit(' ').next()? {
        "5h" | "session" => Some(5 * 3600),
        "day" | "daily" => Some(DAY),
        "week" | "weekly" => Some(7 * DAY),
        "month" | "monthly" | "plan" => Some(MONTH),
        _ => l.starts_with("5h ").then_some(5 * 3600),
    }
}

pub fn window_bounds(label: &str, reset: DateTime<Utc>) -> Option<(DateTime<Utc>, i64)> {
    let start = match span_secs(label)? {
        MONTH => reset.checked_sub_months(Months::new(1))?,
        secs => reset - chrono::Duration::seconds(secs),
    };
    Some((start, (reset - start).num_seconds().max(1)))
}

pub fn is_weekly(label: &str) -> bool {
    label == "Week" || label.ends_with(" week")
}

pub fn slope(pts: &[(i64, f32)]) -> Option<f64> {
    let t0 = pts.first()?.0;
    let (mut sx, mut sy, mut sxy, mut sx2) = (0.0, 0.0, 0.0, 0.0);
    for (x, y) in pts.iter().map(|(t, v)| ((t - t0) as f64, *v as f64)) {
        sx += x;
        sy += y;
        sxy += x * y;
        sx2 += x * x;
    }
    let n = pts.len() as f64;
    let d = n * sx2 - sx * sx;
    (d.abs() >= 1e-9).then(|| (n * sxy - sx * sy) / d)
}

fn measured_rate(samples: &[(i64, f32)], start: i64, len: i64, now: i64) -> Option<f64> {
    let lookback = (len / 7).max(1800);
    let from = (now - lookback).max(start);
    let recent: Vec<(i64, f32)> = samples.iter().copied().filter(|(t, _)| (from..=now + 60).contains(t)).collect();
    let span = recent.last()?.0 - recent.first()?.0;
    if recent.len() < 3 || span < (lookback / 3).max(600) {
        return None;
    }
    Some(slope(&recent)?.max(0.0))
}

pub fn pace(w: &UsageWindow, samples: &[(i64, f32)], now: DateTime<Utc>) -> Option<Pace> {
    let reset = w.resets_at?;
    let (start, len) = window_bounds(&w.label, reset)?;
    let left = (reset - now).num_seconds();
    if left <= 0 {
        return None;
    }
    let elapsed = (now - start).num_seconds().clamp(0, len);
    let expected = elapsed as f64 / len as f64 * 100.0;
    let used = (w.used_pct as f64).clamp(0.0, 100.0);
    let measured = measured_rate(samples, start.timestamp(), len, now.timestamp());
    let linear = (elapsed >= (len / 100).clamp(60, 900)).then(|| used / elapsed as f64);
    let rate = measured.or(linear).unwrap_or(0.0);
    let projected = used + rate * left as f64;
    let until_full = if used >= 100.0 { 0.0 } else { (100.0 - used) / rate };
    let outlook = if until_full < left as f64 { Outlook::RunsOut(until_full.ceil() as i64) } else { Outlook::Lasts };
    Some(Pace {
        expected: expected as f32,
        delta: (used - expected) as f32,
        projected: projected as f32,
        outlook,
        measured: measured.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn w(label: &str, used: f32, reset_in_secs: i64, now: DateTime<Utc>) -> UsageWindow {
        UsageWindow { label: label.into(), used_pct: used, resets_at: Some(now + Duration::seconds(reset_in_secs)) }
    }

    #[test]
    fn even_pace_and_linear_projection() {
        let now = Utc.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap();
        let p = pace(&w("5h", 70.0, 9000, now), &[], now).unwrap();
        assert!((p.expected - 50.0).abs() < 0.01);
        assert!((p.delta - 20.0).abs() < 0.01);
        assert!(!p.measured);
        assert_eq!(p.outlook, Outlook::RunsOut(3858));
        assert_eq!(p.tone(), Tone::Bad);
        let p = pace(&w("5h", 30.0, 9000, now), &[], now).unwrap();
        assert_eq!(p.outlook, Outlook::Lasts);
        assert!((p.projected - 60.0).abs() < 0.01);
        assert!((p.delta + 20.0).abs() < 0.01);
        assert_eq!(p.tone(), Tone::Good);
        assert_eq!(pace(&w("5h", 46.0, 9000, now), &[], now).unwrap().tone(), Tone::Good);
    }

    #[test]
    fn weekly_monthly_and_unknown_windows() {
        let now = Utc.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap();
        let p = pace(&w("Claude/GPT 5h", 30.0, 9000, now), &[], now).unwrap();
        assert!((p.expected - 50.0).abs() < 0.01);
        let p = pace(&w("Opus week", 50.0, 86400, now), &[], now).unwrap();
        assert!((p.expected - 600.0 / 7.0).abs() < 0.01);
        assert_eq!(p.outlook, Outlook::Lasts);
        let reset = Utc.with_ymd_and_hms(2026, 12, 30, 12, 0, 0).unwrap();
        let m = UsageWindow { label: "Month".into(), used_pct: 10.0, resets_at: Some(reset) };
        let p = pace(&m, &[], now).unwrap();
        assert!((p.expected - 20.0 / 30.0 * 100.0).abs() < 0.01, "{}", p.expected);
        assert!(pace(&w("Credits", 50.0, 3600, now), &[], now).is_none());
        assert!(pace(&UsageWindow { label: "5h".into(), used_pct: 1.0, resets_at: None }, &[], now).is_none());
        assert!(pace(&w("5h", 1.0, -5, now), &[], now).is_none());
        assert_eq!(pace(&w("Week", 100.0, 3600, now), &[], now).unwrap().outlook, Outlook::RunsOut(0));
        assert!((pace(&w("Day", 50.0, 43_200, now), &[], now).unwrap().expected - 50.0).abs() < 0.01);
        assert!(is_weekly("Week") && is_weekly("Fable week") && !is_weekly("5h"));
    }

    #[test]
    fn spans_by_label() {
        let spans = [("5h", 18_000), ("Claude/GPT 5h", 18_000), ("Day", DAY), ("Week", 7 * DAY), ("Opus week", 7 * DAY), ("Plan", MONTH)];
        for (label, secs) in spans {
            assert_eq!(span_secs(label), Some(secs), "{label}");
        }
        assert_eq!(span_secs("Credits"), None);
    }

    #[test]
    fn measured_rate_beats_the_straight_line() {
        let now = Utc.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap();
        let t = now.timestamp();
        let win = w("5h", 40.0, 3700, now);
        assert_eq!(pace(&win, &[], now).unwrap().outlook, Outlook::Lasts);
        let s: Vec<(i64, f32)> = (0..10).map(|i| (t - 2700 + i * 300, 40.0 - 45.0 + (i * 5) as f32)).collect();
        let p = pace(&win, &s, now).unwrap();
        assert!(p.measured);
        assert!(matches!(p.outlook, Outlook::RunsOut(s) if (3500..=3700).contains(&s)), "{:?}", p.outlook);
        let win = w("5h", 70.0, 9000, now);
        let flat: Vec<(i64, f32)> = (0..10).map(|i| (t - 2700 + i * 300, 70.0)).collect();
        let p = pace(&win, &flat, now).unwrap();
        assert_eq!((p.measured, p.outlook), (true, Outlook::Lasts));
        assert!(p.projected < 100.0 && (p.forecast() - 140.0).abs() < 0.1 && p.tone() == Tone::Watch);
        let old: Vec<(i64, f32)> = (0..10).map(|i| (t - 30_000 + i * 300, 90.0)).collect();
        assert!(!pace(&win, &old, now).unwrap().measured);
        assert!(!pace(&win, &s[..2], now).unwrap().measured);
    }
}
