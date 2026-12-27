use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use jayos_core::model::{AgentKind, HookAnswer, HookRequestKind};
use serde_json::Value;

use crate::mailbox as mb;
use crate::protocol::{self, Reply, RequestExtra, WireRequest};
use crate::register;
use crate::text::s;

mod map;
mod output;
mod presets;
mod report;

pub use map::*;
pub use output::*;
pub use report::*;

pub const CONNECT_BUDGET: Duration = Duration::from_millis(150);
const NOTICE_BUDGET: Duration = Duration::from_secs(2);
const ASKED: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub struct Caller {
    pub agent: AgentKind,
    pub name: String,
    pub id: String,
}

impl Caller {
    pub fn of(agent: AgentKind) -> Self {
        Caller { agent, name: String::new(), id: String::new() }
    }

    pub fn parse(args: &[String]) -> Self {
        let agent = args.first().and_then(|a| AgentKind::from_key(a)).filter(|a| *a != AgentKind::Other).unwrap_or(AgentKind::Claude);
        let name = flag(args, "--name").unwrap_or_default().trim().to_string();
        let agent = if agent == AgentKind::Claude && !name.is_empty() { AgentKind::Other } else { agent };
        Caller { agent, id: id_flag(args, &name), name }
    }

    fn signed(&self, mut wire: WireRequest) -> WireRequest {
        wire.extra.tool_name = self.name.clone();
        wire.extra.tool_id = self.id.clone();
        wire
    }

    fn letter_turn(&self, input: &Value, pipe_name: &str) {
        let kind = HookRequestKind::Activity { event: "UserPromptSubmit".into(), text: "✉".into() };
        tell(&self.signed(wire(self.agent, input, kind, RequestExtra::default())), pipe_name);
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == name {
            return it.next().cloned();
        }
        if let Some(v) = a.strip_prefix(name).and_then(|r| r.strip_prefix('=')) {
            return Some(v.to_string());
        }
    }
    None
}

fn id_flag(args: &[String], name: &str) -> String {
    flag(args, "--id").map(|i| tool_id(&i)).filter(|i| !i.is_empty()).unwrap_or_else(|| tool_id(name))
}

pub fn tool_id(name: &str) -> String {
    let lower: String = name.chars().flat_map(char::to_lowercase).collect();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    words.join("-").chars().take(40).collect()
}

fn stdin_bytes() -> Option<Vec<u8>> {
    std::panic::set_hook(Box::new(|_| std::process::exit(0)));
    let mut input = Vec::new();
    std::io::stdin().lock().read_to_end(&mut input).ok()?;
    Some(input)
}

pub fn run_as(caller: &Caller) -> i32 {
    if let Some(out) = stdin_bytes().and_then(|input| run_caller(caller, &input, crate::pipe_name())) {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(out.as_bytes());
        let _ = stdout.flush();
    }
    0
}

fn one_shot(var: impl Fn(&str) -> Option<String>) -> bool {
    var("CLAUDE_CODE_SESSION_ATTENDED").map_or_else(|| var("CLAUDE_CODE_ENTRYPOINT").is_some_and(|e| e == "sdk-cli"), |v| v == "0")
}

fn alone(caller: &Caller) -> bool {
    caller.agent == AgentKind::Claude && one_shot(|k| std::env::var(k).ok())
}

pub fn run_listener() -> i32 {
    if one_shot(|k| std::env::var(k).ok()) {
        return 0;
    }
    let Some(text) = stdin_bytes().and_then(|input| listen(&input)) else { return 0 };
    eprint!("{text}");
    2
}

fn listen(input: &[u8]) -> Option<String> {
    let input = parse_stdin(input)?;
    let asks = presets::read(Path::new(s(&input, "transcript_path"))).is_some();
    let text = mb::listen(s(&input, "session_id"), &ancestor_chain(), if asks { ASKED } else { Duration::ZERO })?;
    Caller::of(AgentKind::Claude).letter_turn(&input, crate::pipe_name());
    Some(text)
}

