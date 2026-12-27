use std::borrow::Borrow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{DateTime, Local, NaiveDate};
use serde_json::Value;

use super::*;
use crate::model::LocalStats;
use crate::providers::util::{count, text, walk_files};

static EXTRA_ROOTS: Mutex<[Vec<PathBuf>; 2]> = Mutex::new([Vec::new(), Vec::new()]);
pub(super) static BEHIND: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];

static WSL: AtomicBool = AtomicBool::new(false);

pub fn count_wsl(on: bool) {
    WSL.store(on, Ordering::Relaxed);
}

pub(super) fn counted((key, _): &(&String, &FileState)) -> bool {
    !is_wsl(key) || WSL.load(Ordering::Relaxed)
}

pub fn set_extra_roots(claude: Vec<PathBuf>, codex: Vec<PathBuf>) {
    *crate::lock(&EXTRA_ROOTS) = [claude, codex];
}

pub fn claude() -> Option<LocalStats> {
    refresh(Source::Claude, crate::paths::claude_dir().join("projects"))
}

pub fn codex() -> Option<LocalStats> {
    refresh(Source::Codex, crate::paths::codex_dir().join("sessions"))
}

fn refresh(source: Source, main: PathBuf) -> Option<LocalStats> {
    let mut roots = vec![main];
    roots.extend_from_slice(&crate::lock(&EXTRA_ROOTS)[source as usize]);
    if !roots.iter().any(|r| r.is_dir()) {
        return None;
    }
    STORE.with(|st| {
        let (changed, behind) = update(st.ready(), source, &roots);
        BEHIND[source as usize].store(behind, Ordering::Relaxed);
        let files = st.files(source);
        let files = || files.iter().filter(counted).map(|(_, f)| f);
        let sessions = files().filter(|f| f.counts_as_session).count() as u64;
        let stats = LocalStats { sessions, catching_up: behind, ..totals(files().flat_map(|f| &f.days), Local::now().date_naive()) };
        (changed, Some(stats))
    })
}

pub(super) fn is_wsl(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.starts_with(r"\\wsl.localhost\") || k.starts_with(r"\\wsl$\")
}

pub(super) fn update(st: &mut Store, source: Source, roots: &[PathBuf]) -> (bool, bool) {
    let mut files = Vec::new();
    for root in roots {
        walk_files(root, 6, &|p| p.extension().is_some_and(|x| x == "jsonl"), &mut files);
    }
    let mut changed = false;
    let mut behind = false;
    let mut live = HashSet::new();
    for f in files {
        let Ok(len) = f.metadata().map(|m| m.len()) else { continue };
        let key = f.to_string_lossy().to_string();
        live.insert(key.clone());
        let mut state = st.files(source).remove(&key).unwrap_or_default();
        if len < state.offset {
            state = FileState::default();
        }
        if len > state.offset {
            let is_sub = key.contains("subagents");
            let inside = roots.iter().find_map(|root| f.strip_prefix(root).ok()).and_then(|r| r.components().next());
            let folder = inside.map(|c| c.as_os_str().to_string_lossy()).unwrap_or_default();
            let read = for_each_line(&f, state.offset, len, |line| match source {
                Source::Claude => claude_line(st, &mut state, line, is_sub, &folder),
                Source::Codex => codex_line(st, &mut state, line),
            });
            state.offset += read;
            changed |= read > 0;
            behind |= read > 0 && len - state.offset > 64 * 1024;
        }
        st.files(source).insert(key, state);
    }
    let map = st.files(source);
    changed |= prune(map, &live, Local::now().date_naive(), |f| &mut f.days);
    (changed, behind)
}

fn for_each_line(path: &Path, from: u64, len: u64, mut f: impl FnMut(&str)) -> u64 {
    let Ok(mut file) = std::fs::File::open(path) else { return 0 };
    if file.seek(SeekFrom::Start(from)).is_err() {
        return 0;
    }
    let want = (len - from).min(SLICE_BYTES);
    let mut reader = BufReader::with_capacity(256 * 1024, file.take(want));
    let mut buf = Vec::new();
    let mut consumed = 0u64;
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if buf.last() != Some(&b'\n') {
                    if consumed == 0 && want == SLICE_BYTES && buf.len() as u64 >= want {
                        return want;
                    }
                    break;
                }
                consumed += n as u64;
                f(&String::from_utf8_lossy(&buf[..buf.len() - 1]));
            }
        }
    }
    consumed
}

fn local_day(row: &Value) -> Option<(String, bool)> {
    let t = DateTime::parse_from_rfc3339(text(row, "/timestamp")?).ok()?.with_timezone(&Local);
    Some((t.date_naive().to_string(), is_after_hours(&t)))
}

