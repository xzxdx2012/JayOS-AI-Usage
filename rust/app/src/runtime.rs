use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Child;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use jayos_core::model::{AgentKind, HookAnswer, HookRequest, HookRequestKind, ProviderId, ProviderSnapshot, ProviderStatus};
use jayos_core::providers::{self, Poller};
use jayos_hooks::protocol::{NoticeKind, Origin, Reply, RequestExtra};
use jayos_hooks::server::{self, Incoming, Responder};
use windows::Win32::Foundation::HWND;

use crate::desk::session_key;
use crate::focus::{self, Place, Plan};
use crate::sessions::{self, SessionPhase, Signal};
use crate::state::{Action, AgentPrefs, Backend, PendingRequest, Shared, WM_APP_DATA};

pub const ANSWER_FALLBACK: Duration = Duration::from_secs(30 * 60);

#[derive(Clone)]
pub struct Waker(pub Arc<AtomicIsize>);

impl Waker {
    pub fn wake(&self) {
        crate::ui::kit::tell(HWND(self.0.load(Ordering::Acquire) as *mut _), WM_APP_DATA, 0);
    }
}

const REFRESH_SHOWN: Duration = Duration::from_millis(800);

pub struct Runtime {
    shared: Shared,
    poller: Poller,
    pub hooks: Option<std::sync::mpsc::Receiver<Incoming>>,
    responders: HashMap<u64, Responder>,
    last_id: u64,
    harness: Option<std::sync::mpsc::Receiver<crate::harness::Event>>,
    waker: Waker,
    logins: Vec<(ProviderId, Child)>,
    watcher: Option<crate::answered::Watcher>,
    prefs: AgentPrefs,
    told: HashMap<String, Instant>,
    awake: crate::awake::KeepAwake,
    refresh_at: Instant,
    refreshed: Vec<ProviderId>,
}

fn waiting<'a>(requests: &'a [PendingRequest], key: &'a str) -> impl Iterator<Item = &'a PendingRequest> {
    requests.iter().filter(move |r| r.waits && session_key(r) == key)
}

const IN_TERMINAL: Reply = Reply::Answer(HookAnswer::InTerminal);

impl Runtime {
    pub fn start(waker: Waker) -> Self {
        let wake = || {
            let w = waker.clone();
            move || w.wake()
        };
        Self {
            shared: Shared { snapshots: ProviderId::ALL.map(|id| ProviderSnapshot::new(id, ProviderStatus::Loading)).into(), version: 1, ..Default::default() },
            poller: Poller::start(providers::all(), wake()),
            hooks: server::start(wake()).ok(),
            responders: HashMap::new(),
            last_id: 0,
            harness: if dsh_plugin_installed() { None } else { crate::harness::start(wake()) },
            watcher: crate::answered::Watcher::start(wake()),
            waker,
            logins: Vec::new(),
            prefs: AgentPrefs::default(),
            told: HashMap::new(),
            awake: Default::default(),
            refresh_at: Instant::now(),
            refreshed: Vec::new(),
        }
    }

    fn close(&mut self, id: u64, reply: Reply) {
        self.shared.requests.retain(|r| r.id != id);
        if let Some(r) = self.responders.remove(&id)
            && r.waits()
        {
            r.answer(reply);
        }
        if let Some(w) = &self.watcher {
            w.forget(id);
        }
        self.shared.version += 1;
    }

