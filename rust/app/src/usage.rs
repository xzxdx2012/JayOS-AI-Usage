use chrono::{Duration, Local, NaiveDate, Utc};
use jayos_core::details::burndown::{Burn, burndown};
use jayos_core::model::{ProviderId, ProviderSnapshot};
use jayos_core::stats::{self, Breakdown, Cell, Daily, Group, Source, Usage};

use crate::demo;
use crate::i18n::{t, tf};
use crate::view::dhm;

pub const RANGES: [u32; 3] = [7, 30, 90];

#[derive(Clone, Debug, PartialEq)]
pub struct BurnRow {
    pub id: ProviderId,
    pub label: String,
    pub burn: Burn,
}

#[derive(Clone, Debug, Default)]
pub struct UsageData {
    pub daily: Daily,
    pub today: Option<NaiveDate>,
    pub burns: Vec<BurnRow>,
}

impl UsageData {
    pub fn breakdown(&self, days: u32) -> Breakdown {
        breakdown(&self.daily, days, self.today)
    }
}

pub fn breakdown(daily: &Daily, days: u32, today: Option<NaiveDate>) -> Breakdown {
    stats::summarize(daily, days, today.unwrap_or_else(|| Local::now().date_naive()), 8)
}

pub fn collect(snaps: &[ProviderSnapshot], hidden: &[ProviderId]) -> UsageData {
    let today = Local::now().date_naive();
    let daily = daily_cells(RANGES[2]);
    let now = Utc::now().timestamp();
    let mut burns = Vec::new();
    for s in snaps.iter().filter(|s| !hidden.contains(&s.id)) {
        for w in &s.windows {
            let reset = w.resets_at.map(|r| r.timestamp());
            let samples = if demo::on() { demo_samples(w.used_pct, reset, now, &w.label) } else { jayos_core::details::history::burn_series(s.id, &w.label) };
            if let Some(b) = burndown(&w.label, w.used_pct, reset, now, &samples) {
                burns.push(BurnRow { id: s.id, label: w.label.clone(), burn: b });
            }
        }
    }
    UsageData { daily, today: Some(today), burns }
}

pub fn daily_cells(days: u32) -> Daily {
    if demo::on() { demo_daily(Local::now().date_naive()) } else { stats::daily(days) }
}

pub fn window_title(label: &str) -> String {
    if matches!(label, "5h" | "Month") || jayos_core::pace::is_weekly(label) { crate::view::window_name(label) } else { t(label) }
}

pub fn fmt_cost(c: f64) -> String {
    if c <= 0.0 {
        "$0".into()
    } else if c < 0.01 {
        "<$0.01".into()
    } else if c >= 10_000.0 {
        format!("${:.1}k", c / 1000.0)
    } else if c >= 100.0 {
        format!("${c:.0}")
    } else {
        format!("${c:.2}")
    }
}

pub fn pace_text(b: &Burn) -> (String, u32) {
    let d = b.delta.round() as i64;
    if b.runs_out.is_some() {
        (tf("{0}% ahead of pace", &[&d.max(1)]), 0xFF453A)
    } else if d.abs() <= 3 {
        (t("On pace"), 0x30D158)
    } else if d > 0 {
        (tf("{0}% ahead of pace", &[&d]), 0xFFD60A)
    } else {
        (tf("{0}% in reserve", &[&-d]), 0x30D158)
    }
}

pub fn outlook_text(b: &Burn) -> String {
    if b.used >= 99.5 {
        return t("Limit reached");
    }
    match b.runs_out {
        Some(at) => {
            let left = match dhm((at - b.now).max(60)) {
                (0, 0, m) => format!("{m}m"),
                (0, h, m) => format!("{h}h {m:02}m"),
                (d, h, _) => format!("{d}d {h}h"),
            };
            tf("Runs out in {0}", &[&left])
        }
        None => t("Lasts until reset"),
    }
}