pub fn run_caller(caller: &Caller, input: &[u8], pipe_name: &str) -> Option<String> {
    let input = parse_stdin(input)?;
    let (event, session) = (s(&input, "hook_event_name"), s(&input, "session_id"));
    let live = pipe_name == crate::pipe_name();
    if live && caller.agent == AgentKind::Codex && codex_helper(&input) {
        codex_note(&input, "helper, skipped");
        return None;
    }
    let mut mail = None;
    if live && matches!(caller.agent, AgentKind::Codex | AgentKind::Claude) && !(alone(caller) && mb::Config::load().is_none_or(|c| c.member_of(session).is_none())) {
        mail = crate::mail::on_hook(&mb::config_path(), caller.agent.key(), session, s(&input, "cwd"), event, s(&input, "prompt"), mb::agent_pid(&ancestors()));
        if mail.is_some() {
            mb::trace(event, session);
        }
        if let Some((_, m)) = mail.as_ref().filter(|_| matches!(event, "SessionStart" | "UserPromptSubmit" | "Stop")) {
            mb::note_title(&mb::config_path(), m, s(&input, "transcript_path"));
        }
        if caller.agent == AgentKind::Claude && matches!(event, "UserPromptSubmit" | "SessionEnd") {
            mb::clear_listening(session);
        }
    }
    if event == "Stop"
        && let Some(out) = mail.as_ref().and_then(|(cfg, m)| mb::take(cfg, m))
    {
        caller.letter_turn(&input, pipe_name);
        return Some(out);
    }
    notch_output(caller, &input, pipe_name).or_else(|| mail.and_then(|(cfg, m)| mb::reminder(&cfg, &m, event)))
}

fn codex_helper(input: &Value) -> bool {
    let path = s(input, "transcript_path");
    matches!(s(input, "hook_event_name"), "SessionStart" | "UserPromptSubmit") && (path.is_empty() || !Path::new(path).exists())
}

fn codex_note(input: &Value, note: &str) {
    let line = format!("{} {} {} {note}", chrono::Local::now().format("%m-%d %H:%M:%S"), s(input, "hook_event_name"), s(input, "session_id"));
    jayos_core::files::log_line("codex-hook-trace.log", 32 * 1024, &line);
}

fn notch_output(caller: &Caller, input: &Value, pipe_name: &str) -> Option<String> {
    let mut wire = caller.signed(map_input(caller.agent, input)?);
    if alone(caller) {
        untold(&mut wire);
    }
    let pipe = connect(pipe_name, CONNECT_BUDGET);
    if caller.agent == AgentKind::Codex && pipe_name == crate::pipe_name() {
        codex_note(input, &format!("pipe={}", pipe.is_some()));
    }
    let pipe = pipe?;
    if !matches!(&wire.request.kind, HookRequestKind::Activity { event, .. } if !matches!(event.as_str(), "SessionStart" | "UserPromptSubmit")) {
        wire.extra.chain = ancestor_chain();
        if caller.agent == AgentKind::Claude {
            wire.extra.app_session = std::env::var("CLAUDE_CODE_HOST_SESSION_ID").unwrap_or_default();
        }
    }
    let reply = exchange(pipe, &wire, budget(&wire))?;
    render_output(input, &wire, &reply)
}

fn untold(wire: &mut WireRequest) {
    if matches!(wire.request.kind, HookRequestKind::Stop { .. } | HookRequestKind::Notice { .. }) {
        wire.request.kind = HookRequestKind::Activity { event: "Stop".into(), text: String::new() };
    }
}

pub fn budget(wire: &WireRequest) -> Duration {
    match wire.request.kind {
        HookRequestKind::Permission { .. } => Duration::from_secs(register::PERMISSION_TIMEOUT_SECS - 10),
        _ => NOTICE_BUDGET,
    }
}

fn tell(wire: &WireRequest, pipe_name: &str) {
    if let Some(pipe) = connect(pipe_name, CONNECT_BUDGET) {
        let _ = exchange(pipe, wire, NOTICE_BUDGET);
    }
}