    fn answered(&mut self, id: u64, reply: Reply) {
        let s = &mut self.shared;
        if let Some(r) = s.requests.iter().find(|r| r.id == id && r.waits)
            && waiting(&s.requests, &session_key(r)).count() == 1
        {
            sessions::apply(&mut s.sessions, &r.request, &r.extra, Signal::Answered, Instant::now());
        }
        self.close(id, reply);
    }

    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    fn take(&mut self, inc: Incoming) -> bool {
        let Incoming { request, mut extra, responder } = inc;
        let now = Instant::now();
        let agent = request.agent;
        if !self.shared.agents_seen.contains(&agent) {
            self.shared.agents_seen.push(agent);
        }
        if agent == AgentKind::DeepSeek {
            self.harness = None;
        }
        let key = sessions::key_of(&request, &extra);
        let event = match &request.kind {
            HookRequestKind::Activity { event, .. } => event.as_str(),
            HookRequestKind::Stop { .. } => "Stop",
            _ => "",
        };
        let passed: Vec<u64> =
            waiting(&self.shared.requests, &key).filter(|r| crate::answered::passed_by(event, &extra.call, &r.extra.call)).map(|r| r.id).collect();
        let mut changed = !passed.is_empty();
        for id in passed {
            self.answered(id, IN_TERMINAL);
        }
        let awaited = waiting(&self.shared.requests, &key).next().is_some();
        if awaited && extra.notice_kind == Some(NoticeKind::Idle) {
            return changed;
        }
        let mut waits = responder.waits();
        let signal = sessions::signal_of(&request.kind, extra.notice_kind);
        let resumed = (signal == Some(Signal::Work) && !awaited).then_some(Signal::Answered);
        for s in resumed.into_iter().chain(signal) {
            changed |= sessions::apply(&mut self.shared.sessions, &request, &extra, s, now);
        }
        if matches!(request.kind, HookRequestKind::Activity { .. }) {
            return changed;
        }
        self.told.retain(|_, t| now.saturating_duration_since(*t) < TOLD);
        if !waits && extra.notice_kind == Some(NoticeKind::Permission) && self.told.contains_key(&key) {
            return changed;
        }
        let id = self.next_id();
        if waits && let Some(kind) = told_only(&self.prefs, &request, &extra) {
            responder.answer(IN_TERMINAL);
            waits = false;
            extra.notice_kind = Some(kind);
            self.told.insert(key, now);
        } else if waits && auto_allowed(&self.prefs, &request, &extra) {
            responder.answer(ALLOW);
            crate::ui::ui_trace("auto-allowed a request");
            sessions::apply(&mut self.shared.sessions, &request, &extra, Signal::Answered, now);
            return true;
        } else {
            self.responders.insert(id, responder);
        }
        if waits
            && !extra.transcript.is_empty()
            && !extra.call.is_empty()
            && let Some(w) = &self.watcher
        {
            w.watch(id, PathBuf::from(&extra.transcript), extra.call.clone());
        }
        self.shared.requests.push(PendingRequest { id, request, extra, waits, received: now });
        true
    }

    fn update_awake(&mut self) {
        let working = self.shared.sessions.iter().any(|s| s.phase == SessionPhase::Working);
        self.awake.update(self.prefs.keep_awake, working);
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.awake.update(false, false);
    }
}

fn dsh_plugin_installed() -> bool {
    let files = jayos_hooks::register::HookFiles::for_user();
    files.dsh_plugin().is_file()
        && std::fs::read_to_string(&files.dsh_patch).is_ok_and(|t| t.contains(jayos_hooks::dsh::USAGE.patch_marker))
}

const TOLD: Duration = Duration::from_secs(30);

fn told_only(p: &AgentPrefs, r: &HookRequest, x: &RequestExtra) -> Option<NoticeKind> {
    (p.all_notice_only || p.notice_only.contains(&r.agent)).then_some(if x.questions.is_empty() { NoticeKind::Permission } else { NoticeKind::Ask })
}

const ALLOW: Reply = Reply::Answer(HookAnswer::Allow);

fn auto_allowed(p: &AgentPrefs, r: &HookRequest, x: &RequestExtra) -> bool {
    p.auto_allow && matches!(r.kind, HookRequestKind::Permission { .. }) && x.questions.is_empty() && !x.in_app && !x.truncated && told_only(p, r, x).is_none()
}

