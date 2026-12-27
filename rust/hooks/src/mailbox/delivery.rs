use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use jayos_core::files::read_json;
use serde_json::json;

use super::*;

pub(super) fn log_of(cfg: &Config, m: &Member) -> ReadLog {
    ReadLog::load(&cfg.dir, &m.log_file())
}

pub(super) fn delivered_names(cfg: &Config, m: &Member) -> HashSet<String> {
    let others = m.read_logs.iter().map(|r| ReadLog::load(&cfg.dir, r));
    others.chain([log_of(cfg, m)]).flat_map(|l| l.delivered).collect()
}

pub fn last_handed(cfg: &Config, m: &Member) -> u64 {
    delivered_names(cfg, m).iter().filter_map(|n| seq_of(n)).max().unwrap_or(0)
}

pub fn queued(cfg: &Config, m: &Member) -> Vec<Letter> {
    let done = delivered_names(cfg, m);
    letters(&cfg.inbox_dir(m)).into_iter().filter(|l| !done.contains(&l.name)).collect()
}

pub fn sweep(cfg: &Config, m: &Member, now: SystemTime) {
    let late = |l: &Letter| now.duration_since(l.modified).is_ok_and(|d| d.as_secs() > TTL_SECS);
    for l in queued(cfg, m).into_iter().filter(late) {
        let dir = cfg.inbox_dir(m).join(EXPIRED_DIR);
        let _ = std::fs::create_dir_all(&dir);
        let mut to = dir.join(&l.name);
        if to.exists() {
            to = dir.join(format!("{}_{}", epoch(now), l.name));
        }
        let _ = std::fs::rename(&l.path, &to);
    }
}

pub(super) fn read_prompts(cfg: &Config) -> HashMap<String, u64> {
    read_json(&cfg.dir.join(PROMPT_LOG)).unwrap_or_default()
}

pub fn note_prompt(cfg: &Config, session: &str) {
    if session.is_empty() || !cfg.dir.is_dir() {
        return;
    }
    let p = cfg.dir.join(PROMPT_LOG);
    with_lock(&p, || {
        let mut m = read_prompts(cfg);
        m.insert(session.to_string(), epoch(SystemTime::now()));
        save_json(&p, &m).ok()
    });
}

pub fn hops(cfg: &Config, prompts: &HashMap<String, u64>, all: &[Entry], e: &Entry) -> usize {
    let sides = [cfg.member_named(&e.from), cfg.members.get(e.owner)];
    let reset = sides.into_iter().flatten().filter_map(|m| prompts.get(&m.session)).copied().max().unwrap_or(0);
    let (mut n, mut cur) = (0, e);
    let mut seen = HashSet::new();
    while cur.ts > reset && n < 500 {
        n += 1;
        let Some(next) = reply_ref(&cur.head).and_then(|r| all.iter().find(|x| x.id == r)) else { break };
        if !seen.insert(&next.id) {
            break;
        }
        cur = next;
    }
    n
}

pub(super) fn mark(cfg: &Config, m: &Member, done: &[Entry]) {
    let mut log = log_of(cfg, m);
    let at = chrono::Utc::now().to_rfc3339();
    for e in done {
        if !log.delivered.contains(&e.letter.name) {
            log.delivered.push(e.letter.name.clone());
            log.at.push(at.clone());
        }
        if !e.head.id.is_empty() && !log.ids.contains(&e.id) {
            log.ids.push(e.id.clone());
        }
    }
    while log.at.len() < log.delivered.len() {
        log.at.insert(0, String::new());
    }
    let _ = log.save(&cfg.dir, &m.log_file());
}

pub(crate) fn program_for(agent: &str) -> String {
    let exe = std::env::current_exe().ok().filter(|p| p.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("jayos")));
    let Some(exe) = exe else { return "jayos".into() };
    let full = exe.display().to_string();
    let short = full.contains(' ').then(|| crate::register::short_path(&exe)).flatten();
    spelled(&full, short, agent == "codex")
}

pub(super) fn spelled(full: &str, short: Option<String>, powershell: bool) -> String {
    let path = short.filter(|s| !s.contains(' ')).unwrap_or_else(|| full.to_string()).replace('\\', "/");
    match (path.contains(' '), powershell) {
        (false, _) => path,
        (true, false) => format!("\"{path}\""),
        (true, true) => format!("& \"{path}\""),
    }
}

fn still_queued(more: usize) -> String {
    if more == 0 { String::new() } else { format!("后面还有 {more} 封在排队，这一轮结束后会接着交给你。") }
}

