use std::sync::mpsc;
use std::time::{Duration, Instant};

use jayos_core::model::{AgentKind, HookAnswer, HookRequestKind};
use jayos_hooks::client;
use jayos_hooks::protocol::{NoticeKind, Reply};
use jayos_hooks::server::{self, Incoming};

fn pipe_name(tag: &str) -> String {
    format!(r"\\.\pipe\jayos-test-{tag}-{}-{:x}", std::process::id(), Instant::now().elapsed().as_nanos() ^ 0x5eed)
}

fn run_with(agent: AgentKind, input: &[u8], name: &str) -> Option<String> {
    client::run_caller(&client::Caller::of(agent), input, name)
}

const BASH: &[u8] = br#"{"session_id":"s1","cwd":"C:\\p","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"ls"}}"#;

fn start(name: &str) -> mpsc::Receiver<Incoming> {
    server::start_on(name, server::READ_DEADLINE, || {}).expect("server")
}

fn allow(srv: mpsc::Receiver<Incoming>, times: usize) {
    std::thread::spawn(move || {
        for _ in 0..times {
            srv.recv().unwrap().responder.answer(Reply::Answer(HookAnswer::Allow));
        }
        std::thread::sleep(Duration::from_millis(500));
    });
}

fn serve_once(name: &str, reply: Option<Reply>) -> mpsc::Receiver<(jayos_core::model::HookRequest, jayos_hooks::protocol::RequestExtra, bool)> {
    let srv = start(name);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let Incoming { request, extra, responder } = srv.recv().unwrap();
        let waits = responder.waits();
        tx.send((request, extra, waits)).unwrap();
        match reply {
            Some(r) => responder.answer(r),
            None => drop(responder),
        }
        std::thread::sleep(Duration::from_millis(500));
    });
    rx
}

#[test]
fn no_server_exits_fast_and_silent() {
    let name = pipe_name("none");
    let t = Instant::now();
    let out = run_with(AgentKind::Claude, BASH, &name);
    let took = t.elapsed();
    assert!(out.is_none());
    assert!(took < Duration::from_millis(50), "took {took:?}");
}

#[test]
fn allow_round_trip() {
    let name = pipe_name("allow");
    let seen = serve_once(&name, Some(Reply::Answer(HookAnswer::Allow)));
    let out = run_with(AgentKind::Claude, BASH, &name).expect("output");
    assert_eq!(out, r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#);
    let (req, extra, waits) = seen.recv().unwrap();
    assert!(waits);
    assert_eq!(req.session, "s1");
    assert_eq!(extra.chain, client::ancestor_chain());
    assert!(matches!(req.kind, HookRequestKind::Permission { ref detail, .. } if detail == "ls"));
}

#[test]
fn deny_round_trip() {
    let name = pipe_name("deny");
    let _seen = serve_once(&name, Some(Reply::Answer(HookAnswer::Deny { message: Some("nope".into()) })));
    let out = run_with(AgentKind::Codex, BASH, &name).expect("output");
    assert!(out.contains(r#""behavior":"deny""#) && out.contains("nope"), "{out}");
}

#[test]
fn a_question_is_shown_and_the_turn_ends_at_once() {
    let name = pipe_name("cont");
    let seen = serve_once(&name, None);
    let dir = jayos_core::files::Temp::new("question");
    let log = dir.join("log.jsonl");
    let call = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"mcp__ccd_turn__wrap_up","input":{"ask":"Deploy it?","actions":[{"label":"Yes, deploy"},{"label":"Not now"}]}}]}}"#;
    std::fs::write(&log, call).unwrap();
    let stop = serde_json::json!({"session_id": "s", "hook_event_name": "Stop", "last_assistant_message": "Built. Deploy it?", "transcript_path": log}).to_string();
    assert!(run_with(AgentKind::Claude, stop.as_bytes(), &name).is_none());
    let (req, extra, waits) = seen.recv().unwrap();
    assert_eq!((waits, extra.notice_kind), (false, Some(NoticeKind::Ask)));
    assert_eq!(req.kind, HookRequestKind::Stop { last_message: "Deploy it?\n• Yes, deploy\n• Not now".into() });
}

#[test]
fn dropped_responder_means_terminal() {
    let name = pipe_name("drop");
    let _seen = serve_once(&name, None);
    let t = Instant::now();
    assert!(run_with(AgentKind::Claude, BASH, &name).is_none());
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn notice_is_delivered_without_waiting() {
    let name = pipe_name("note");
    let seen = serve_once(&name, None);
    let done = br#"{"session_id":"s","hook_event_name":"Stop","last_assistant_message":"All done."}"#;
    assert!(run_with(AgentKind::Codex, done, &name).is_none());
    let (req, extra, waits) = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!waits);
    assert_eq!(extra.notice_kind, Some(NoticeKind::Done));
    assert!(matches!(req.kind, HookRequestKind::Stop { .. }));
}

