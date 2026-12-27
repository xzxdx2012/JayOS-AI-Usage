use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use jayos_core::model::{AgentKind, ProviderId};
use jayos_hooks::register::{self, HookFiles, Status};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookState {
    NotFound,
    Off,
    On,
    Connected,
    NeedsUpdate,
    NeedsTrust,
    Error,
}

impl HookState {
    pub fn text(self, agent: AgentKind) -> (&'static str, u32) {
        match self {
            HookState::NotFound => ("Not found", 0x8E8E93),
            HookState::Off => ("Off", 0x8E8E93),
            HookState::On if agent == AgentKind::DeepSeek => ("On: restart DeepSeek Harness", 0x0A84FF),
            HookState::On => ("On", 0x30D158),
            HookState::Connected => ("Connected", 0x30D158),
            HookState::NeedsUpdate => ("Needs update", 0xFF9F0A),
            HookState::NeedsTrust => ("Trust it: /hooks in Codex", 0xFFD60A),
            HookState::Error => ("Can't edit its settings file", 0xFF453A),
        }
    }

    pub fn on(self) -> bool {
        matches!(self, HookState::On | HookState::Connected | HookState::NeedsUpdate | HookState::NeedsTrust)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HookRow {
    pub agent: AgentKind,
    pub state: HookState,
}

pub fn state_of(status: Status, seen: bool, trust_pending: bool) -> HookState {
    match status {
        Status::AgentMissing => HookState::NotFound,
        Status::NotInstalled => HookState::Off,
        Status::Outdated => HookState::NeedsUpdate,
        Status::Installed if seen => HookState::Connected,
        Status::Installed if trust_pending => HookState::NeedsTrust,
        Status::Installed => HookState::On,
    }
}

pub fn provider_of(agent: AgentKind) -> ProviderId {
    ProviderId::ALL.into_iter().find(|p| crate::setup::agent_of(*p) == Some(agent)).unwrap_or(ProviderId::Claude)
}

#[derive(Default)]
struct Mem {
    trust_pending: bool,
    failed: Vec<AgentKind>,
    demo: HashMap<AgentKind, Status>,
}

thread_local! {
    static MEM: RefCell<Mem> = RefCell::default();
}

fn mem<T>(f: impl FnOnce(&mut Mem) -> T) -> T {
    MEM.with_borrow_mut(f)
}

fn exe() -> PathBuf {
    let bin = crate::install::bin_path();
    if bin.is_file() { bin } else { std::env::current_exe().unwrap_or(bin) }
}

fn real() -> bool {
    !cfg!(test) && super::system::live()
}

fn demo_status(agent: AgentKind) -> Status {
    mem(|m| {
        *m.demo.entry(agent).or_insert(match agent {
            AgentKind::Claude => Status::Installed,
            AgentKind::Codex => Status::Outdated,
            AgentKind::DeepSeek => Status::NotInstalled,
            _ => Status::AgentMissing,
        })
    })
}

pub fn rows(seen: &[AgentKind]) -> Vec<HookRow> {
    let live = real();
    let files = HookFiles::for_user();
    let exe = exe();
    if seen.contains(&AgentKind::Codex) {
        mem(|m| m.trust_pending = false);
    }
    register::MANAGED
        .iter()
        .map(|&agent| {
            let status = if live { register::status(agent, &files, &exe) } else { demo_status(agent) };
            let (trust, failed) = mem(|m| (m.trust_pending && agent == AgentKind::Codex, m.failed.contains(&agent)));
            let state = if failed { HookState::Error } else { state_of(status, seen.contains(&agent), trust) };
            HookRow { agent, state }
        })
        .collect()
}

pub fn set(agent: AgentKind, on: bool) {
    if !real() {
        mem(|m| {
            m.demo.insert(agent, if on { Status::Installed } else { Status::NotInstalled });
            if on && agent == AgentKind::Codex {
                m.trust_pending = true;
            }
        });
        return;
    }
    let files = HookFiles::for_user();
    let result = if on { register::install(agent, &files, &exe()).map(|changed| changed && agent == AgentKind::Codex) } else { register::uninstall(agent, &files).map(|_| false) };
    mem(|m| {
        m.failed.retain(|a| *a != agent);
        match result {
            Ok(trust) => m.trust_pending |= trust,
            Err(_) => m.failed.push(agent),
        }
    });
}

fn newcomers(files: &HookFiles, met: &[AgentKind], hidden: &[ProviderId]) -> (Vec<AgentKind>, Vec<AgentKind>) {
    let shown = |a: &AgentKind| !hidden.contains(&provider_of(*a));
    let here: Vec<AgentKind> = register::MANAGED.into_iter().filter(|a| files.agent_present(*a) && (shown(a) || met.contains(a))).collect();
    let due = |a: &AgentKind| match register::status(*a, files, &exe()) {
        Status::NotInstalled => !met.contains(a),
        Status::Outdated => *a == AgentKind::DeepSeek && !mem(|m| m.failed.contains(a)),
        _ => false,
    };
    let new = here.iter().copied().filter(shown).filter(due).collect();
    (here, new)
}

pub fn adopt(met: &[AgentKind], hidden: &[ProviderId]) -> (Vec<AgentKind>, Vec<AgentKind>) {
    if !real() {
        return (met.to_vec(), Vec::new());
    }
    let (here, new) = newcomers(&HookFiles::for_user(), met, hidden);
    new.iter().for_each(|a| set(*a, true));
    (here, new)
}

pub fn reinstall(seen: &[AgentKind]) {
    for row in rows(seen) {
        if row.state.on() || row.state == HookState::Error {
            set(row.agent, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_states() {
        assert_eq!(state_of(Status::AgentMissing, true, true), HookState::NotFound);
        assert_eq!(state_of(Status::NotInstalled, false, false), HookState::Off);
        assert_eq!(state_of(Status::Outdated, true, false), HookState::NeedsUpdate);
        assert_eq!(state_of(Status::Installed, false, false), HookState::On);
        assert_eq!(state_of(Status::Installed, false, true), HookState::NeedsTrust);
        assert_eq!(state_of(Status::Installed, true, true), HookState::Connected, "a session arrived: trusted");
        assert!(HookState::NeedsUpdate.on() && !HookState::Off.on() && !HookState::Error.on());
        assert_eq!(HookState::On.text(AgentKind::DeepSeek).0, "On: restart DeepSeek Harness");
    }

    #[test]
    fn an_ai_installed_later_is_connected_once() {
        use AgentKind::{Claude, Codex, DeepSeek};
        let d = jayos_core::files::Temp::new("adopt");
        let at = |p: &str| d.join(p);
        let files = HookFiles { claude_settings: at(".claude/settings.json"), codex_hooks: at(".codex/hooks.json"), antigravity_hooks: at(".gemini/config/hooks.json"), dsh_patch: at(".dsh/cordis.patch.yml") };
        assert_eq!(newcomers(&files, &[], &[]), (vec![], vec![]), "nothing is installed");
        std::fs::create_dir(at(".claude")).unwrap();
        std::fs::create_dir(at(".codex")).unwrap();
        assert_eq!(newcomers(&files, &[Codex], &[]), (vec![Claude, Codex], vec![Claude]), "switched off by hand stays off");
        assert_eq!(newcomers(&files, &[], &[ProviderId::Codex]), (vec![Claude], vec![Claude]), "a hidden AI is left alone");
        assert_eq!(newcomers(&files, &[Codex], &[ProviderId::Codex]), (vec![Claude, Codex], vec![Claude]), "hiding does not forget what was switched off");
        register::install(Claude, &files, &exe()).unwrap();
        assert_eq!(newcomers(&files, &[], &[ProviderId::Codex]), (vec![Claude], vec![]));
        std::fs::remove_dir_all(at(".claude")).unwrap();
        assert_eq!(newcomers(&files, &[Claude], &[ProviderId::Codex]).0, vec![], "a second install connects again");
        std::fs::create_dir(at(".dsh")).unwrap();
        register::install(DeepSeek, &files, &exe()).unwrap();
        assert_eq!(newcomers(&files, &[], &[ProviderId::Codex]), (vec![DeepSeek], vec![]));
        std::fs::remove_dir_all(at(".dsh/jayos-open")).unwrap();
        assert_eq!(newcomers(&files, &[DeepSeek], &[ProviderId::Codex]).1, vec![DeepSeek], "a newer JayOS renews its own plugin");
        register::uninstall(DeepSeek, &files).unwrap();
        assert_eq!(newcomers(&files, &[DeepSeek], &[ProviderId::Codex]).1, vec![], "switched off stays off");
    }

    #[test]
    fn demo_switches_never_touch_files() {
        assert!(!real());
        let before = rows(&[]);
        assert_eq!(before.iter().map(|r| r.agent).collect::<Vec<_>>(), register::MANAGED);
        set(AgentKind::DeepSeek, true);
        let r = rows(&[]).into_iter().find(|r| r.agent == AgentKind::DeepSeek).unwrap();
        assert_eq!(r.state, HookState::On);
        set(AgentKind::Codex, true);
        assert_eq!(rows(&[]).iter().find(|r| r.agent == AgentKind::Codex).unwrap().state, HookState::NeedsTrust);
        assert_eq!(rows(&[AgentKind::Codex]).iter().find(|r| r.agent == AgentKind::Codex).unwrap().state, HookState::Connected);
        set(AgentKind::DeepSeek, false);
        assert_eq!(rows(&[]).iter().find(|r| r.agent == AgentKind::DeepSeek).unwrap().state, HookState::Off);
    }
}