impl Backend for Runtime {
    fn pump(&mut self) -> bool {
        let mut changed = false;
        while let Ok(snap) = self.poller.rx.try_recv() {
            if self.shared.refreshing.contains(&snap.id) {
                self.refreshed.push(snap.id);
            }
            if let Some(slot) = self.shared.snapshots.iter_mut().find(|s| s.id == snap.id)
                && *slot != snap
            {
                *slot = snap;
                changed = true;
            }
        }
        if !self.refreshed.is_empty() && self.refresh_at.elapsed() >= REFRESH_SHOWN {
            let done = std::mem::take(&mut self.refreshed);
            self.shared.refreshing.retain(|id| !done.contains(id));
            changed = true;
        }
        let incoming: Vec<_> = self.hooks.iter().flat_map(|rx| rx.try_iter()).collect();
        for inc in incoming {
            changed |= self.take(inc);
        }
        while let Some(e) = self.harness.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let r = harness_notice(self.next_id(), e);
            if let Some(sig) = sessions::signal_of(&r.request.kind, r.extra.notice_kind) {
                sessions::apply(&mut self.shared.sessions, &r.request, &r.extra, sig, Instant::now());
            }
            self.shared.requests.push(r);
            changed = true;
        }
        let now = Instant::now();
        let seen: Vec<u64> = self.watcher.iter().flat_map(|w| w.rx.try_iter()).collect();
        let over = |r: &PendingRequest| now.saturating_duration_since(r.received) >= ANSWER_FALLBACK;
        let left = |r: &PendingRequest| self.responders.get(&r.id).is_none_or(|resp| !resp.is_alive());
        let gone: Vec<u64> = self.shared.requests.iter().filter(|r| seen.contains(&r.id) || r.waits && (left(r) || over(r))).map(|r| r.id).collect();
        for id in gone {
            self.answered(id, IN_TERMINAL);
            changed = true;
        }
        let keep: Vec<String> = self.shared.requests.iter().filter(|r| r.waits).map(session_key).collect();
        changed |= sessions::expire(&mut self.shared.sessions, now, &keep);
        self.update_awake();
        let poller = &self.poller;
        self.logins.retain_mut(|(id, child)| {
            let open = matches!(child.try_wait(), Ok(None));
            if !open {
                poller.refresh_now(Some(*id));
            }
            open
        });
        self.shared.version += changed as u64;
        changed
    }

    fn state(&self) -> &Shared {
        &self.shared
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Answer { id, .. } if self.responders.get(&id).is_some_and(|r| !r.is_alive()) => self.act(Action::Reveal { id }),
            Action::Answer { id, reply } => {
                self.answered(id, reply);
                self.update_awake();
            }
            Action::AgentPrefs(p) => {
                self.prefs = p;
                let back: Vec<u64> = self.shared.requests.iter().filter(|r| r.waits && told_only(&self.prefs, &r.request, &r.extra).is_some()).map(|r| r.id).collect();
                for id in back {
                    self.close(id, IN_TERMINAL);
                }
                let free: Vec<u64> = self.shared.requests.iter().filter(|r| r.waits && auto_allowed(&self.prefs, &r.request, &r.extra)).map(|r| r.id).collect();
                for id in free {
                    self.answered(id, ALLOW);
                }
                self.update_awake();
            }
            Action::Dismiss { id } => self.close(id, IN_TERMINAL),
            Action::Reveal { id } => {
                let plan = self.shared.requests.iter().find(|r| r.id == id).map(|PendingRequest { request: r, extra: x, .. }| {
                    let agent = if x.origin == Some(Origin::DeepSeek) { AgentKind::DeepSeek } else { r.agent };
                    plan(agent, &r.session, &r.cwd, &x.chain, &x.app_session)
                });
                self.close(id, IN_TERMINAL);
                go(plan);
            }
            Action::FocusSession { key } => {
                go(self.shared.sessions.iter().find(|s| s.key == key).map(|s| {
                    let session = s.key.split_once('|').map_or("", |(_, id)| id);
                    plan(s.agent, session, &s.cwd, &s.chain, &s.app_session)
                }));
            }
            Action::CopyText(text) => {
                let owner = self.waker.0.load(Ordering::Acquire);
                if owner != 0 {
                    crate::clipboard::copy(HWND(owner as *mut _), &text);
                }
            }
            Action::Refresh(id) => {
                let ids = id.map_or(ProviderId::ALL.to_vec(), |i| vec![i]);
                self.shared.refreshing.retain(|i| !ids.contains(i));
                self.shared.refreshing.extend(&ids);
                self.refreshed.retain(|i| !ids.contains(i));
                self.refresh_at = Instant::now();
                self.shared.version += 1;
                self.poller.refresh_now(id);
            }
            Action::OpenApp(id) => crate::openapp::open_app(id),
            Action::Connect(id) => {
                self.logins.extend(crate::openapp::connect(id).map(|child| (id, child)));
                self.poller.refresh_now(Some(id));
            }
            Action::OpenUrl(url) => {
                crate::openapp::explore(&url);
            }
            Action::Quit => unsafe { windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0) },
        }
    }
}