#[test]
fn responder_sees_client_leave() {
    let name = pipe_name("alive");
    let srv = start(&name);
    let input = client::parse_stdin(BASH).unwrap();
    let wire = client::map_input(AgentKind::Claude, &input).unwrap();
    let pipe = client::connect(&name, client::CONNECT_BUDGET).unwrap();
    let h = std::thread::spawn(move || client::exchange(pipe, &wire, Duration::from_millis(300)));
    let incoming = srv.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(incoming.responder.is_alive());
    assert!(h.join().unwrap().is_none());
    let t = Instant::now();
    while incoming.responder.is_alive() && t.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!incoming.responder.is_alive(), "card should go away once the hook is gone");
}

#[test]
fn second_server_on_same_name_fails() {
    let name = pipe_name("dup");
    let _a = start(&name);
    assert!(server::start_on(&name, server::READ_DEADLINE, || {}).is_err());
}

#[test]
fn several_clients_at_once() {
    let name = pipe_name("many");
    allow(start(&name), 5);
    let handles: Vec<_> = (0..5)
        .map(|_| {
            let name = name.clone();
            std::thread::spawn(move || run_with(AgentKind::Claude, BASH, &name))
        })
        .collect();
    for h in handles {
        assert!(h.join().unwrap().is_some());
    }
}

#[test]
fn scoped_allow_round_trip() {
    let name = pipe_name("scoped");
    let seen = serve_once(&name, Some(Reply::AllowWith(0)));
    let input = br#"{"session_id":"s1","cwd":"C:\\p","permission_mode":"default","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"echo OK"},"permission_suggestions":[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"echo OK *"}],"behavior":"allow","destination":"localSettings"}]}"#;
    let out = run_with(AgentKind::Claude, input, &name).expect("output");
    assert_eq!(
        out,
        r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow","updatedPermissions":[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"echo OK *"}],"behavior":"allow","destination":"localSettings"}]}}}"#
    );
    let (_, extra, _) = seen.recv().unwrap();
    assert_eq!(extra.allow_options.len(), 2, "the rule + switch to auto mode");
}

#[test]
fn deepseek_question_round_trip() {
    let name = pipe_name("dshq");
    let answers = std::collections::BTreeMap::from([("Which DB?".to_string(), "SQLite".to_string())]);
    let seen = serve_once(&name, Some(Reply::Questions(answers)));
    let input = br#"{"session_id":"d1","hook_event_name":"PreToolUse","tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Which DB?","options":[{"label":"Postgres"},{"label":"SQLite"}]}]}}"#;
    let caller = client::Caller::parse(&["dsh".to_string()]);
    let out = client::run_caller(&caller, input, &name).expect("output");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["hookSpecificOutput"]["updatedInput"]["answers"]["Which DB?"], "SQLite");
    let (req, _, waits) = seen.recv().unwrap();
    assert!(waits);
    assert_eq!(req.agent, AgentKind::DeepSeek);
}

#[test]
fn activity_is_handed_over_without_waiting() {
    let name = pipe_name("act");
    let seen = serve_once(&name, None);
    let input = br#"{"session_id":"s9","hook_event_name":"UserPromptSubmit","prompt":"hello","transcript_path":"C:\\t.jsonl"}"#;
    let caller = client::Caller::parse(&["claude".to_string(), "--name".to_string(), "Qoder".to_string()]);
    let t = Instant::now();
    assert!(client::run_caller(&caller, input, &name).is_none());
    assert!(t.elapsed() < Duration::from_secs(1));
    let (req, extra, waits) = seen.recv().unwrap();
    assert!(!waits);
    assert_eq!(req.agent, AgentKind::Other);
    assert_eq!((extra.tool_name.as_str(), extra.tool_id.as_str(), extra.transcript.as_str()), ("Qoder", "qoder", "C:\\t.jsonl"));
    assert_eq!(req.kind, HookRequestKind::Activity { event: "UserPromptSubmit".into(), text: "hello".into() });
}

#[test]
fn silent_client_is_cut_off_after_the_read_deadline() {
    use std::io::Read;
    let name = pipe_name("silent");
    let srv = server::start_on(&name, Duration::from_millis(300), || {}).unwrap();
    let mut silent = std::fs::OpenOptions::new().read(true).write(true).open(&name).unwrap();
    let t = Instant::now();
    let mut buf = [0u8; 8];
    let _ = silent.read(&mut buf);
    assert!(t.elapsed() < Duration::from_secs(5), "silent client was not cut off");
    assert!(srv.try_recv().is_err());
    allow(srv, 1);
    assert!(run_with(AgentKind::Claude, BASH, &name).is_some());
}
