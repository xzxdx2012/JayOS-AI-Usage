use std::path::{Path, PathBuf};

use jayos_core::files::read_json;
use jayos_core::model::AgentKind;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::*;

fn yes() -> bool {
    true
}

const AGENTS: [(&str, &str, &[&str]); 3] = [
    ("claude", "Claude", &["claude", "claude code"]),
    ("codex", "GPT", &["codex", "gpt", "chatgpt"]),
    ("deepseek", "DeepSeek", &["deepseek", "deepseek harness", "dsh"]),
];

pub fn agent_label(agent: &str) -> &'static str {
    AgentKind::from_key(agent).unwrap_or(AgentKind::Codex).display_name()
}

pub fn agent_tag(agent: &str) -> &'static str {
    AGENTS.iter().find(|a| a.0 == agent).unwrap_or(&AGENTS[1]).1
}

pub(super) fn session_part(agent: &str, name: &str) -> Option<String> {
    let tag = format!("-{}", agent_tag(agent));
    name.rfind(&tag).map(|i| format!("{} {}", &name[..i], name[i + tag.len()..].trim_start_matches('-')).trim().to_string())
}

fn agent_called(name: &str) -> Option<&'static str> {
    let name = name.trim().to_ascii_lowercase();
    AGENTS.iter().find(|a| a.2.contains(&name.as_str())).map(|a| a.0)
}

pub(super) fn agent_behind(cfg: &Config, name: &str) -> &'static str {
    let kind = |m: &Member| AGENTS.iter().find(|a| a.0 == m.agent).map(|a| a.0);
    cfg.member_named(name).and_then(kind).or_else(|| name.rsplit('-').take(2).find_map(agent_called)).unwrap_or_default()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Member {
    pub name: String,
    pub agent: String,
    pub session: String,
    pub inbox: String,
    #[serde(default = "yes")]
    pub on: bool,
    pub log: String,
    pub read_logs: Vec<String>,
    pub peer: String,
    pub pid: u32,
    pub last_seen: String,
    pub auto: bool,
    pub told: bool,
    pub title: String,
}

impl Member {
    pub fn new(name: &str, agent: &str, session: &str) -> Member {
        Member { name: name.into(), agent: agent.into(), session: session.into(), inbox: name.into(), on: true, ..Default::default() }
    }

    fn seen(&self) -> i64 {
        chrono::DateTime::parse_from_rfc3339(&self.last_seen).map(|t| t.timestamp()).unwrap_or(0)
    }

    pub fn shown(&self) -> String {
        if self.title.is_empty() { session_part(&self.agent, &self.name).unwrap_or_else(|| self.name.clone()) } else { self.title.clone() }
    }

    pub fn inbox_name(&self) -> &str {
        if self.inbox.is_empty() { &self.name } else { &self.inbox }
    }

    pub(crate) fn rename(&mut self, name: &str) {
        self.inbox = self.inbox_name().to_string();
        self.name = name.to_string();
        self.told = false;
    }

    pub(super) fn log_file(&self) -> String {
        if self.log.is_empty() { format!("{}/{MEMBER_LOG}", self.inbox_name()) } else { self.log.clone() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub dir: PathBuf,
    pub members: Vec<Member>,
    pub idle_wait_secs: u64,
    pub keep_days: u32,
    pub inbox: String,
    pub outbox: String,
    pub sessions: Vec<String>,
    pub inbox_from: String,
    pub outbox_from: String,
    pub claude_sessions: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            dir: PathBuf::new(),
            members: Vec::new(),
            idle_wait_secs: FOREVER,
            keep_days: 30,
            inbox: "给GPT".into(),
            outbox: "给Claude".into(),
            sessions: Vec::new(),
            inbox_from: "Claude".into(),
            outbox_from: "GPT".into(),
            claude_sessions: Vec::new(),
        }
    }
}