pub fn connect(pipe_name: &str, budget: Duration) -> Option<File> {
    if std::env::var_os("JAYOS_NO_NOTCH").is_some() {
        return None;
    }
    let start = Instant::now();
    loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(pipe_name) {
            Ok(f) => return Some(f),
            Err(e) if e.raw_os_error() == Some(231) => {
                let left = budget.saturating_sub(start.elapsed());
                if left.is_zero() {
                    return None;
                }
                let name = jayos_core::wide(pipe_name);
                let ms = left.as_millis().clamp(1, u128::from(u32::MAX)) as u32;
                let ok = unsafe { windows::Win32::System::Pipes::WaitNamedPipeW(windows::core::PCWSTR(name.as_ptr()), ms) };
                if !ok.as_bool() {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
}

pub fn exchange(pipe: File, wire: &WireRequest, budget: Duration) -> Option<Reply> {
    protocol::within(&pipe, budget, || {
        protocol::write_line(&mut &pipe, wire).ok()?;
        if !wire.wait {
            return Some(Reply::Answer(HookAnswer::InTerminal));
        }
        protocol::read_line(&mut BufReader::new(&pipe)).ok().flatten()
    })
}

pub fn ancestor_chain() -> Vec<u32> {
    ancestors().into_iter().map(|(p, _)| p).collect()
}

pub fn ancestors() -> Vec<(u32, String)> {
    ancestors_of(std::process::id(), &jayos_core::processes(), stdin_writer)
}

fn stdin_writer() -> Option<u32> {
    use std::os::windows::io::AsRawHandle;
    let mut pid = 0u32;
    let stdin = windows::Win32::Foundation::HANDLE(std::io::stdin().as_raw_handle());
    unsafe { windows::Win32::System::Pipes::GetNamedPipeServerProcessId(stdin, &mut pid) }.ok()?;
    Some(pid)
}

fn ancestors_of(me: u32, all: &[(u32, u32, String)], writer: impl Fn() -> Option<u32>) -> Vec<(u32, String)> {
    let of = |pid: u32| all.iter().find(|p| p.0 == pid);
    let mut chain: Vec<(u32, String)> = Vec::new();
    let mut cur = me;
    while chain.len() < 12
        && let Some((_, parent, _)) = of(cur)
    {
        let next = if cur == me && of(*parent).is_none() { writer().unwrap_or(*parent) } else { *parent };
        if next <= 4 || next == me || chain.iter().any(|(c, _)| *c == next) {
            break;
        }
        chain.push((next, of(next).map(|p| p.2.clone()).unwrap_or_default()));
        cur = next;
    }
    chain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_that_already_left_does_not_hide_the_agent() {
        let p = |pid, parent, name: &str| (pid, parent, name.to_string());
        let mut all = vec![p(9, 8, "jayos.exe"), p(8, 7, "pwsh.exe"), p(7, 6, "codex.exe"), p(6, 5, "ChatGPT.exe")];
        let pids = |all: &[(u32, u32, String)], writer| ancestors_of(9, all, || writer).into_iter().map(|(p, _)| p).collect::<Vec<_>>();
        assert_eq!(pids(&all, Some(77)), [8, 7, 6, 5]);
        all.remove(1);
        assert_eq!(pids(&all, Some(7)), [7, 6, 5], "found through the pipe it was fed by");
        assert_eq!(mb::agent_pid(&ancestors_of(9, &all, || Some(7))), 7);
        assert_eq!(pids(&all, None), [8]);
        assert_eq!(pids(&all, Some(9)), [0u32; 0]);
    }

    #[test]
    fn a_background_session_ends_without_a_card() {
        let after = |name: &str| {
            let input = serde_json::json!({"session_id": "s", "hook_event_name": name, "last_assistant_message": "Done. Go on?", "notification_type": "idle_prompt", "tool_name": "Bash", "tool_input": {"command": "ls"}});
            let mut wire = map_input(AgentKind::Claude, &input).unwrap();
            untold(&mut wire);
            wire.request.kind
        };
        for told in ["Stop", "Notification"] {
            assert_eq!(after(told), HookRequestKind::Activity { event: "Stop".into(), text: String::new() });
        }
        assert!(matches!(after("PermissionRequest"), HookRequestKind::Permission { .. }), "still asked");
    }

    #[test]
    fn a_print_mode_session_has_nobody_to_wait_for() {
        let env = |attended: &'static str, entry: &'static str| {
            move |k: &str| {
                let v = if k == "CLAUDE_CODE_SESSION_ATTENDED" { attended } else { entry };
                (!v.is_empty()).then(|| v.to_string())
            }
        };
        assert!(one_shot(env("0", "claude-desktop")) && one_shot(env("", "sdk-cli")));
        assert!(!one_shot(env("1", "claude-desktop")) && !one_shot(env("", "cli")) && !one_shot(env("", "")));
    }
}
