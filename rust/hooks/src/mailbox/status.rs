use std::cmp::Reverse;
use std::path::PathBuf;

use serde_json::json;

use super::*;

pub fn intro(cfg: &Config, m: &Member) -> Option<String> {
    let others = cfg.visible_members(chrono::Utc::now());
    let there = |a: &str| others.iter().any(|(_, o)| o.agent == a && o.on && o.session != m.session);
    let names: Vec<&str> = ["claude", "codex", "deepseek"].into_iter().filter(|a| there(a)).map(agent_label).collect();
    if names.is_empty() {
        return None;
    }
    let see = if m.agent == "codex" { "（PowerShell 里后面加 | Out-String 才看得到输出）" } else { "" };
    Some(format!(
        "JayOS 信箱：这台电脑上的 AI 会话可以互相写信，你的名字是 {me}，现在能联系到 {}。用户让你去找别的 AI 或别的会话时（也可能说成用 JayOS、刘海、灵动岛或“我的插件”去找），用 `{exe} mail send --from '{me}' --to <名字> \"<内容>\"` 寄信，--to 可以只写 AI 的名称（寄给还开着的、最近活动的那个会话），也可以写会话标题；`{exe} mail members` 看名单{see}。回信会在你说完一轮后交给你，不用等。用户没提就不用管信箱。",
        names.join("、"),
        me = m.name,
        exe = program_for(&m.agent)
    ))
}

pub fn reminder(cfg: &Config, m: &Member, event: &str) -> Option<String> {
    if !matches!(event, "UserPromptSubmit" | "SessionStart") {
        return None;
    }
    let mut parts = Vec::new();
    if !m.told || event == "SessionStart" {
        parts.extend(intro(cfg, m));
    }
    let n = queued(cfg, m).len();
    if n > 0 {
        parts.push(format!("提示：信箱里有 {n} 封给你的信在排队（{}），这一轮结束后会一起交给你。", cfg.inbox_dir(m).display()));
    }
    (!parts.is_empty()).then(|| json!({ "hookSpecificOutput": { "hookEventName": event, "additionalContext": parts.join("\n") } }).to_string())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fate {
    #[default]
    Queued,
    Paused,
    Delivered,
    Replied,
    Expired,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Side {
    pub agent: String,
    pub name: String,
    pub title: String,
}

impl Side {
    pub fn ai(&self) -> &str {
        match self.agent.as_str() {
            "claude" => "Claude",
            "codex" => "Codex",
            "deepseek" => "DeepSeek",
            _ => &self.name,
        }
    }

    pub fn label(&self, all: &[Sent]) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        let several = all.iter().flat_map(|l| [&l.from, &l.to]).any(|s| s.agent == self.agent && s.name != self.name);
        match session_part(&self.agent, &self.name) {
            Some(s) if several && !s.is_empty() => format!("{} ({s})", self.ai()),
            _ => self.ai().to_string(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sent {
    pub from: Side,
    pub to: Side,
    pub name: String,
    pub path: PathBuf,
    pub ts: i64,
    pub summary: String,
    pub first: String,
    pub fate: Fate,
    pub open: bool,
    pub listening: bool,
    pub handed: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    pub queued: usize,
    pub paused: usize,
    pub letters: Vec<Sent>,
}

pub fn timeline(cfg: &Config) -> Timeline {
    let (all, prompts) = (entries(cfg), read_prompts(cfg));
    let ears = listening_sessions();
    let mut tl = Timeline::default();
    let mut out = Vec::new();
    let mut add = |e: Entry, m: &Member, fate: Fate, open: bool, handed: Option<i64>| {
        let title = cfg.member_named(&e.from).map(|m| m.title.clone()).unwrap_or_default();
        out.push((
            Reverse(e.letter.modified),
            Sent {
                from: Side { agent: agent_behind(cfg, &e.from).into(), name: e.from, title },
                to: Side { agent: m.agent.clone(), name: m.name.clone(), title: m.title.clone() },
                name: e.letter.name,
                path: e.letter.path,
                ts: e.ts as i64,
                summary: e.head.summary,
                first: e.head.first,
                fate,
                open,
                listening: ears.contains(&m.session),
                handed,
            },
        ));
    };
    for (i, m) in cfg.members.iter().enumerate() {
        let log = log_of(cfg, m);
        let q = queued(cfg, m);
        tl.queued += q.len();
        for e in all.iter().filter(|e| e.owner == i) {
            let at = log.delivered.iter().position(|n| *n == e.letter.name).and_then(|p| log.at.get(p));
            let handed = at.and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok()).map(|t| t.timestamp());
            let waits = q.iter().any(|x| x.name == e.letter.name);
            let fate = if waits && hops(cfg, &prompts, &all, e) > MAX_HOPS {
                tl.paused += 1;
                Fate::Paused
            } else if all.iter().any(|r| r.answers(e)) {
                Fate::Replied
            } else if waits {
                Fate::Queued
            } else {
                Fate::Delivered
            };
            add(e.clone(), m, fate, tidy::wants_answer(cfg, &all, e), handed);
        }
        for l in letters(&cfg.inbox_dir(m).join(EXPIRED_DIR)) {
            add(entry_of(m, i, l), m, Fate::Expired, false, None);
        }
    }
    out.sort_by_key(|x| x.0);
    tl.letters = out.into_iter().map(|x| x.1).take(200).collect();
    tl
}