pub fn trace(event: &str, session: &str) {
    let v = json!({ "at": chrono::Local::now().to_rfc3339(), "event": event, "session": session });
    note(&jayos_core::paths::app_data().join("mailbox-last.json"), &v);
}

pub fn config_path() -> PathBuf {
    jayos_core::paths::app_data().join("mailbox.json")
}

impl Config {
    pub fn load() -> Option<Config> {
        Self::load_from(&config_path())
    }

    pub fn load_from(path: &Path) -> Option<Config> {
        read_json::<Config>(path).map(Config::normalized)
    }

    pub(crate) fn open(path: &Path) -> Option<Config> {
        Self::load_from(path).filter(Config::ready)
    }

    pub(crate) fn ready(&self) -> bool {
        self.enabled && self.dir.is_dir()
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        save_json(path, self)
    }

    pub fn update(path: &Path, f: impl FnOnce(&mut Config)) -> Option<Config> {
        with_lock(path, || {
            let saved = read_json::<Config>(path)?;
            let mut c = saved.clone().normalized();
            f(&mut c);
            if c != saved {
                c.save_to(path).ok()?;
            }
            crate::mail::write_roster(&c);
            Some(c)
        })
    }

    pub fn normalized(mut self) -> Config {
        let claude_logs = vec![PEER_READ_LOG.to_string()];
        let legacy = [
            (self.sessions.clone(), "codex", self.outbox_from.clone(), self.inbox.clone(), self.inbox_from.clone(), READ_LOG, Vec::new()),
            (self.claude_sessions.clone(), "claude", self.inbox_from.clone(), self.outbox.clone(), self.outbox_from.clone(), CLAUDE_LOG, claude_logs),
        ];
        for (sessions, agent, name, folder, peer, log, read_logs) in legacy {
            for (n, s) in sessions.iter().enumerate() {
                if s.is_empty() || self.member_of(s).is_some() {
                    continue;
                }
                let mut m = Member::new(&unique_name(&self.members, s, &name), agent, s);
                if n == 0 && !self.members.iter().any(|x| x.inbox_name() == folder) {
                    m = Member { inbox: folder.clone(), log: log.into(), read_logs: read_logs.clone(), peer: peer.clone(), ..m };
                }
                self.members.push(m);
            }
        }
        for i in 1..self.members.len() {
            let m = &self.members[i];
            if self.members[..i].iter().any(|x| x.inbox_name().eq_ignore_ascii_case(m.inbox_name())) {
                self.members[i].inbox = unique_name(&self.members, &m.session, &m.name);
                self.members[i].log = String::new();
            }
        }
        self
    }

    pub fn member_of(&self, session: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.session == session && !session.is_empty())
    }

    pub(crate) fn member_mut(&mut self, session: &str) -> Option<&mut Member> {
        self.members.iter_mut().find(|m| m.session == session)
    }

    pub fn member_named(&self, name: &str) -> Option<&Member> {
        let n = name.trim();
        self.members.iter().filter(|m| m.name.eq_ignore_ascii_case(n)).min_by_key(|m| m.name != n)
    }

    pub fn recipient(&self, name: &str, sender: &str) -> Option<&Member> {
        self.member_named(name).or_else(|| {
            let agent = agent_called(name);
            let listening = listening_sessions();
            let open = |m: &Member| listening.contains(&m.session) || alive(m.pid);
            let meant = |m: &&Member| m.name != sender && agent.map_or(m.title.eq_ignore_ascii_case(name.trim()) && !m.title.is_empty(), |a| m.agent == a && m.on);
            self.members.iter().filter(meant).max_by_key(|m| (m.on, open(m), m.seen()))
        })
    }

    pub fn alike(&self, i: usize) -> Vec<&Member> {
        let Some(one) = self.members.get(i) else { return Vec::new() };
        self.members.iter().filter(|m| m.agent == one.agent && m.shown() == one.shown()).collect()
    }

    pub fn applies(&self, session: &str) -> bool {
        self.ready() && self.member_of(session).is_some_and(|m| m.on)
    }

    pub fn inbox_dir(&self, m: &Member) -> PathBuf {
        self.dir.join(m.inbox_name())
    }

    pub fn visible_members(&self, now: chrono::DateTime<chrono::Utc>) -> Vec<(usize, &Member)> {
        self.members.iter().enumerate().filter(|(_, m)| seen_within(&m.last_seen, now, STALE_SECS) || !queued(self, m).is_empty()).collect()
    }
}