pub fn project_label(cwd: &str) -> String {
    let t = cwd.trim_end_matches(['\\', '/']);
    t.rsplit(['\\', '/']).find(|p| !p.is_empty()).unwrap_or(t).to_string()
}

fn claude_line(st: &mut Store, state: &mut FileState, line: &str, is_subagent: bool, folder: &str) {
    if !line.contains("\"usage\"") || !line.contains("\"assistant\"") {
        return;
    }
    let Ok(o) = serde_json::from_str::<Value>(line) else { return };
    if text(&o, "/type") != Some("assistant") {
        return;
    }
    let Some(u) = o.pointer("/message/usage") else { return };
    let Some((day, after)) = local_day(&o) else { return };
    let field = |path: &str| text(&o, path).unwrap_or("");
    if !st.first_time(&format!("{}:{}", field("/message/id"), field("/requestId"))) {
        return;
    }
    let model = field("/message/model");
    let tokens = crate::pricing::ClaudeTokens {
        input: count(u, "/input_tokens"),
        output: count(u, "/output_tokens"),
        cache_write: count(u, "/cache_creation_input_tokens"),
        cache_write_1h: count(u, "/cache_creation/ephemeral_1h_input_tokens"),
        cache_read: count(u, "/cache_read_input_tokens"),
        fast: text(u, "/speed") == Some("fast"),
    };
    if state.project.is_empty() {
        state.project = text(&o, "/cwd").map_or_else(|| folder.to_string(), project_label);
    }
    let used = Day {
        tokens: tokens.input + tokens.output,
        messages: 1,
        input: tokens.input,
        output: tokens.output,
        cost: crate::pricing::claude_cost(model, &tokens),
        ..Default::default()
    };
    state.days.entry(day).or_default().add(&used, st.model_index(model), after);
    state.counts_as_session |= !is_subagent;
}

fn codex_line(st: &mut Store, state: &mut FileState, line: &str) {
    const CONTEXT: [&str; 3] = ["turn_context", "session_meta", "token_usage_record"];
    if !["token_count", "user_message", "UserMessage"].iter().chain(&CONTEXT).any(|k| line.contains(k)) {
        return;
    }
    let Ok(o) = serde_json::from_str::<Value>(line) else { return };
    let (kind, payload) = (text(&o, "/type").unwrap_or(""), text(&o, "/payload/type").unwrap_or(""));
    if CONTEXT.contains(&kind) {
        if let Some(m) = text(&o, "/payload/model") {
            state.model = Some(st.model_index(m));
        }
        if let Some(c) = text(&o, "/payload/cwd").filter(|_| state.project.is_empty()) {
            state.project = project_label(c);
        }
        return;
    }
    let Some((day, after)) = local_day(&o) else { return };
    let asked = payload == "user_message" || payload == "item_completed" && text(&o, "/payload/item/type") == Some("UserMessage");
    let used = if kind == "event_msg" && asked {
        Day { messages: 1, ..Default::default() }
    } else if kind == "token_count" || payload == "token_count" {
        let Some(total) = o.pointer("/payload/info/total_token_usage") else { return };
        let now = ["/input_tokens", "/cached_input_tokens", "/output_tokens"].map(|k| count(total, k));
        let fresh = |v: [u64; 3]| v[0].saturating_sub(v[1]) + v[2];
        let prev = state.prev.replace(now).filter(|prev| now.iter().zip(prev).all(|(a, b)| a >= b)).unwrap_or_default();
        let [input, cached, output] = [0, 1, 2].map(|i| now[i] - prev[i]);
        if input + cached + output == 0 {
            return;
        }
        let tokens = fresh(now).saturating_sub(fresh(prev));
        Day { tokens, input, output, cost: crate::pricing::codex_cost(input, cached, output), ..Default::default() }
    } else {
        return;
    };
    let model = state.model.unwrap_or_else(|| st.model_index(UNKNOWN));
    state.days.entry(day).or_default().add(&used, model, after);
    state.counts_as_session = true;
}

pub(crate) fn prune<F, D>(map: &mut HashMap<String, F>, live: &HashSet<String>, today: NaiveDate, days: impl Fn(&mut F) -> &mut BTreeMap<String, D>) -> bool {
    let cutoff = (today - chrono::Duration::days(KEEP_DAYS)).to_string();
    let mut changed = false;
    map.retain(|k, f| {
        let days = days(f);
        let before = days.len();
        days.retain(|d, _| *d >= cutoff);
        let stays = live.contains(k) || !days.is_empty();
        changed |= days.len() != before || !stays;
        stays
    });
    changed
}

