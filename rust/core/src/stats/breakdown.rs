use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use chrono::{Datelike, Local, NaiveDate};
use serde::Serialize;

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    Claude,
    Codex,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Usage {
    pub tokens: u64,
    pub cost: f64,
    pub messages: u64,
}

impl Usage {
    pub fn add(&mut self, o: &Usage) {
        self.tokens += o.tokens;
        self.cost += o.cost;
        self.messages += o.messages;
    }

    fn plus(mut self, o: &Usage) -> Usage {
        self.add(o);
        self
    }

    fn is_empty(&self) -> bool {
        self.tokens == 0 && self.messages == 0 && self.cost < 5e-7
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub date: NaiveDate,
    pub source: Source,
    pub model: String,
    pub project: String,
    pub usage: Usage,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Daily {
    pub cells: Vec<Cell>,
    pub catching_up: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct DayRow {
    pub date: NaiveDate,
    pub claude: Usage,
    pub codex: Usage,
}

impl DayRow {
    pub fn total(&self) -> Usage {
        self.claude.plus(&self.codex)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Named {
    pub name: String,
    pub claude: Usage,
    pub codex: Usage,
    pub other: bool,
}

impl Named {
    pub fn total(&self) -> Usage {
        self.claude.plus(&self.codex)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Breakdown {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub days: Vec<DayRow>,
    pub models: Vec<Named>,
    pub projects: Vec<Named>,
    pub total: Usage,
    pub catching_up: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Day,
    Week,
    Month,
}

pub fn daily(days: u32) -> Daily {
    let from = Local::now().date_naive() - chrono::Duration::days(days.max(1) as i64 - 1);
    Daily { cells: STORE.glance(|st| cells(st.ready(), from)), catching_up: BEHIND.iter().any(|b| b.load(Ordering::Relaxed)) }
}

pub fn refresh_all(max_polls: u32) -> bool {
    (0..max_polls.max(1)).any(|_| ![claude(), codex()].iter().flatten().any(|s| s.catching_up))
}

fn cells(st: &Store, from: NaiveDate) -> Vec<Cell> {
    let mut agg: BTreeMap<(NaiveDate, Source, String, String), Usage> = BTreeMap::new();
    for (src, map) in [(Source::Claude, &st.claude), (Source::Codex, &st.codex)] {
        for (_, f) in map.iter().filter(counted) {
            let project = if f.project.is_empty() { UNKNOWN } else { f.project.as_str() };
            for (d, day) in f.days.range(from.to_string()..) {
                let Ok(date) = d.parse::<NaiveDate>() else { continue };
                let mut add = |model: &str, u: Usage| {
                    if !u.is_empty() {
                        agg.entry((date, src, model.to_string(), project.to_string())).or_default().add(&u);
                    }
                };
                if day.models.is_empty() {
                    add(UNKNOWN, Usage { tokens: day.tokens, cost: day.cost, messages: day.messages });
                }
                for c in &day.models {
                    let model = st.models.get(c.0 as usize).map(String::as_str).unwrap_or(UNKNOWN);
                    add(model, Usage { tokens: c.1, cost: c.2 as f64 / 1e6, messages: c.3 });
                }
            }
        }
    }
    agg.into_iter().map(|((date, source, model, project), usage)| Cell { date, source, model, project, usage }).collect()
}

fn by_cost(a: &Named, b: &Named) -> std::cmp::Ordering {
    let (x, y) = (a.total(), b.total());
    y.cost.total_cmp(&x.cost).then(y.tokens.cmp(&x.tokens)).then(a.name.cmp(&b.name))
}

pub fn summarize(d: &Daily, days: u32, today: NaiveDate, top: usize) -> Breakdown {
    let n = days.max(1) as i64;
    let from = today - chrono::Duration::days(n - 1);
    let mut days: Vec<DayRow> = (0..n).map(|i| DayRow { date: from + chrono::Duration::days(i), ..Default::default() }).collect();
    let mut models: BTreeMap<&str, Named> = BTreeMap::new();
    let mut projects: BTreeMap<&str, Named> = BTreeMap::new();
    let mut total = Usage::default();
    for c in d.cells.iter().filter(|c| (from..=today).contains(&c.date)) {
        let day = &mut days[(c.date - from).num_days() as usize];
        let model = models.entry(&c.model).or_default();
        let project = projects.entry(&c.project).or_default();
        let sides = match c.source {
            Source::Claude => [&mut day.claude, &mut model.claude, &mut project.claude],
            Source::Codex => [&mut day.codex, &mut model.codex, &mut project.codex],
        };
        sides.into_iter().chain([&mut total]).for_each(|u| u.add(&c.usage));
    }
    let sorted = |map: BTreeMap<&str, Named>| {
        let mut v: Vec<Named> = map.into_iter().map(|(name, n)| Named { name: name.to_string(), ..n }).collect();
        v.sort_by(by_cost);
        v
    };
    let mut projects = sorted(projects);
    if projects.len() > top {
        let mut o = Named { name: "(other)".into(), other: true, ..Default::default() };
        for r in projects.split_off(top) {
            o.claude.add(&r.claude);
            o.codex.add(&r.codex);
        }
        projects.push(o);
    }
    Breakdown { from, to: today, days, models: sorted(models), projects, total, catching_up: d.catching_up }
}

pub fn buckets(days: &[DayRow], g: Group) -> Vec<DayRow> {
    let mut out: Vec<DayRow> = Vec::new();
    for r in days {
        match out.last_mut() {
            Some(b) if bucket_start(b.date, g) == bucket_start(r.date, g) => {
                b.claude.add(&r.claude);
                b.codex.add(&r.codex);
            }
            _ => out.push(r.clone()),
        }
    }
    out
}

fn bucket_start(d: NaiveDate, g: Group) -> NaiveDate {
    match g {
        Group::Day => d,
        Group::Week => d - chrono::Duration::days(d.weekday().num_days_from_monday() as i64),
        Group::Month => d.with_day(1).unwrap_or(d),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Temp;
    use crate::stats::scan::tests::{claude_row, codex_row, token_count};
    use serde_json::json;

    #[test]
    fn breakdown_by_day_model_and_project() {
        let root = Temp::new("breakdown");
        let today = Local::now().date_naive();
        let noon = |d: NaiveDate| d.and_hms_opt(12, 0, 0).unwrap().and_local_timezone(Local).unwrap().to_rfc3339();
        let (t0, t1) = (noon(today), noon(today - chrono::Duration::days(1)));
        let claude = |ts: &str, id: &str, model: &str, cwd: &str, i: u64, o: u64| claude_row(ts, id, model, cwd, json!({"input_tokens": i, "output_tokens": o}));
        let write = |file: &str, text: String| {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let alpha = r"C:\src\alpha";
        let first = claude(&t0, "1", "claude-opus-4-8", alpha, 1_000_000, 0);
        write(r"claude\C--src-alpha\s1.jsonl", first + &claude(&t1, "2", "claude-haiku-5-5", alpha, 0, 1_000_000));
        write(r"claude\C--src-beta\s2.jsonl", claude(&t0, "3", "claude-opus-4-8", "/home/x/beta/", 10, 10));
        let mut st = Store::default();
        update(&mut st, Source::Claude, &[root.join("claude")]);
        assert_eq!(st.models, vec!["claude-opus-4-8", "claude-haiku-5-5"]);

        let rows = [
            codex_row(&t0, "session_meta", json!({"id": "x", "cwd": alpha})),
            codex_row(&t0, "turn_context", json!({"cwd": alpha, "model": "gpt-5.5"})),
            codex_row(&t0, "event_msg", json!({"type": "user_message", "message": "hi"})),
            token_count(&t0, 100, 0, 20),
        ];
        write(r"codex\rollout.jsonl", rows.concat());
        update(&mut st, Source::Codex, &[root.join("codex")]);

        let d = Daily { cells: cells(&st, today - chrono::Duration::days(6)), catching_up: false };
        let b7 = summarize(&d, 7, today, 8);
        assert_eq!(b7.days.len(), 7);
        assert_eq!(b7.days[6].date, today);
        assert_eq!(b7.days[6].claude.tokens, 1_000_020);
        assert_eq!(b7.days[5].claude.tokens, 1_000_000);
        assert_eq!((b7.days[6].codex.tokens, b7.days[6].codex.messages), (120, 1));
        assert_eq!(b7.models[0].name, "claude-opus-4-8");
        assert!((b7.models[0].claude.cost - 5.0003).abs() < 1e-6, "{}", b7.models[0].claude.cost);
        assert_eq!(b7.models[1].name, "claude-haiku-5-5");
        assert!(b7.models.iter().any(|m| m.name == "gpt-5.5" && m.codex.tokens == 120));
        let alpha = b7.projects.iter().find(|p| p.name == "alpha").unwrap();
        assert_eq!((alpha.claude.tokens, alpha.codex.tokens), (2_000_000, 120));
        assert!(b7.projects.iter().any(|p| p.name == "beta"));
        assert_eq!(b7.total.messages, 4);
        let b1 = summarize(&d, 1, today, 8);
        assert!(b1.models.iter().all(|m| m.name != "claude-haiku-5-5"));
        let top1 = summarize(&d, 7, today, 1);
        assert_eq!(top1.projects.len(), 2);
        assert!(top1.projects[1].other);
    }

    #[test]
    fn weeks_and_months_merge_days() {
        let u = |t: u64| Usage { tokens: t, cost: t as f64, messages: 1 };
        let start = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        let days: Vec<DayRow> = (0..10).map(|i| DayRow { date: start + chrono::Duration::days(i), claude: u(1), codex: u(2) }).collect();
        let w = buckets(&days, Group::Week);
        assert_eq!(w.iter().map(|r| r.claude.tokens).collect::<Vec<_>>(), vec![2, 7, 1]);
        assert_eq!(w[1].date, NaiveDate::from_ymd_opt(2026, 11, 30).unwrap());
        let m = buckets(&days, Group::Month);
        assert_eq!(m.iter().map(|r| r.total().tokens).collect::<Vec<_>>(), vec![9, 21]);
        assert_eq!(m[1].date, NaiveDate::from_ymd_opt(2026, 12, 1).unwrap());
        assert_eq!(buckets(&days, Group::Day).len(), 10);
    }
}
