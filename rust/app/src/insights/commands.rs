use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::events::{Event, Kind};

pub const SAME_EVENT_GAP: Duration = Duration::from_secs(15 * 60);
pub const MAX_PER_HOUR: usize = 6;

const TEMPLATE: &str = "\
# JayOS AI Usage: commands to run on quota events.
# Write a command after the '=' of an event; an empty line runs nothing.
# Commands run hidden through cmd.exe, at most once per event every 15 minutes
# and 6 times an hour in all, only while \"Run commands on quota events\" is on.
# Variables: JAYOS_EVENT (low | out | reset | fail), JAYOS_PROVIDER (claude,
# codex, ...), JAYOS_WINDOW (5h, Week, ...), JAYOS_PERCENT (used), JAYOS_RESETS_AT.
# low: a window passed 80 % used. out: it reached 100 %. reset: it started over.
# fail: reading a provider started failing.
# Example:  low = powershell -NoProfile -File \"%USERPROFILE%\\notify.ps1\"
low =
out =
reset =
fail =
";

pub fn path() -> PathBuf {
    jayos_core::paths::app_data().join("quota-commands.txt")
}

pub fn ensure_file() -> PathBuf {
    let p = path();
    if !p.is_file() {
        let _ = std::fs::write(&p, TEMPLATE.replace('\n', "\r\n"));
    }
    p
}

pub fn parse(text: &str) -> HashMap<Kind, String> {
    let command = |line: &str| {
        let (k, v) = line.split_once('=')?;
        let kind = Kind::ALL.into_iter().find(|x| x.key().eq_ignore_ascii_case(k.trim()))?;
        Some((kind, v.trim().to_string())).filter(|c| !c.1.is_empty())
    };
    text.lines().filter_map(command).collect()
}

pub fn configured() -> usize {
    std::fs::read_to_string(path()).map(|t| parse(&t).len()).unwrap_or(0)
}

#[derive(Default)]
pub struct Limiter {
    last: HashMap<(Kind, jayos_core::model::ProviderId, String), Instant>,
    recent: Vec<Instant>,
}

impl Limiter {
    pub fn allow(&mut self, e: &Event, now: Instant) -> bool {
        self.recent.retain(|t| now.duration_since(*t) < Duration::from_secs(3600));
        let key = (e.kind, e.provider, e.window.clone());
        if self.last.get(&key).is_some_and(|t| now.duration_since(*t) < SAME_EVENT_GAP) || self.recent.len() >= MAX_PER_HOUR {
            return false;
        }
        self.last.insert(key, now);
        self.recent.push(now);
        true
    }
}

pub fn env(e: &Event) -> [(&'static str, String); 5] {
    [
        ("JAYOS_EVENT", e.kind.key().to_string()),
        ("JAYOS_PROVIDER", crate::ui::settings::key(e.provider).to_string()),
        ("JAYOS_WINDOW", e.window.clone()),
        ("JAYOS_PERCENT", format!("{:.0}", e.pct)),
        ("JAYOS_RESETS_AT", e.resets_at.map(|t| t.to_rfc3339()).unwrap_or_default()),
    ]
}

pub fn run(e: &Event) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(text) = std::fs::read_to_string(path()) else { return };
    let Some(cmd) = parse(&text).remove(&e.kind) else { return };
    let mut c = Command::new("cmd.exe");
    c.raw_arg(format!("/d /s /c \"{cmd}\"")).creation_flags(CREATE_NO_WINDOW);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let _ = c.envs(env(e)).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use jayos_core::model::ProviderId;

    fn ev(kind: Kind, p: ProviderId, w: &str) -> Event {
        Event { kind, provider: p, window: w.into(), pct: 81.4, resets_at: None }
    }

    #[test]
    fn template_runs_nothing_and_lines_parse() {
        assert!(parse(TEMPLATE).is_empty(), "the template has no commands");
        let m = parse("# x\r\nLOW = notify.cmd low\r\nout=\r\n reset = echo a=b \r\nbogus = x\r\n");
        assert_eq!(m.len(), 2);
        assert_eq!(m[&Kind::Low], "notify.cmd low");
        assert_eq!(m[&Kind::Reset], "echo a=b");
    }

    #[test]
    fn rate_limited_per_event_and_per_hour() {
        let mut l = Limiter::default();
        let t0 = Instant::now();
        let e = ev(Kind::Low, ProviderId::Claude, "5h");
        assert!(l.allow(&e, t0));
        assert!(!l.allow(&e, t0 + Duration::from_secs(60)), "same event again too soon");
        assert!(l.allow(&e, t0 + SAME_EVENT_GAP));
        for (i, p) in [ProviderId::Codex, ProviderId::Cursor, ProviderId::Grok, ProviderId::Antigravity].iter().enumerate() {
            assert!(l.allow(&ev(Kind::Out, *p, "Week"), t0 + Duration::from_secs(1000 + i as u64)));
        }
        assert!(!l.allow(&ev(Kind::Out, ProviderId::Antigravity, "Week"), t0 + Duration::from_secs(1100)), "6 an hour");
        assert!(l.allow(&ev(Kind::Out, ProviderId::Antigravity, "Week"), t0 + Duration::from_secs(3601)));
        let vars = env(&e);
        assert_eq!(vars[0], ("JAYOS_EVENT", "low".to_string()));
        assert_eq!(vars[1].1, "claude");
        assert_eq!(vars[3].1, "81");
    }
}
