use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use jayos_hooks::protocol::NoticeKind;

use crate::state::PendingRequest;

pub const TERMINAL_DEDUPE: Duration = Duration::from_secs(20);
pub const DONE_FRESH: Duration = Duration::from_secs(60);
pub const ASK_FRESH: Duration = Duration::from_secs(30 * 60);
pub const HOVER_GRACE: Duration = Duration::from_secs(2);
pub const COPY_CLOSE: Duration = Duration::from_secs(4);
pub const EXCERPT_MAX: usize = 700;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoticePrefs {
    pub ai_requests: bool,
    pub notify_done: bool,
    pub notify_attention: bool,
}

pub fn is_notice(r: &PendingRequest) -> bool {
    !r.waits
}

pub fn notice_kind(r: &PendingRequest) -> NoticeKind {
    r.extra.notice_kind.unwrap_or(NoticeKind::Done)
}

pub fn stale(r: &PendingRequest, now: Instant) -> bool {
    let fresh = if matches!(notice_kind(r), NoticeKind::Done | NoticeKind::Idle) { DONE_FRESH } else { ASK_FRESH };
    is_notice(r) && now.saturating_duration_since(r.received) >= fresh
}

pub fn session_key(r: &PendingRequest) -> String {
    crate::sessions::key_of(&r.request, &r.extra)
}

pub fn excerpt(text: &str, max: usize) -> String {
    let last = jayos_hooks::text::last_paragraph(text, "\n", |_| true);
    let last = if last.is_empty() { text.trim() } else { &last };
    let n = last.chars().count();
    if n > max { format!("…{}", last.chars().skip(n - max).collect::<String>()) } else { last.into() }
}

#[derive(Default)]
pub struct Desk {
    chimed: HashSet<u64>,
    terminal_at: HashMap<String, Instant>,
}

impl Desk {
    pub fn sync(&mut self, requests: &[PendingRequest]) {
        self.chimed.retain(|id| requests.iter().any(|r| r.id == *id));
    }

    pub fn first_chime(&mut self, id: u64) -> bool {
        self.chimed.insert(id)
    }

    pub fn note_terminal(&mut self, key: String, now: Instant) {
        self.terminal_at.retain(|_, t| now.duration_since(*t) < TERMINAL_DEDUPE);
        self.terminal_at.insert(key, now);
    }

    pub fn unwanted(&self, requests: &[PendingRequest], shown: Option<u64>, prefs: NoticePrefs, now: Instant) -> Vec<u64> {
        let unwanted = |n: &&PendingRequest| {
            if shown == Some(n.id) {
                return requests.iter().any(|r| !is_notice(r));
            }
            let (kind, key) = (notice_kind(n), session_key(n));
            let on = if kind == NoticeKind::Done { prefs.notify_done } else { prefs.notify_attention };
            let newer = |r: &PendingRequest| r.id > n.id && is_notice(r) && notice_kind(r) == kind && session_key(r) == key;
            let asked_already = || {
                requests.iter().any(|r| !is_notice(r) && session_key(r) == key)
                    || self.terminal_at.get(&key).is_some_and(|t| now.duration_since(*t) < TERMINAL_DEDUPE)
            };
            !on || (n.extra.origin.is_some() && !prefs.ai_requests)
                || stale(n, now)
                || requests.iter().any(newer)
                || kind == NoticeKind::Permission && asked_already()
        };
        requests.iter().filter(|n| is_notice(n)).filter(unwanted).map(|n| n.id).collect()
    }
}

