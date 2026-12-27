use std::time::{Duration, Instant};

use jayos_core::model::{AgentKind, ProviderId};

use super::agents::provider_of;
use crate::sessions::{SessionInfo, SessionPhase};

pub const DONE_SHOW: Duration = Duration::from_secs(60);
pub const SHAKE: Duration = Duration::from_millis(450);

#[derive(Clone, Debug, PartialEq)]
struct Icon {
    key: String,
    agent: AgentKind,
    phase: SessionPhase,
}

fn need(p: SessionPhase) -> u8 {
    match p {
        SessionPhase::Waiting => 2,
        SessionPhase::Working => 1,
        _ => 0,
    }
}

fn icons(list: &[SessionInfo], now: Instant) -> Vec<Icon> {
    let mut v: Vec<&SessionInfo> = list
        .iter()
        .filter(|s| match s.phase {
            SessionPhase::Working | SessionPhase::Waiting => true,
            SessionPhase::Done => now.saturating_duration_since(s.since) < DONE_SHOW,
            SessionPhase::Idle => false,
        })
        .collect();
    v.sort_by_key(|s| s.since);
    v.into_iter().map(|s| Icon { key: s.key.clone(), agent: s.agent, phase: s.phase }).collect()
}

pub fn next_expiry(list: &[SessionInfo], now: Instant) -> Option<Duration> {
    list.iter()
        .filter(|s| s.phase == SessionPhase::Done)
        .filter_map(|s| DONE_SHOW.checked_sub(now.saturating_duration_since(s.since)))
        .filter(|d| !d.is_zero())
        .min()
}

fn shake_dx(t: Duration) -> f32 {
    if t >= SHAKE {
        return 0.0;
    }
    let k = t.as_secs_f32() / SHAKE.as_secs_f32();
    (k * std::f32::consts::PI * 6.0).sin() * 2.5 * (1.0 - k)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProviderState {
    pub phase: SessionPhase,
    pub count: usize,
    pub key: String,
}

#[derive(Default)]
pub struct Strip {
    icons: Vec<Icon>,
    pub shaking: Vec<(String, Instant)>,
}

impl Strip {
    pub fn sync(&mut self, list: &[SessionInfo], now: Instant) -> bool {
        let next = icons(list, now);
        if next == self.icons {
            return false;
        }
        for n in next.iter().filter(|n| n.phase == SessionPhase::Waiting) {
            if !self.icons.iter().any(|p| p.key == n.key && p.phase == n.phase) {
                self.shaking.push((n.key.clone(), now));
            }
        }
        self.icons = next;
        true
    }

    pub fn shaking_now(&mut self, now: Instant) -> bool {
        self.shaking.retain(|(_, t)| now.saturating_duration_since(*t) < SHAKE);
        !self.shaking.is_empty()
    }

    pub fn dx(&self, key: &str, now: Instant) -> f32 {
        self.shaking.iter().find(|(k, _)| k == key).map_or(0.0, |(_, t)| shake_dx(now.saturating_duration_since(*t)))
    }

    pub fn of(&self, id: ProviderId) -> Option<ProviderState> {
        let mine = || self.icons.iter().rev().filter(|i| i.agent != AgentKind::Other && provider_of(i.agent) == id);
        let top = mine().max_by_key(|i| need(i.phase))?;
        Some(ProviderState { phase: top.phase, count: mine().count(), key: top.key.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(key: &str, phase: SessionPhase, age: u64, now: Instant) -> SessionInfo {
        SessionInfo {
            key: key.into(),
            agent: AgentKind::Claude,
            cwd: String::new(),
            phase,
            since: now.checked_sub(Duration::from_secs(age)).unwrap_or(now),
            seen: now,
            chain: Vec::new(),
            app_session: String::new(),
        }
    }

    #[test]
    fn oldest_first_and_idle_hidden() {
        let now = Instant::now() + Duration::from_secs(1000);
        let list = vec![
            s("w", SessionPhase::Waiting, 5, now),
            s("a", SessionPhase::Working, 50, now),
            s("d", SessionPhase::Done, 10, now),
            s("i", SessionPhase::Idle, 1, now),
            s("b", SessionPhase::Working, 20, now),
        ];
        let keys: Vec<_> = icons(&list, now).into_iter().map(|i| i.key).collect();
        assert_eq!(keys, ["a", "b", "d", "w"]);
    }

    #[test]
    fn done_fades_after_a_minute() {
        let now = Instant::now() + Duration::from_secs(1000);
        let list = vec![s("d", SessionPhase::Done, 61, now), s("e", SessionPhase::Done, 30, now)];
        assert_eq!(icons(&list, now).len(), 1);
        let left = next_expiry(&list, now).unwrap();
        assert!(left > Duration::from_secs(29) && left <= Duration::from_secs(30));
    }

    #[test]
    fn many_sessions_of_one_ai_hide_no_other() {
        let now = Instant::now() + Duration::from_secs(1000);
        let mut list: Vec<_> = (0..7).map(|i| s(&format!("w{i}"), SessionPhase::Working, 10 + i, now)).collect();
        list.push(SessionInfo { agent: AgentKind::Codex, ..s("old", SessionPhase::Working, 900, now) });
        let mut st = Strip::default();
        st.sync(&list, now);
        assert_eq!(st.of(ProviderId::Claude).unwrap().count, 7);
        assert_eq!(st.of(ProviderId::Codex).unwrap().key, "old");
        assert_eq!(st.of(ProviderId::Grok), None);
    }

    #[test]
    fn shakes_once_when_waiting_starts() {
        let now = Instant::now() + Duration::from_secs(1000);
        let mut st = Strip::default();
        assert!(st.sync(&[s("x", SessionPhase::Working, 1, now)], now));
        assert!(st.shaking.is_empty());
        assert!(st.sync(&[s("x", SessionPhase::Waiting, 0, now)], now));
        assert_eq!(st.shaking.len(), 1);
        assert!(!st.sync(&[s("x", SessionPhase::Waiting, 0, now)], now), "no change, no redraw");
        assert!(st.dx("x", now + Duration::from_millis(40)).abs() > 0.0);
        assert!(!st.shaking_now(now + SHAKE));
    }

    #[test]
    fn provider_shows_the_phase_that_needs_you() {
        let now = Instant::now() + Duration::from_secs(1000);
        let codex = |key: &str, phase: SessionPhase, age: u64| SessionInfo { agent: AgentKind::Codex, ..s(key, phase, age, now) };
        let list = vec![
            s("w", SessionPhase::Waiting, 5, now),
            s("cd", SessionPhase::Done, 10, now),
            codex("x1", SessionPhase::Working, 20),
            codex("x2", SessionPhase::Working, 40),
            codex("x3", SessionPhase::Done, 10),
        ];
        let mut st = Strip::default();
        st.sync(&list, now);
        let c = st.of(ProviderId::Claude).unwrap();
        assert_eq!((c.phase, c.count, c.key.as_str()), (SessionPhase::Waiting, 2, "w"));
        let x = st.of(ProviderId::Codex).unwrap();
        assert_eq!((x.phase, x.count, x.key.as_str()), (SessionPhase::Working, 3, "x2"));
    }
}