pub(crate) fn totals<'a, D: Borrow<Day>>(days: impl Iterator<Item = (&'a String, D)>, today: NaiveDate) -> LocalStats {
    let week = (today - chrono::Duration::days(6)).to_string();
    let today = today.to_string();
    let mut s = LocalStats::default();
    for (d, day) in days {
        let day: &Day = day.borrow();
        s.total_tokens += day.tokens;
        s.messages += day.messages;
        s.in_tokens += day.input;
        s.out_tokens += day.output;
        s.cost_usd += day.cost;
        if *d >= week {
            s.week_tokens += day.tokens;
            s.week_cost_usd += day.cost;
        }
        if *d == today {
            s.today_tokens += day.tokens;
            s.today_cost_usd += day.cost;
            s.today_messages += day.messages;
            s.today_after_hours_messages += day.after_hours_messages;
            s.today_after_hours_tokens += day.after_hours_tokens;
        }
    }
    s
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::files::Temp;
    use chrono::{TimeZone, Utc};
    use serde_json::json;
    use std::io::Write;

    pub(in crate::stats) fn claude_row(ts: &str, id: &str, model: &str, cwd: &str, usage: Value) -> String {
        let message = json!({"id": format!("m{id}"), "model": model, "usage": usage});
        format!("{}\n", json!({"type": "assistant", "timestamp": ts, "cwd": cwd, "requestId": format!("r{id}"), "message": message}))
    }

    pub(in crate::stats) fn codex_row(ts: &str, kind: &str, payload: Value) -> String {
        format!("{}\n", json!({"type": kind, "timestamp": ts, "payload": payload}))
    }

    pub(in crate::stats) fn token_count(ts: &str, input: u64, cached: u64, output: u64) -> String {
        let total = json!({"input_tokens": input, "cached_input_tokens": cached, "output_tokens": output});
        codex_row(ts, "event_msg", json!({"type": "token_count", "info": {"total_token_usage": total}}))
    }

    fn stats(st: &mut Store, source: Source, today: NaiveDate) -> LocalStats {
        totals(st.files(source).values().flat_map(|f| &f.days), today)
    }

    fn today() -> NaiveDate {
        Local::now().date_naive()
    }

    #[test]
    fn claude_incremental_and_dedupe() {
        let root = Temp::new("claude-scan");
        let proj = root.join("p1");
        std::fs::create_dir_all(&proj).unwrap();
        let f = proj.join("a.jsonl");
        let ts = Utc::now().to_rfc3339();
        let line = |id: &str, i: u64, o: u64| claude_row(&ts, id, "", "", json!({"input_tokens": i, "output_tokens": o}));
        let roots = [root.to_path_buf()];
        std::fs::write(&f, format!("{{\"type\":\"user\",\"x\":1}}\n{}{}", line("1", 10, 5), line("2", 1, 1))).unwrap();
        let mut st = Store::default();
        assert!(update(&mut st, Source::Claude, &roots).0);
        let t = stats(&mut st, Source::Claude, today());
        assert_eq!((t.today_tokens, t.today_messages), (17, 2));
        assert_eq!((t.in_tokens, t.out_tokens, t.messages), (11, 6, 2));
        assert!(st.claude.values().all(|f| f.counts_as_session && f.project == "p1"));

        let mut h = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
        write!(h, "{}{}{{\"type\":\"assist", line("3", 100, 0), line("1", 10, 5)).unwrap();
        drop(h);
        assert!(update(&mut st, Source::Claude, &roots).0);
        let t = stats(&mut st, Source::Claude, today());
        assert_eq!((t.today_tokens, t.today_messages), (117, 3));
        std::fs::write(proj.join("b.jsonl"), line("2", 1, 1)).unwrap();
        update(&mut st, Source::Claude, &roots);
        assert_eq!(stats(&mut st, Source::Claude, today()).today_tokens, 117);
    }

    #[test]
    fn a_long_line_nobody_finishes_is_not_waited_for() {
        let root = Temp::new("codex-unfinished");
        let ts = Utc::now().to_rfc3339();
        std::fs::write(root.join("rollout.jsonl"), token_count(&ts, 100, 0, 10) + &"x".repeat(100_000)).unwrap();
        let mut st = Store::default();
        update(&mut st, Source::Codex, &[root.to_path_buf()]);
        assert_eq!(update(&mut st, Source::Codex, &[root.to_path_buf()]), (false, false));
        assert_eq!(stats(&mut st, Source::Codex, today()).today_tokens, 110);
    }

    #[test]
    fn codex_cumulative_deltas() {
        let root = Temp::new("codex-scan");
        let ts = Utc::now().to_rfc3339();
        let item = |kind: &str| codex_row(&ts, "event_msg", json!({"type": "item_completed", "item": {"type": kind, "text": "UserMessage"}}));
        let hi = codex_row(&ts, "event_msg", json!({"type": "user_message", "message": "hi"})) + &item("UserMessage") + &item("AgentMessage");
        let counts = [(100, 0, 10), (250, 100, 20), (250, 100, 20)].map(|(i, c, o)| token_count(&ts, i, c, o)).concat();
        std::fs::write(root.join("rollout.jsonl"), hi + &counts).unwrap();
        let mut st = Store::default();
        update(&mut st, Source::Codex, &[root.to_path_buf()]);
        let t = stats(&mut st, Source::Codex, today());
        assert_eq!((t.today_tokens, t.today_messages), (170, 2));
        assert_eq!((t.in_tokens, t.out_tokens, t.messages), (250, 20, 2));
        assert!(st.codex.values().all(|f| f.counts_as_session));
        let want = crate::pricing::codex_cost(250, 100, 20);
        assert!((t.cost_usd - want).abs() < 1e-12);

        let state = st.codex.values_mut().next().unwrap();
        let mut state = std::mem::take(state);
        codex_line(&mut st, &mut state, &token_count(&ts, 30, 10, 5));
        assert_eq!(state.days.values().map(|d| d.tokens).sum::<u64>(), 170 + 25, "a count that went down starts over");
    }

    #[test]
    fn old_days_and_empty_files_are_pruned() {
        let mut fs = FileState::default();
        fs.days.insert("2000-01-01".into(), Day { tokens: 5, messages: 1, ..Default::default() });
        let mut map = HashMap::from([("gone".to_string(), fs)]);
        assert!(prune(&mut map, &HashSet::new(), today(), |f| &mut f.days));
        assert!(map.is_empty());
    }

    #[test]
    fn dedupe_window_is_bounded() {
        let mut st = Store::default();
        for i in 0..(RECENT_KEYS + 10) {
            assert!(st.first_time(&i.to_string()));
        }
        assert_eq!((st.recent.len(), st.recent_set.len()), (RECENT_KEYS, RECENT_KEYS));
    }

    #[test]
    fn claude_cost_by_model_and_after_hours() {
        let sat = Local.with_ymd_and_hms(2026, 12, 19, 12, 0, 0).unwrap();
        let m = 1_000_000;
        let usage = json!({
            "input_tokens": m, "output_tokens": m, "cache_read_input_tokens": m, "cache_creation_input_tokens": m,
            "cache_creation": {"ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": m}, "speed": "standard"
        });
        let mut st = Store::default();
        let mut state = FileState::default();
        claude_line(&mut st, &mut state, &claude_row(&sat.to_rfc3339(), "1", "claude-opus-4-8", "", usage), false, "");
        st.claude.insert("c.jsonl".into(), state);
        let t = stats(&mut st, Source::Claude, sat.date_naive());
        assert!((t.cost_usd - (5.0 + 25.0 + 0.5 + 10.0)).abs() < 1e-9, "{}", t.cost_usd);
        assert_eq!((t.today_after_hours_messages, t.today_after_hours_tokens), (1, 2_000_000));
    }

    #[test]
    fn several_roots_today_and_week_cost_and_wsl_kept() {
        let (a, b) = (Temp::new("roots-a"), Temp::new("roots-b"));
        let ts = Utc::now().to_rfc3339();
        let line = |id: &str| claude_row(&ts, id, "claude-sonnet-4", "", json!({"input_tokens": 1_000_000, "output_tokens": 0}));
        std::fs::write(a.join("x.jsonl"), line("1")).unwrap();
        std::fs::write(b.join("y.jsonl"), line("2")).unwrap();
        let mut old = FileState::default();
        let d3 = (today() - chrono::Duration::days(3)).to_string();
        old.days.insert(d3, Day { tokens: 10, cost: 2.0, ..Default::default() });
        let wsl_key = r"\\wsl.localhost\Ubuntu\home\me\.claude\projects\p\z.jsonl";
        let mut st = Store::default();
        st.claude.insert(wsl_key.into(), old);
        let full = stats(&mut st, Source::Claude, today());
        assert!((full.week_cost_usd - 2.0).abs() < 1e-9 && full.today_cost_usd == 0.0);
        update(&mut st, Source::Claude, &[a.to_path_buf(), b.to_path_buf()]);
        let t = stats(&mut st, Source::Claude, today());
        assert_eq!(t.today_tokens, 2_000_000);
        assert!((t.today_cost_usd - 6.0).abs() < 1e-9 && (t.week_cost_usd - 8.0).abs() < 1e-9, "a stopped distro keeps its days: {t:?}");
        assert_eq!(st.claude.iter().filter(counted).count(), 2, "the switch is off");
        assert!(is_wsl(r"\\wsl$\Debian\x") && !is_wsl(r"C:\x"));
    }

    #[test]
    fn after_hours_rule() {
        for (day, hour, after) in [(21, 8, false), (21, 17, false), (21, 7, true), (21, 18, true), (19, 12, true), (20, 12, true)] {
            assert_eq!(is_after_hours(&Local.with_ymd_and_hms(2026, 12, day, hour, 30, 0).unwrap()), after, "{day} {hour}");
        }
    }
}