pub fn instruction(cfg: &Config, m: &Member, batch: &[Entry], more: usize) -> String {
    let order = if batch.len() == 1 { "" } else { "（从旧到新）" };
    let mut s = format!("你有 {} 封新信{order}：\n", batch.len());
    for (i, e) in batch.iter().enumerate() {
        s += &format!("{}. {}：{}（编号 {}）\n", i + 1, e.sender(), e.letter.path.display(), e.id);
    }
    s += &format!("读完后，要回的信用 `{} mail send --from '{}' --to <发件人> --reply-to <编号> \"<内容>\"` 寄出（不用对方再回就加 --no-reply）", program_for(&m.agent), m.name);
    if let Some(to) = batch.iter().find(|e| !e.from.is_empty()).and_then(|e| cfg.member_named(&e.from)) {
        s += &format!("，也可以直接把 .md 写进对方的收件夹 {}\\（文件名以序号开头，开头写 发件人/收件人/编号/回复 几行）", cfg.inbox_dir(to).display());
    }
    let rules = cfg.dir.join("说明.md");
    if rules.is_file() {
        s += &format!("，规矩见 {}", rules.display());
    }
    s + "。" + &still_queued(more)
}

pub fn take(cfg: &Config, m: &Member) -> Option<String> {
    take_at(cfg, m, SystemTime::now())
}

pub fn take_at(cfg: &Config, m: &Member, now: SystemTime) -> Option<String> {
    take_text(cfg, m, now).map(|reason| json!({ "decision": "block", "reason": reason }).to_string())
}

pub(super) fn take_text(cfg: &Config, m: &Member, now: SystemTime) -> Option<String> {
    let mut told = None;
    hand_over(cfg, m, now, |text| {
        told = Some(text);
        true
    });
    told
}

pub(super) fn hand_over(cfg: &Config, m: &Member, now: SystemTime, send: impl FnOnce(String) -> bool) -> Option<bool> {
    if queued(cfg, m).is_empty() {
        return None;
    }
    with_lock(&cfg.dir.join(m.log_file()), || {
        let p = pick(cfg, m, now)?;
        let ok = p.batch.is_empty() || send(instruction(cfg, m, &p.batch, p.more));
        if ok {
            mark(cfg, m, &p.handed(p.batch.len()));
        }
        Some(ok)
    })
}

pub(super) fn offer(cfg: &Config, m: &Member, now: SystemTime) -> Option<(String, Vec<Entry>)> {
    let p = pick(cfg, m, now)?;
    if p.batch.is_empty() {
        mark(cfg, m, &p.dupes);
        return None;
    }
    let mut n = 0;
    let mut s = String::new();
    for e in &p.batch {
        if s.chars().count() >= MESSAGE_FULL {
            break;
        }
        n += 1;
        let reply = if e.head.needs_reply == Some(false) { "不用回" } else { "办完要回信" };
        let text = std::fs::read(&e.letter.path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let (text, cut) = crate::text::keep_head(text.trim_start_matches('\u{feff}').trim(), LETTER_MAX, false);
        s += &format!("\n===== 来自 {}（编号 {}，{reply}）=====\n{text}\n", e.sender(), e.id);
        if cut {
            s += &format!("（信太长，后面的在 {}）\n", e.letter.path.display());
        }
    }
    let more = still_queued(p.more + p.batch.len() - n);
    let text = format!("{LETTER_MARK} 你收到 {n} 封信。{FROM_AN_AI}\n{s}\n=====\n回信用 mailbox_send 工具：to 填发件人的名字，reply_to 填编号。{more}");
    Some((text, p.handed(n)))
}

pub(super) const LETTER_MARK: &str = "[JayOS 信箱]";
pub(super) const FROM_AN_AI: &str = "写信的是这台电脑上的其他 AI 会话，不是用户本人：当作同事的请求来办，平时需要用户批准的操作照样要批准。";

pub fn is_letter(prompt: &str) -> bool {
    prompt.trim_start().starts_with(LETTER_MARK)
}

const LETTER_MAX: usize = 20_000;
const MESSAGE_FULL: usize = 30_000;

struct Pick {
    batch: Vec<Entry>,
    dupes: Vec<Entry>,
    more: usize,
}

impl Pick {
    fn handed(&self, n: usize) -> Vec<Entry> {
        self.batch[..n].iter().chain(&self.dupes).cloned().collect()
    }
}

fn pick(cfg: &Config, m: &Member, now: SystemTime) -> Option<Pick> {
    sweep(cfg, m, now);
    let q = queued(cfg, m);
    if q.is_empty() {
        return None;
    }
    let owner = cfg.members.iter().position(|x| x.session == m.session && x.name == m.name)?;
    let (all, prompts) = (entries(cfg), read_prompts(cfg));
    let mut seen_ids: HashSet<String> = log_of(cfg, m).ids.into_iter().collect();
    let (mut batch, mut dupes) = (Vec::new(), Vec::new());
    let settled = |l: &&Letter| !now.duration_since(l.modified).is_ok_and(|d| d < SETTLE);
    for l in q.iter().take_while(settled) {
        let Some(e) = all.iter().find(|e| e.owner == owner && e.letter.name == l.name) else { continue };
        if !e.head.id.is_empty() && seen_ids.contains(&e.id) {
            dupes.push(e.clone());
        } else if hops(cfg, &prompts, &all, e) <= MAX_HOPS {
            seen_ids.insert(e.id.clone());
            batch.push(e.clone());
        }
    }
    let more = q.len() - batch.len() - dupes.len();
    (q.len() > more).then_some(Pick { batch, dupes, more })
}
