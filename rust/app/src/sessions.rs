use std::time::{Duration, Instant};

use jayos_core::model::{AgentKind, HookRequest, HookRequestKind};
use jayos_hooks::protocol::{NoticeKind, Origin, RequestExtra};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionPhase {
    Working,
    Waiting,
    Done,
    Idle,
}

#[derive(Clone, Debug)]
pub struct SessionInfo {
    pub key: String,
    pub agent: AgentKind,
    pub cwd: String,
    pub phase: SessionPhase,
    pub since: Instant,
    pub seen: Instant,
    pub chain: Vec<u32>,
    pub app_session: String,
}

pub const DONE_FOR: Duration = Duration::from_secs(10 * 60);
pub const QUIET_FOR: Duration = Duration::from_secs(30 * 60);
pub const MAX_SESSIONS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Signal {
    Start,
    Prompt,
    Work,
    Alive,
    Wait,
    Answered,
    Done,
    Idle,
    End,
}

pub fn apply(list: &mut Vec<SessionInfo>, r: &HookRequest, x: &RequestExtra, signal: Signal, now: Instant) -> bool {
    use SessionPhase::*;
    if r.session.is_empty() {
        return false;
    }
    let key = key_of(r, x);
    let known = list.iter().position(|s| s.key == key);
    if signal == Signal::End {
        return known.map(|i| list.remove(i)).is_some();
    }
    let quiet = matches!(signal, Signal::Answered | Signal::Alive);
    if known.is_none() {
        if quiet {
            return false;
        }
        list.push(SessionInfo { key, agent: r.agent, cwd: String::new(), phase: Idle, since: now, seen: now, chain: Vec::new(), app_session: String::new() });
    }
    let at = known.unwrap_or(list.len() - 1);
    let s = &mut list[at];
    s.seen = now;
    if signal != Signal::Answered && !r.cwd.is_empty() {
        s.cwd.clone_from(&r.cwd);
    }
    if signal != Signal::Answered && !x.chain.is_empty() {
        s.chain.clone_from(&x.chain);
        s.app_session.clone_from(&x.app_session);
    }
    let phase = match (signal, s.phase) {
        (Signal::Start, Working) | (Signal::Prompt, _) | (Signal::Answered, Waiting) => Working,
        (Signal::Work, was) if was != Waiting => Working,
        (Signal::Wait, _) => Waiting,
        (Signal::Done, _) => Done,
        (Signal::Start | Signal::Idle, _) => Idle,
        (_, was) => was,
    };
    let changed = phase != s.phase;
    if changed {
        s.phase = phase;
        s.since = now;
    }
    while list.len() > MAX_SESSIONS
        && let Some((i, _)) = list.iter().enumerate().filter(|(_, s)| s.phase != Waiting).min_by_key(|(_, s)| s.seen)
    {
        list.remove(i);
    }
    changed || known.is_none()
}

pub fn expire(list: &mut Vec<SessionInfo>, now: Instant, keep: &[String]) -> bool {
    let before = list.len();
    list.retain(|s| keep.contains(&s.key) || now.saturating_duration_since(s.seen) < QUIET_FOR);
    let mut changed = list.len() != before;
    for s in list.iter_mut().filter(|s| s.phase == SessionPhase::Done && now.saturating_duration_since(s.since) >= DONE_FOR) {
        s.phase = SessionPhase::Idle;
        s.since = now;
        changed = true;
    }
    changed
}

pub fn key_of(r: &HookRequest, x: &RequestExtra) -> String {
    let agent = if x.origin == Some(Origin::DeepSeek) {
        "deepseek"
    } else if r.agent == AgentKind::Other && !x.tool_id.is_empty() {
        x.tool_id.as_str()
    } else {
        r.agent.key()
    };
    format!("{agent}|{}", r.session)
}