pub fn next(requests: &[PendingRequest]) -> Option<&PendingRequest> {
    requests.iter().find(|r| !is_notice(r)).or_else(|| requests.first())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use jayos_core::model::{AgentKind, HookRequest, HookRequestKind};
    use jayos_hooks::protocol::RequestExtra;

    pub fn req(id: u64, session: &str, kind: HookRequestKind, notice: Option<NoticeKind>, waits: bool) -> PendingRequest {
        PendingRequest {
            id,
            request: HookRequest { id: format!("{id:032x}"), agent: AgentKind::Claude, session: session.into(), cwd: String::new(), kind },
            extra: RequestExtra { notice_kind: notice, ..Default::default() },
            waits,
            received: Instant::now(),
        }
    }

    fn notice(id: u64, session: &str, kind: NoticeKind) -> PendingRequest {
        req(id, session, HookRequestKind::Notice { message: "m".into() }, Some(kind), false)
    }

    fn perm(id: u64, session: &str) -> PendingRequest {
        req(id, session, HookRequestKind::Permission { tool: "Bash".into(), detail: "ls".into(), can_always_allow: false }, None, true)
    }

    const ALL_ON: NoticePrefs = NoticePrefs { ai_requests: true, notify_done: true, notify_attention: true };

    #[test]
    fn excerpt_takes_the_last_paragraph_without_code() {
        for (text, shown) in [
            ("", ""),
            ("First.\n\nSecond line\nstill second.", "Second line\nstill second."),
            ("Intro.\n\nDone:\n```rust\nfn main() {}\n\n```\n", "Done:"),
            ("Para one.\r\n  \r\nPara two.\r\n", "Para two."),
            ("Look:\n\n```sh\nls", "```sh\nls"),
            ("```a```", "```a```"),
        ] {
            assert_eq!(excerpt(text, 700), shown);
        }
        let long = "x".repeat(800) + "END";
        let e = excerpt(&long, 700);
        assert!(e.starts_with('…') && e.ends_with("END"));
        assert_eq!(e.chars().count(), 701);
    }

    #[test]
    fn one_sound_per_notice() {
        let mut d = Desk::default();
        let q = [notice(1, "s", NoticeKind::Done), notice(2, "s", NoticeKind::Idle)];
        d.sync(&q);
        assert!(d.first_chime(1) && !d.first_chime(1));
        d.sync(&q);
        assert!(!d.first_chime(1) && d.first_chime(2));
    }

    #[test]
    fn permission_notices_are_deduplicated() {
        let mut d = Desk::default();
        let t0 = Instant::now();
        let q = vec![perm(1, "s"), notice(2, "s", NoticeKind::Permission), notice(3, "other", NoticeKind::Permission)];
        assert_eq!(d.unwanted(&q, None, ALL_ON, t0), vec![2]);
        d.note_terminal("claude|s".into(), t0);
        let q = vec![notice(2, "s", NoticeKind::Permission), notice(4, "s", NoticeKind::Idle)];
        assert_eq!(d.unwanted(&q, None, ALL_ON, t0 + Duration::from_secs(19)), vec![2]);
        assert!(d.unwanted(&q, None, ALL_ON, t0 + Duration::from_secs(20)).is_empty());
    }

    #[test]
    fn notice_settings_are_honoured() {
        let d = Desk::default();
        let now = Instant::now();
        let q = vec![notice(1, "s", NoticeKind::Done), notice(2, "s", NoticeKind::Ask), notice(3, "s", NoticeKind::Idle), perm(4, "x")];
        assert_eq!(d.unwanted(&q, None, NoticePrefs { notify_done: false, ..ALL_ON }, now), vec![1]);
        assert_eq!(d.unwanted(&q, None, NoticePrefs { notify_attention: false, ..ALL_ON }, now), vec![2, 3]);
        let mut ds = notice(5, "h", NoticeKind::Done);
        ds.extra.origin = Some(jayos_hooks::protocol::Origin::DeepSeek);
        assert_eq!(d.unwanted(&[ds], None, NoticePrefs { ai_requests: false, ..ALL_ON }, now), vec![5]);
    }

    #[test]
    fn requests_go_before_notices() {
        let q = vec![notice(1, "s", NoticeKind::Done), perm(2, "s"), notice(3, "s", NoticeKind::Idle)];
        assert_eq!(next(&q).map(|r| r.id), Some(2));
        let d = Desk::default();
        let preempted = |shown, q: &[PendingRequest]| d.unwanted(q, Some(shown), ALL_ON, Instant::now() + ASK_FRESH).contains(&shown);
        assert!(preempted(1, &q));
        assert!(!preempted(2, &q));
        let only_notices = vec![notice(1, "s", NoticeKind::Done), notice(3, "s", NoticeKind::Idle)];
        assert_eq!(next(&only_notices).map(|r| r.id), Some(1));
        assert!(!preempted(1, &only_notices), "the one on screen stays however old it is");
        assert!(next(&[]).is_none());
    }

    #[test]
    fn notices_do_not_pile_up() {
        let d = Desk::default();
        let now = Instant::now();
        let q = [notice(1, "a", NoticeKind::Done), notice(2, "a", NoticeKind::Done), notice(3, "b", NoticeKind::Done), notice(4, "b", NoticeKind::Ask), perm(5, "c")];
        assert_eq!(d.unwanted(&q, None, ALL_ON, now), vec![1], "only the last one of a session");
        assert_eq!(d.unwanted(&q, None, ALL_ON, now + DONE_FRESH + Duration::from_secs(1)), vec![1, 2, 3]);
        assert_eq!(d.unwanted(&q, None, ALL_ON, now + ASK_FRESH + Duration::from_secs(1)), vec![1, 2, 3, 4], "a request stays until it is answered");
    }
}