fn plan(agent: AgentKind, session: &str, cwd: &str, chain: &[u32], app_session: &str) -> Plan {
    focus::plan(&Place { agent, chain, app_session, session, cwd })
}

fn go(plan: Option<Plan>) {
    if let Some(p) = plan {
        std::thread::spawn(move || focus::run(p));
    }
}

fn harness_notice(id: u64, e: crate::harness::Event) -> PendingRequest {
    let kind = match e.kind {
        NoticeKind::Done => HookRequestKind::Stop { last_message: e.message },
        _ => HookRequestKind::Notice { message: e.message },
    };
    PendingRequest {
        id,
        request: HookRequest { id: crate::harness::event_id(&e.key), agent: AgentKind::DeepSeek, session: e.session, cwd: String::new(), kind },
        extra: RequestExtra { notice_kind: Some(e.kind), origin: Some(Origin::DeepSeek), ..Default::default() },
        waits: false,
        received: Instant::now(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_card_could_allow_is_allowed_by_itself() {
        let on = AgentPrefs { auto_allow: true, ..Default::default() };
        let question = jayos_hooks::protocol::Question { question: String::new(), header: String::new(), options: Vec::new(), multi_select: false };
        let permission = HookRequestKind::Permission { tool: "Bash".into(), detail: "ls".into(), can_always_allow: false };
        let stop = HookRequestKind::Stop { last_message: String::new() };
        let plain = RequestExtra::default;
        for (prefs, kind, extra, free) in [
            (&AgentPrefs::default(), &permission, plain(), false),
            (&on, &permission, plain(), true),
            (&on, &stop, plain(), false),
            (&on, &permission, RequestExtra { questions: vec![question], ..plain() }, false),
            (&on, &permission, RequestExtra { in_app: true, ..plain() }, false),
            (&on, &permission, RequestExtra { truncated: true, ..plain() }, false),
            (&AgentPrefs { all_notice_only: true, ..on.clone() }, &permission, plain(), false),
            (&AgentPrefs { notice_only: vec![AgentKind::Codex], ..on.clone() }, &permission, plain(), false),
        ] {
            let r = HookRequest { id: String::new(), agent: AgentKind::Codex, session: String::new(), cwd: String::new(), kind: kind.clone() };
            assert_eq!(auto_allowed(prefs, &r, &extra), free, "{prefs:?} {extra:?}");
        }
    }

    #[test]
    fn what_is_answered_in_the_agents_own_window() {
        let permission = HookRequestKind::Permission { tool: "Bash".into(), detail: "ls".into(), can_always_allow: false };
        let question = jayos_hooks::protocol::Question { question: String::new(), header: String::new(), options: Vec::new(), multi_select: false };
        let codex = AgentPrefs { notice_only: vec![AgentKind::Codex], ..Default::default() };
        let all = AgentPrefs { all_notice_only: true, ..Default::default() };
        for (prefs, agent, kind, questions, told) in [
            (&AgentPrefs::default(), AgentKind::Claude, &permission, vec![], None),
            (&codex, AgentKind::Codex, &permission, vec![], Some(NoticeKind::Permission)),
            (&codex, AgentKind::Codex, &permission, vec![question], Some(NoticeKind::Ask)),
            (&codex, AgentKind::Claude, &permission, vec![], None),
            (&all, AgentKind::Claude, &permission, vec![], Some(NoticeKind::Permission)),
        ] {
            let r = HookRequest { id: String::new(), agent, session: String::new(), cwd: String::new(), kind: kind.clone() };
            assert_eq!(told_only(prefs, &r, &RequestExtra { questions, ..Default::default() }), told, "{agent:?} {kind:?}");
        }
    }
}