pub fn demo_daily(today: NaiveDate) -> Daily {
    let projects = ["JayOS-AI-Usage", "notch-site", "pricing-api", "dotfiles", "ml-notebooks", "infra"];
    let mut cells = Vec::new();
    for i in 0..90i64 {
        let date = today - Duration::days(i);
        let wave = ((i as f64) * 0.9).sin() * 0.35 + 1.0;
        let weekend = matches!(chrono::Datelike::weekday(&date), chrono::Weekday::Sat | chrono::Weekday::Sun);
        let k = if weekend { 0.35 } else { 1.0 } * wave * if i < 20 { 1.4 } else { 1.0 };
        let p = projects[(i as usize * 7 + 3) % projects.len()];
        let mut push = |source: Source, model: &str, project: &str, tokens: f64, per_m: f64, msgs: f64| {
            let tokens = (tokens * k) as u64;
            if tokens > 0 {
                cells.push(Cell {
                    date,
                    source,
                    model: model.into(),
                    project: project.into(),
                    usage: Usage { tokens, cost: tokens as f64 / 1e6 * per_m, messages: (msgs * k) as u64 },
                });
            }
        };
        push(Source::Claude, "claude-opus-4-8", "JayOS-AI-Usage", 420_000.0, 31.0, 160.0);
        push(Source::Claude, "claude-sonnet-5-5", p, 260_000.0, 7.5, 90.0);
        push(Source::Claude, "claude-haiku-5-5", "notch-site", 90_000.0, 2.4, 30.0);
        if i % 3 != 1 {
            push(Source::Codex, "gpt-5.5", if i % 2 == 0 { "pricing-api" } else { p }, 1_300_000.0, 6.2, 14.0);
        }
    }
    Daily { cells, catching_up: false }
}

fn demo_samples(used: f32, reset: Option<i64>, now: i64, label: &str) -> Vec<(i64, f32)> {
    let (Some(reset), Some(span)) = (reset, jayos_core::pace::span_secs(label)) else { return Vec::new() };
    let start = reset - span;
    let step = (span / 120).max(300);
    let total = (now - start).max(1) as f32;
    let mut out = Vec::new();
    let mut t0 = start + step;
    while t0 < now {
        let f = (t0 - start) as f32 / total;
        let v = used * f.powf(0.8) + 3.0 * ((t0 / step) as f32 * 0.5).sin() * f;
        out.push((t0, v.clamp(0.0, used)));
        t0 += step;
    }
    out
}

#[derive(Debug, PartialEq)]
pub struct CliArgs {
    pub days: u32,
    pub group: Group,
    pub json: bool,
}

pub fn parse_args(args: &[String]) -> Result<CliArgs, String> {
    let mut out = CliArgs { days: 7, group: Group::Day, json: false };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => out.json = true,
            "--days" | "-d" => {
                out.days = it.next().and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=400).contains(n)).ok_or("--days needs a number from 1 to 400")?;
            }
            "--by" => {
                let by = it.next().and_then(|n| GROUPS.iter().find(|g| g.1 == n || g.2 == n));
                out.group = by.ok_or("--by needs day, week or month")?.0;
            }
            "--help" | "-h" => return Err(String::new()),
            other => out.group = GROUPS.iter().find(|g| g.2 == other).ok_or_else(|| format!("unknown option: {other}"))?.0,
        }
    }
    Ok(out)
}

const HELP: &str = "usage: jayos usage [--days N] [--by day|week|month] [--json]\n\nToken totals and estimated API cost from local Claude Code and Codex logs.";

const GROUPS: [(Group, &str, &str, &str); 3] = [(Group::Day, "day", "daily", "Date"), (Group::Week, "week", "weekly", "Week of"), (Group::Month, "month", "monthly", "Month")];

pub fn report_json(b: &Breakdown, g: Group) -> serde_json::Value {
    let mut v = serde_json::to_value(b).unwrap_or_default();
    v["group"] = GROUPS[g as usize].1.into();
    v["buckets"] = serde_json::to_value(stats::buckets(&b.days, g)).unwrap_or_default();
    v["generatedAt"] = Utc::now().to_rfc3339().into();
    v
}

fn thousands(n: u64) -> String {
    crate::view::thousands(n as i64)
}

pub fn report_text(b: &Breakdown, g: Group) -> String {
    let rule = "-".repeat(83);
    let row = |name: &str, claude: u64, codex: u64, all: &Usage| {
        let [claude, codex, tokens, messages] = [claude, codex, all.tokens, all.messages].map(thousands);
        format!("{name:<12} {claude:>15} {codex:>15} {tokens:>15} {messages:>10} {:>11.2}\n", all.cost)
    };
    let mut out = format!("JayOS usage  {} .. {}  (estimated API prices)\n\n", b.from, b.to);
    out += &format!("{:<12} {:>15} {:>15} {:>15} {:>10} {:>11}\n{rule}\n", GROUPS[g as usize].3, "Claude tokens", "Codex tokens", "Total tokens", "Messages", "Cost (USD)");
    for r in stats::buckets(&b.days, g) {
        let date = r.date.format(if g == Group::Month { "%Y-%m" } else { "%Y-%m-%d" }).to_string();
        out += &row(&date, r.claude.tokens, r.codex.tokens, &r.total());
    }
    let (claude, codex) = b.days.iter().fold((0, 0), |a, r| (a.0 + r.claude.tokens, a.1 + r.codex.tokens));
    out += &format!("{rule}\n{}", row("Total", claude, codex, &b.total));
    for (title, rows) in [("Models", &b.models), ("Projects", &b.projects)] {
        if rows.is_empty() {
            continue;
        }
        out += &format!("\n{title:<40} {:>15} {:>11}\n", "Tokens", "Cost (USD)");
        for n in rows {
            let u = n.total();
            out += &format!("{:<40} {:>15} {:>11.2}\n", n.name, thousands(u.tokens), u.cost);
        }
    }
    if b.catching_up {
        out += "\nNote: the logs are still being read for the first time; totals are partial.\n";
    }
    out
}

