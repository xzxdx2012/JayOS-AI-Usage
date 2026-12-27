const CODEX: [f64; 3] = [5.0, 0.5, 30.0];
const DEEPSEEK_FLASH: [f64; 3] = [0.006, 0.3, 1.2];
const DEEPSEEK_PRO: [f64; 3] = [0.044, 1.32, 3.96];

fn dollars(tokens: [u64; 3], prices: [f64; 3]) -> f64 {
    tokens.iter().zip(prices).map(|(t, p)| *t as f64 * p).sum::<f64>() / 1e6
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClaudeTokens {
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_write_1h: u64,
    pub cache_read: u64,
    pub fast: bool,
}

fn version(model: &str, family: &str) -> (u32, u32) {
    let rest = model.split_once(family).map_or("", |p| p.1);
    let mut parts = rest.split(|c: char| !c.is_ascii_digit()).filter(|p| (1..=2).contains(&p.len())).filter_map(|p| p.parse().ok());
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

fn claude_tier(model: &str, prompt: u64) -> (f64, f64) {
    let m = model.to_ascii_lowercase();
    let family = ["fable", "mythos", "opus", "haiku"].into_iter().find(|f| m.contains(f)).unwrap_or("sonnet");
    let v = version(&m, family);
    match family {
        "fable" | "mythos" if v >= (5, 2) => (8.0, 0.2),
        "fable" | "mythos" if v == (5, 1) => (10.0, 0.25),
        "fable" | "mythos" => (10.0, 1.0),
        "opus" if v >= (5, 5) => (4.0, 0.2),
        "opus" if v >= (4, 5) => (5.0, 0.5),
        "opus" => (15.0, 1.5),
        "haiku" if v >= (5, 5) && prompt > 100_000 => (0.5, 0.05),
        "haiku" if v >= (5, 5) => (0.1, 0.01),
        "haiku" => (1.0, 0.1),
        _ if v >= (5, 5) => (2.0, 0.1),
        _ if v >= (5, 0) => (2.0, 0.2),
        _ => (3.0, 0.3),
    }
}

pub fn claude_cost(model: &str, t: &ClaudeTokens) -> f64 {
    if model == "<synthetic>" {
        return 0.0;
    }
    let (input, cache_read) = claude_tier(model, t.input + t.cache_write + t.cache_read);
    let hour = t.cache_write_1h.min(t.cache_write);
    let writes = (t.cache_write - hour) as f64 * (input * 1.25) + hour as f64 * input * 2.0;
    let cost = (t.input as f64 * input + t.output as f64 * (input * 5.0) + writes + t.cache_read as f64 * cache_read) / 1e6;
    if t.fast { cost * 2.0 } else { cost }
}

pub fn codex_cost(input: u64, cached: u64, output: u64) -> f64 {
    dollars([input.saturating_sub(cached), cached, output], CODEX)
}

pub fn deepseek_peak(at: chrono::DateTime<chrono::Utc>) -> bool {
    use chrono::{Datelike, Timelike, Weekday};
    let bj = at.with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).expect("UTC+8"));
    let workday = !matches!(bj.weekday(), Weekday::Sat | Weekday::Sun);
    workday && matches!(bj.hour(), 9..=11 | 14..=17)
}