pub fn signal_of(kind: &HookRequestKind, notice: Option<NoticeKind>) -> Option<Signal> {
    Some(match kind {
        HookRequestKind::Permission { .. } => Signal::Wait,
        HookRequestKind::Stop { .. } if matches!(notice, Some(NoticeKind::Ask | NoticeKind::Failed)) => Signal::Wait,
        HookRequestKind::Stop { .. } => Signal::Done,
        HookRequestKind::Notice { .. } => match notice? {
            NoticeKind::Idle => Signal::Idle,
            NoticeKind::Done => Signal::Done,
            _ => Signal::Wait,
        },
        HookRequestKind::Activity { event, text } => match event.as_str() {
            "SessionStart" | "report:started" => Signal::Start,
            "UserPromptSubmit" => Signal::Prompt,
            "report:working" if !text.is_empty() => Signal::Prompt,
            "report:working" | "PreToolUse" | "PostToolUse" | "PostToolUseFailure" | "SubagentStart" => Signal::Work,
            "SubagentStop" => Signal::Alive,
            "SessionEnd" | "report:ended" => Signal::End,
            "Stop" | "report:idle" => Signal::Idle,
            "report:waiting" => Signal::Wait,
            "report:done" => Signal::Done,
            _ => return None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(agent: AgentKind, session: &str, kind: HookRequestKind) -> HookRequest {
        HookRequest { id: String::new(), agent, session: session.into(), cwd: String::new(), kind }
    }

    fn event(name: &str, text: &str) -> HookRequestKind {
        HookRequestKind::Activity { event: name.into(), text: text.into() }
    }

    fn send(list: &mut Vec<SessionInfo>, agent: AgentKind, session: &str, signal: Signal, now: Instant) -> bool {
        apply(list, &req(agent, session, event("", "")), &RequestExtra::default(), signal, now)
    }

    #[test]
    fn a_turn_from_prompt_to_idle() {
        let mut l = Vec::new();
        let t0 = Instant::now();
        let start = HookRequest { cwd: r"C:\p".into(), ..req(AgentKind::Claude, "s1", event("", "")) };
        assert!(apply(&mut l, &start, &RequestExtra { chain: vec![1, 2], app_session: "a".into(), ..Default::default() }, Signal::Start, t0));
        assert_eq!(l[0].phase, SessionPhase::Idle);
        let (t1, t2) = (t0 + Duration::from_secs(5), t0 + Duration::from_secs(60));
        for (signal, now, changes, phase, since, why) in [
            (Signal::Prompt, t0, true, SessionPhase::Working, t0, ""),
            (Signal::Work, t1, false, SessionPhase::Working, t0, "since = when the phase began"),
            (Signal::Wait, t1, true, SessionPhase::Waiting, t1, ""),
            (Signal::Work, t1, false, SessionPhase::Waiting, t1, "a parallel tool does not hide the wait"),
            (Signal::Answered, t1, true, SessionPhase::Working, t1, ""),
            (Signal::Alive, t1, false, SessionPhase::Working, t1, ""),
            (Signal::Start, t1, false, SessionPhase::Working, t1, "compacting does not end the turn"),
            (Signal::Done, t2, true, SessionPhase::Done, t2, ""),
        ] {
            assert_eq!(send(&mut l, AgentKind::Claude, "s1", signal, now), changes, "{signal:?} {why}");
            assert_eq!((l[0].phase, l[0].since), (phase, since), "{signal:?} {why}");
        }
        assert_eq!((l[0].cwd.as_str(), l[0].chain.as_slice(), l[0].app_session.as_str()), (r"C:\p", [1, 2].as_slice(), "a"), "kept from the start");
        assert!(!expire(&mut l, t2 + Duration::from_secs(60), &[]));
        assert!(expire(&mut l, t2 + DONE_FOR, &[]));
        assert_eq!(l[0].phase, SessionPhase::Idle);
        assert!(expire(&mut l, t2 + QUIET_FOR, &[]) && l.is_empty(), "quiet for 30 min: dropped");
    }

    #[test]
    fn sessions_with_a_waiting_card_never_expire_and_end_removes() {
        let mut l = Vec::new();
        let t0 = Instant::now();
        for (id, signal) in [("a", Signal::Wait), ("b", Signal::Prompt), ("c", Signal::Wait)] {
            send(&mut l, AgentKind::Codex, id, signal, t0);
        }
        expire(&mut l, t0 + QUIET_FOR * 2, &["codex|a".to_string()]);
        assert_eq!(l.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(), ["codex|a"], "c waited in its terminal, long ago");
        assert!(send(&mut l, AgentKind::Codex, "a", Signal::End, t0));
        assert!(!send(&mut l, AgentKind::Codex, "z", Signal::Answered, t0));
        assert!(!send(&mut l, AgentKind::Codex, "", Signal::Prompt, t0));
        assert!(l.is_empty());
    }

    #[test]
    fn requests_map_to_signals_and_keys() {
        use HookRequestKind as K;
        use NoticeKind as N;
        let perm = K::Permission { tool: "Bash".into(), detail: String::new(), can_always_allow: false };
        let stop = || K::Stop { last_message: String::new() };
        let n = K::Notice { message: String::new() };
        for (kind, notice, signal) in [
            (event("UserPromptSubmit", "hi"), None, Some(Signal::Prompt)),
            (event("PostToolUseFailure", "Bash"), None, Some(Signal::Work)),
            (event("SessionEnd", "exit"), None, Some(Signal::End)),
            (event("Stop", ""), None, Some(Signal::Idle)),
            (event("report:working", ""), None, Some(Signal::Work)),
            (event("report:waiting", ""), None, Some(Signal::Wait)),
            (event("Nope", ""), None, None),
            (perm, None, Some(Signal::Wait)),
            (stop(), Some(N::Done), Some(Signal::Done)),
            (stop(), Some(N::Ask), Some(Signal::Wait)),
            (stop(), Some(N::Failed), Some(Signal::Wait)),
            (n.clone(), Some(N::Idle), Some(Signal::Idle)),
            (n.clone(), Some(N::Permission), Some(Signal::Wait)),
        ] {
            assert_eq!(signal_of(&kind, notice), signal, "{kind:?} {notice:?}");
        }
        let named = RequestExtra { tool_id: "qoder".into(), ..Default::default() };
        let harness = RequestExtra { origin: Some(Origin::DeepSeek), ..named.clone() };
        for (agent, x, key) in [(AgentKind::Other, &named, "qoder|s"), (AgentKind::DeepSeek, &named, "deepseek|s"), (AgentKind::Claude, &harness, "deepseek|s")] {
            assert_eq!(key_of(&req(agent, "s", n.clone()), x), key);
        }
    }

    #[test]
    fn the_list_is_limited() {
        let mut l = Vec::new();
        let now = Instant::now();
        send(&mut l, AgentKind::Claude, "wait", Signal::Wait, now);
        for i in 0..(MAX_SESSIONS + 5) {
            send(&mut l, AgentKind::Claude, &format!("n{i}"), Signal::Start, now + Duration::from_secs(i as u64 + 1));
        }
        assert_eq!(l.len(), MAX_SESSIONS);
        assert!(l.iter().any(|s| s.key == format!("claude|n{}", MAX_SESSIONS + 4)), "the newest stays");
        assert_eq!(l[0].key, "claude|wait", "and so does the one that waits");
    }
}