pub fn run_cli(args: &[String]) -> i32 {
    crate::export::attach_console();
    let a = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("{e}");
            }
            eprintln!("{HELP}");
            return if e.is_empty() { 0 } else { 2 };
        }
    };
    stats::count_wsl(crate::ui::settings::Settings::load().wsl_logs);
    let complete = stats::refresh_all(400);
    let mut d = stats::daily(a.days);
    d.catching_up |= !complete;
    let b = stats::summarize(&d, a.days, Local::now().date_naive(), 10);
    if a.json {
        println!("{}", serde_json::to_string_pretty(&report_json(&b, a.group)).unwrap_or_default());
    } else {
        print!("{}", report_text(&b, a.group));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn cli_arguments() {
        for (line, days, group, json) in [
            ("", 7, Group::Day, false),
            ("--days 30 --json --by week", 30, Group::Week, true),
            ("--by monthly", 7, Group::Month, false),
            ("monthly -d 90", 90, Group::Month, false),
        ] {
            assert_eq!(parse_args(&args(line)), Ok(CliArgs { days, group, json }));
        }
        for bad in ["--days 0", "--days 401", "--by year", "--by", "day", "--what"] {
            assert!(parse_args(&args(bad)).is_err_and(|e| !e.is_empty()), "{bad}");
        }
        assert_eq!(parse_args(&args("--help")), Err(String::new()));
    }

    #[test]
    fn reports_from_demo_data() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        let d = demo_daily(today);
        let b = stats::summarize(&d, 30, today, 3);
        assert_eq!(b.days.len(), 30);
        assert_eq!(b.projects.len(), 4, "top 3 + other");
        assert_eq!(b.models[0].name, "claude-opus-4-8");
        let text = report_text(&b, Group::Week);
        assert!(text.contains("Week of") && text.contains("Total") && text.contains("Projects"));
        let v = report_json(&b, Group::Month);
        assert_eq!(v["group"], "month");
        assert!(v["buckets"].as_array().is_some_and(|a| a.len() == 2));
        assert_eq!(v["days"].as_array().map(|a| a.len()), Some(30));
        assert_eq!(v["days"][29]["date"], "2026-12-20");
    }

    #[test]
    fn number_and_pace_wording() {
        for (cost, text) in [(0.0, "$0"), (0.004, "<$0.01"), (12.345, "$12.35"), (1234.0, "$1234"), (12_345.0, "$12.3k")] {
            assert_eq!(fmt_cost(cost), text);
        }
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(thousands(12), "12");
        crate::i18n::set_test_lang(Some(crate::i18n::Lang::En));
        for (used, pace, outlook) in [(75.0, "25% ahead of pace", "Runs out in 50m"), (48.0, "On pace", "Lasts until reset"), (100.0, "50% ahead of pace", "Limit reached")] {
            let b = burndown("5h", used, Some(18_000), 9_000, &[]).unwrap();
            assert_eq!((pace_text(&b).0.as_str(), outlook_text(&b).as_str()), (pace, outlook));
        }
        assert_eq!(pace_text(&burndown("5h", 75.0, Some(18_000), 9_000, &[]).unwrap()).1, 0xFF453A);
        crate::i18n::set_test_lang(None);
    }

    #[test]
    fn demo_burndowns_cover_each_window() {
        let mut s = ProviderSnapshot::new(ProviderId::Claude, jayos_core::model::ProviderStatus::Ok);
        s.windows = vec![crate::view::window("5h", 40.0, 2), crate::view::window("Week", 65.0, 60)];
        let now = Utc::now().timestamp();
        let pts = demo_samples(65.0, s.windows[1].resets_at.map(|r| r.timestamp()), now, "Week");
        assert!(pts.len() > 20 && pts.iter().all(|p| p.1 <= 65.0));
    }
}