pub fn deepseek_cost(model: &str, hit: u64, miss: u64, output: u64, at: chrono::DateTime<chrono::Utc>) -> f64 {
    let prices = if model.to_ascii_lowercase().contains("pro") { DEEPSEEK_PRO } else { DEEPSEEK_FLASH };
    let full = dollars([hit, miss, output], prices);
    if deepseek_peak(at) { full } else { full / 2.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deepseek_peak_hours_in_beijing_time() {
        use chrono::{TimeZone, Utc};
        let utc = |d: u32, h: u32, m: u32| Utc.with_ymd_and_hms(2026, 12, d, h, m, 0).unwrap();
        let beijing = [
            ((21, 0, 59), false, "08:59"),
            ((21, 1, 0), true, "09:00"),
            ((21, 3, 59), true, "11:59"),
            ((21, 4, 0), false, "12:00 lunch"),
            ((21, 5, 59), false, "13:59"),
            ((21, 6, 0), true, "14:00"),
            ((21, 9, 59), true, "17:59"),
            ((21, 10, 0), false, "18:00"),
            ((26, 2, 0), false, "Saturday 10:00"),
            ((20, 2, 0), false, "Sunday"),
            ((20, 17, 0), false, "Monday 01:00"),
            ((25, 1, 30), true, "Friday 09:30"),
        ];
        for ((d, h, m), peak, when) in beijing {
            assert_eq!(deepseek_peak(utc(d, h, m)), peak, "{when}");
        }
        let at = chrono::FixedOffset::west_opt(5 * 3600).unwrap().with_ymd_and_hms(2026, 12, 20, 20, 30, 0).unwrap();
        assert!(deepseek_peak(at.with_timezone(&Utc)), "Sun 20:30 New York = Mon 09:30 Beijing");
        assert!((deepseek_cost("deepseek-flash", 0, 1_000_000, 1_000_000, utc(21, 2, 0)) - 1.5).abs() < 1e-9);
        assert!((deepseek_cost("deepseek-flash", 0, 1_000_000, 1_000_000, utc(21, 12, 0)) - 0.75).abs() < 1e-9);
        assert!((deepseek_cost("deepseek-v4-pro", 1_000_000, 1_000_000, 1_000_000, utc(21, 2, 0)) - 5.324).abs() < 1e-9);
    }

    #[test]
    fn claude_tiers_and_cost() {
        let tiers = [
            ("claude-fable-5-2", (8.0, 0.2)),
            ("claude-mythos-5-2", (8.0, 0.2)),
            ("claude-fable-5-1", (10.0, 0.25)),
            ("claude-fable-5", (10.0, 1.0)),
            ("claude-opus-5-6[1m]", (4.0, 0.2)),
            ("claude-opus-5-5", (4.0, 0.2)),
            ("claude-opus-5", (5.0, 0.5)),
            ("claude-opus-4-8", (5.0, 0.5)),
            ("claude-opus-4-5-20251101", (5.0, 0.5)),
            ("claude-opus-4-1-20250805", (15.0, 1.5)),
            ("claude-opus-4-20250514", (15.0, 1.5)),
            ("claude-3-opus-20240229", (15.0, 1.5)),
            ("claude-sonnet-5-6", (2.0, 0.1)),
            ("claude-sonnet-5-5", (2.0, 0.1)),
            ("claude-sonnet-5", (2.0, 0.2)),
            ("claude-sonnet-4-6", (3.0, 0.3)),
            ("us.anthropic.claude-sonnet-4-5-20250929-v1:0", (3.0, 0.3)),
            ("claude-3-7-sonnet-20250219", (3.0, 0.3)),
            ("something-new", (3.0, 0.3)),
            ("claude-haiku-5-5", (0.1, 0.01)),
            ("claude-haiku-4-5-20251001", (1.0, 0.1)),
        ];
        for (model, want) in tiers {
            assert_eq!(claude_tier(model, 0), want, "{model}");
        }
        assert_eq!(claude_tier("claude-haiku-5-5", 100_001), (0.5, 0.05));
        assert_eq!(claude_tier("claude-haiku-4-5", 100_001), (1.0, 0.1));

        let m = 1_000_000;
        let cost = |model: &str, t: ClaudeTokens| claude_cost(model, &t);
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} != {b}");
        near(cost("claude-opus-4-8", ClaudeTokens { input: m, output: m, ..Default::default() }), 30.0);
        near(cost("claude-sonnet-4", ClaudeTokens { cache_write: m, cache_read: m, ..Default::default() }), 4.05);
        near(cost("claude-fable-5-2", ClaudeTokens { input: 10, output: 500, cache_write: 2000, cache_read: 150_000, ..Default::default() }), 0.07008);
        near(cost("claude-opus-5-6", ClaudeTokens { input: 10, output: 500, cache_write: 2000, cache_read: 150_000, ..Default::default() }), 0.05004);
        near(cost("claude-fable-5-2", ClaudeTokens { cache_write: m, cache_write_1h: m, ..Default::default() }), 16.0);
        near(cost("claude-fable-5-2", ClaudeTokens { cache_write: m, cache_write_1h: m / 4, ..Default::default() }), 11.5);
        near(cost("claude-fable-5-2", ClaudeTokens { cache_write: m, cache_write_1h: 2 * m, ..Default::default() }), 16.0);
        near(cost("claude-opus-5-5", ClaudeTokens { input: m, output: m, fast: true, ..Default::default() }), 48.0);
        near(cost("claude-haiku-5-5", ClaudeTokens { input: 50_000, output: m, cache_read: 50_000, ..Default::default() }), 0.5055);
        near(cost("claude-haiku-5-5", ClaudeTokens { input: 50_000, output: m, cache_read: 50_001, ..Default::default() }), 2.52750005);
        assert_eq!(cost("<synthetic>", ClaudeTokens { input: m, output: m, ..Default::default() }), 0.0);
    }

    #[test]
    fn codex_cost_splits_cached_input() {
        assert!((codex_cost(2_000_000, 1_000_000, 1_000_000) - 35.5).abs() < 1e-9);
        assert_eq!(codex_cost(10, 20, 0), 20.0 * 0.5 / 1e6);
    }
}
