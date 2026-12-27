use chrono::{DateTime, Utc};

use crate::i18n::{t, tf};
use super::*;

fn graded(pct: f32, [good, watch, bad]: [u32; 3]) -> u32 {
    if pct >= 85.0 {
        bad
    } else if pct >= 60.0 {
        watch
    } else {
        good
    }
}

pub fn band(pct: f32) -> u32 {
    graded(pct, [0x30D158, 0xFFD60A, 0xFF453A])
}

pub fn band_dark(pct: f32) -> u32 {
    graded(pct, [0x248A3D, 0xC9A000, 0xD70015])
}

pub const SPECTRUM: [(f32, u32); 6] = [(0.0, 0x30D158), (35.0, 0x7ED957), (60.0, 0xFFD60A), (75.0, 0xFF9F0A), (85.0, 0xFF453A), (100.0, 0xD70015)];

pub fn shown_pct(used: f32, remaining: bool) -> f32 {
    (if remaining { 100.0 - used } else { used }).clamp(0.0, 100.0)
}

pub fn sub_word(used: f32) -> &'static str {
    if used >= CRIT_PCT {
        "critical!"
    } else if used >= WARN_PCT {
        "high"
    } else {
        ""
    }
}

pub fn dhm(secs: i64) -> (i64, i64, i64) {
    (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60)
}

fn countdown(resets_at: Option<DateTime<Utc>>, now: DateTime<Utc>, over: &str, left: fn((i64, i64, i64)) -> String) -> String {
    match resets_at.map(|r| (r - now).num_seconds()) {
        None => String::new(),
        Some(..=0) => t(over),
        Some(secs) => left(dhm(secs)),
    }
}

pub fn left_text(resets_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    countdown(resets_at, now, "resetting now", |left| match left {
        (0, 0, m) => tf("{0}m left", &[&m.max(1)]),
        (0, h, m) => tf("{0}h {1}m left", &[&h, &format!("{m:02}")]),
        (d, h, _) => tf("{0}d {1}h left", &[&d, &h]),
    })
}

pub fn reset_glyph(resets_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    countdown(resets_at, now, "now", |left| match left {
        (0, 0, m) => format!("\u{21BA} {}m", m.max(1)),
        (0, h, m) => format!("\u{21BA} {h}h{m:02}m"),
        (d, h, _) => format!("\u{21BA} {d}d {h}h"),
    })
}

pub fn problem_text(message: &str) -> String {
    match message.strip_prefix("server error ") {
        Some(code) => tf("server error {0}", &[&code]),
        None => t(message),
    }
}

fn scaled(n: u64, steps: &[(f64, usize, &str)]) -> String {
    let f = n as f64;
    match steps.iter().find(|(from, ..)| f >= *from) {
        Some((unit, digits, name)) => format!("{:.digits$}{name}", f / unit),
        None => n.to_string(),
    }
}

pub fn fmt_tok(n: u64) -> String {
    scaled(n, &[(1e9, 2, "B"), (1e6, 1, "M"), (1e3, 1, "k")])
}

pub fn fmt_num(n: u64) -> String {
    scaled(n, &[(1e6, 1, "M"), (1e3, 0, "k")])
}

pub fn fmt_ds_tok(n: u64) -> String {
    scaled(n, &[(1e6, 2, "M"), (1e3, 1, "K")])
}

pub fn thousands(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}