pub const STALE_SECS: i64 = 3 * 86400;

impl Config {
    pub(super) fn waits_for(&self, m: &Member) -> bool {
        self.idle_wait_secs == FOREVER || self.idle_wait_secs > 0 && seen_within(&m.last_seen, chrono::Utc::now(), self.idle_wait_secs as i64)
    }
}

pub fn seen_within(stamp: &str, now: chrono::DateTime<chrono::Utc>, secs: i64) -> bool {
    chrono::DateTime::parse_from_rfc3339(stamp).is_ok_and(|t| (now - t.with_timezone(&chrono::Utc)).num_seconds() <= secs)
}

pub fn whoami<'a>(cfg: &'a Config, chain: &[u32], hint: &[String]) -> Option<&'a Member> {
    chain.iter().filter(|p| **p != 0).find_map(|p| cfg.members.iter().filter(|m| m.pid == *p).max_by_key(|m| (hint.contains(&m.session), m.seen())))
}

pub fn is_shell(name: &str) -> bool {
    const SHELLS: [&str; 6] = ["powershell", "pwsh", "cmd", "conhost", "bash", "sh"];
    let n = name.to_ascii_lowercase();
    SHELLS.contains(&n.strip_suffix(".exe").unwrap_or(&n))
}

pub fn agent_pid(chain: &[(u32, String)]) -> u32 {
    chain.iter().find(|(_, n)| !is_shell(n)).map(|(p, _)| *p).unwrap_or(0)
}

pub fn unique_name(members: &[Member], session: &str, base: &str) -> String {
    let taken = |n: &str| members.iter().any(|m| m.session != session && (m.name.eq_ignore_ascii_case(n) || m.inbox_name().eq_ignore_ascii_case(n)));
    let numbered = (2..).map(|i| format!("{base}-{i}"));
    std::iter::once(base.to_string()).chain(numbered).find(|n| !taken(n)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mailbox::tests::{cfg, tmp};

    #[test]
    fn migration_maps_legacy_folders_and_logs() {
        let d = tmp("migrate");
        let mut c = cfg(&d);
        c.claude_sessions = vec!["cl1".into()];
        c.inbox_from = "游戏".into();
        let c = c.normalized();
        assert_eq!(c.members.len(), 2);
        let (g, y) = (c.member_of("s1").unwrap(), c.member_of("cl1").unwrap());
        assert_eq!((g.name.as_str(), g.inbox_name(), g.log.as_str()), ("GPT", "给GPT", READ_LOG));
        assert_eq!((y.name.as_str(), y.inbox_name(), y.log.as_str()), ("游戏", "给Claude", CLAUDE_LOG));
        assert_eq!(y.read_logs, vec![PEER_READ_LOG]);
        assert_eq!(c.clone().normalized(), c, "idempotent");
    }

    #[test]
    fn a_session_is_waited_for_as_long_as_the_setting_says() {
        let seen = |secs: i64| Member { last_seen: (chrono::Utc::now() - chrono::Duration::seconds(secs)).to_rfc3339(), ..Member::default() };
        let waits = |idle_wait_secs, m: &Member| Config { idle_wait_secs, ..Config::default() }.waits_for(m);
        assert!(waits(600, &seen(60)) && !waits(600, &seen(700)) && !waits(0, &seen(0)));
        assert!(waits(FOREVER, &seen(90_000)) && waits(FOREVER, &Member::default()));
    }
}
