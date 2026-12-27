use std::hash::{BuildHasher, Hasher, RandomState};
use std::path::Path;

use jayos_core::model::{AgentKind, HookRequest, HookRequestKind};
use serde_json::Value;

use super::{allow_options, presets};
use crate::protocol::{self, NoticeKind, Question, QuestionOption, RequestExtra, WireRequest};
use crate::text::{self, list, s};

pub(super) const QUESTION: &str = "AskUserQuestion";

pub fn parse_stdin(bytes: &[u8]) -> Option<Value> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    serde_json::from_slice(bytes).ok().filter(Value::is_object)
}

pub(super) fn wire(agent: AgentKind, input: &Value, kind: HookRequestKind, extra: RequestExtra) -> WireRequest {
    let part = || RandomState::new().build_hasher().finish();
    let session = s(input, if agent == AgentKind::Antigravity { "conversationId" } else { "session_id" });
    WireRequest {
        v: protocol::VERSION,
        wait: matches!(kind, HookRequestKind::Permission { .. }),
        request: HookRequest { id: format!("{:016x}{:016x}", part(), part()), agent, session: session.into(), cwd: s(input, "cwd").into(), kind },
        extra: RequestExtra { transcript: s(input, "transcript_path").into(), ..extra },
    }
}

fn notice(agent: AgentKind, input: &Value, notice: NoticeKind, kind: HookRequestKind) -> WireRequest {
    wire(agent, input, kind, RequestExtra { notice_kind: Some(notice), ..Default::default() })
}

fn stop(message: &str) -> HookRequestKind {
    HookRequestKind::Stop { last_message: text::keep_tail(message, text::NOTICE_MESSAGE_MAX) }
}

pub fn map_input(agent: AgentKind, input: &Value) -> Option<WireRequest> {
    if agent == AgentKind::Antigravity {
        return antigravity_stop(input);
    }
    let tool = s(input, "tool_name");
    let event = s(input, "hook_event_name");
    let activity = |text: &str| {
        let call = if event.contains("ToolUse") { stamp(input) } else { String::new() };
        let kind = HookRequestKind::Activity { event: event.into(), text: text.into() };
        Some(wire(agent, input, kind, RequestExtra { call, ..Default::default() }))
    };
    match event {
        "SessionEnd" => activity(s(input, "reason")),
        "SessionStart" => activity(s(input, "source")),
        "SubagentStart" | "SubagentStop" => activity(s(input, "agent_type")),
        "UserPromptSubmit" => activity(&text::keep_head(s(input, "prompt"), 300, false).0),
        "PreToolUse" if tool == QUESTION && matches!(agent, AgentKind::DeepSeek | AgentKind::Other) => {
            Some(permission(agent, input, tool)).filter(|w| !w.extra.questions.is_empty())
        }
        "PermissionRequest" => Some(permission(agent, input, tool)),
        "PreToolUse" | "PostToolUse" | "PostToolUseFailure" => activity(tool),
        "Stop" if s(input, "status") == "aborted" => activity(""),
        "Stop" if s(input, "status") == "error" => Some(notice(agent, input, NoticeKind::Failed, stop(s(input, "last_assistant_message")))),
        "Stop" => {
            if agent == AgentKind::Claude
                && let Some(question) = presets::read(Path::new(s(input, "transcript_path")))
            {
                return Some(notice(agent, input, NoticeKind::Ask, stop(&question)));
            }
            let message = s(input, "last_assistant_message");
            let kind = if text::ends_with_question(message) { NoticeKind::Ask } else { NoticeKind::Done };
            Some(notice(agent, input, kind, stop(message)))
        }
        "Notification" => {
            let message = s(input, "message");
            let lower = message.to_lowercase();
            let kind = match s(input, "notification_type") {
                "permission_prompt" => NoticeKind::Permission,
                "idle_prompt" => NoticeKind::Idle,
                "elicitation_dialog" | "elicitation_url_dialog" | "agent_needs_input" => NoticeKind::Input,
                "" if lower.contains("permission") => NoticeKind::Permission,
                "" if lower.contains("waiting for your input") || lower.contains("idle") => NoticeKind::Idle,
                _ => return None,
            };
            Some(notice(agent, input, kind, HookRequestKind::Notice { message: text::keep_tail(message, text::NOTICE_MESSAGE_MAX) }))
        }
        _ => None,
    }
}

fn stamp(input: &Value) -> String {
    let tool = s(input, "tool_name");
    if tool.is_empty() { String::new() } else { protocol::call_stamp(tool, &input["tool_input"]) }
}

fn antigravity_stop(input: &Value) -> Option<WireRequest> {
    if s(input, "hookEventName") != "Stop" || s(input, "terminationReason") == "USER_CANCELED" || input["fullyIdle"] == false {
        return None;
    }
    let error = s(input, "error");
    let mut wire = notice(AgentKind::Antigravity, input, if error.is_empty() { NoticeKind::Done } else { NoticeKind::Failed }, stop(error));
    wire.extra.note = text::keep_head(s(input, "lastUserInput"), 300, false).0;
    Some(wire)
}

const CONFIRMED_IN_APP: &[(&str, &str)] = &[
    ("computer-use", "request_access"),
    ("computer-use", "request_full_control"),
    ("computer-use", "request_teach_access"),
    ("browser", "request_access"),
    ("", "request_directory"),
    ("", "request_cowork_directory"),
    ("", "device_request_folder_access"),
    ("", "device_request_delete_permission"),
    ("", "allow_cowork_file_delete"),
    ("", "delete_artifact"),
    ("ccd_session", "delete_session"),
];

fn confirmed_in_app(agent: AgentKind, tool: &str) -> bool {
    let Some((server, name)) = tool.strip_prefix("mcp__").and_then(|t| t.rsplit_once("__")) else { return false };
    let server = server.to_lowercase();
    agent == AgentKind::Claude && CONFIRMED_IN_APP.iter().any(|(s, n)| *n == name && server.contains(s))
}

fn permission(agent: AgentKind, input: &Value, tool: &str) -> WireRequest {
    let sum = text::summarize(tool, &input["tool_input"]);
    let (detail, cut) = text::keep_head(&sum.detail, text::DETAIL_MAX, true);
    let truncated = cut || sum.too_deep;
    let in_app = confirmed_in_app(agent, tool);
    let rich = matches!(agent, AgentKind::Claude | AgentKind::Other);
    let can_always_allow = rich && list(input, "permission_suggestions").any(|x| !x.is_null());
    let offers = if rich && !truncated && !in_app && tool != QUESTION { allow_options(agent, input) } else { Vec::new() };
    let extra = RequestExtra {
        title: sum.title,
        note: text::keep_head(&sum.note, text::NOTE_MAX, false).0,
        truncated,
        in_app,
        mono: sum.mono,
        grants: if can_always_allow { text::format_grants(input) } else { Vec::new() },
        questions: if tool == QUESTION && agent != AgentKind::Codex { questions_of(&input["tool_input"]) } else { Vec::new() },
        call: stamp(input),
        allow_options: offers.into_iter().map(|(o, _)| o).collect(),
        ..Default::default()
    };
    wire(agent, input, HookRequestKind::Permission { tool: tool.into(), detail, can_always_allow }, extra)
}

fn questions_of(tool_input: &Value) -> Vec<Question> {
    let option = |o: &Value| QuestionOption { label: s(o, "label").into(), description: s(o, "description").into() };
    list(tool_input, "questions")
        .map(|q| Question {
            question: s(q, "question").into(),
            header: s(q, "header").into(),
            multi_select: q["multiSelect"] == true,
            options: list(q, "options").map(option).collect(),
        })
        .collect()
}

#[cfg(test)]
pub(in crate::client) mod tests {
    use super::*;
    use AgentKind::*;
    use crate::client::output::tests::{decision, out};
    use crate::client::{budget, register};
    use crate::protocol::Reply;
    use jayos_core::model::HookAnswer;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::time::Duration;

    pub(in crate::client) fn plan(agent: AgentKind, v: Value) -> Option<WireRequest> {
        map_input(agent, &v)
    }

    pub(in crate::client) fn call(event: &str, tool: &str, input: Value) -> Value {
        json!({"session_id": "s1", "cwd": "C:\\p", "transcript_path": "C:\\t.jsonl", "hook_event_name": event, "tool_name": tool, "tool_input": input})
    }

    pub(in crate::client) fn asked(question: &str, options: Value) -> Value {
        json!({"questions": [{"question": question, "header": "FW", "options": options, "multiSelect": false}]})
    }

    pub(in crate::client) fn bash_request(suggest: bool) -> Value {
        let mut v = call("PermissionRequest", "Bash", json!({"command": "rm -rf node_modules", "description": "Clean"}));
        if suggest {
            v["permission_suggestions"] = json!([{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "rm -rf node_modules"}], "behavior": "allow", "destination": "localSettings"}]);
        }
        v
    }

    #[test]
    fn parse_stdin_tolerates_bom_and_rejects_garbage() {
        assert!(parse_stdin(b"\xEF\xBB\xBF{\"a\":1}").is_some());
        assert!(parse_stdin(b"not json").is_none());
        assert!(parse_stdin(b"[1]").is_none());
        assert!(parse_stdin(b"").is_none());
    }

    #[test]
    fn claude_permission_mapping() {
        let p = plan(Claude, bash_request(true)).unwrap();
        assert!(p.wait);
        assert_eq!(p.request.session, "s1");
        assert_eq!(p.request.id.len(), 32);
        assert_eq!(
            p.request.kind,
            HookRequestKind::Permission { tool: "Bash".into(), detail: "rm -rf node_modules".into(), can_always_allow: true }
        );
        assert_eq!(p.extra.title, "Run a command");
        assert_eq!(p.extra.note, "Clean");
        assert_eq!(p.extra.grants, vec!["Rule (allow): Bash(rm -rf node_modules)  · localSettings"]);
        assert_eq!(budget(&p), Duration::from_secs(register::PERMISSION_TIMEOUT_SECS - 10));
        let p = plan(Codex, bash_request(true)).unwrap();
        assert!(matches!(p.request.kind, HookRequestKind::Permission { can_always_allow: false, .. }));
        assert!(p.extra.grants.is_empty());
    }

    #[test]
    fn long_detail_is_cut_and_flagged() {
        let mut v = bash_request(false);
        v["tool_input"]["command"] = Value::String("x".repeat(text::DETAIL_MAX + 5));
        let p = plan(Claude, v).unwrap();
        assert!(p.extra.truncated);
        let mut deep = json!(0);
        for _ in 0..110 {
            deep = json!([deep]);
        }
        let cut = |q: Value| plan(Claude, call("PermissionRequest", "mcp__db__query", json!({"q": q}))).unwrap().extra.truncated;
        assert!(cut(deep) && !cut(json!([1])));

        let del = |agent, tool: &str| {
            let mut v = call("PermissionRequest", tool, json!({"slug": "x"}));
            v["permission_suggestions"] = json!([{"type": "addRules", "rules": [{"toolName": tool}], "behavior": "allow", "destination": "localSettings"}]);
            plan(agent, v).unwrap().extra
        };
        let x = del(Claude, "mcp__claude-artifacts__delete_artifact");
        assert!(x.in_app && x.allow_options.is_empty());
        for tool in ["mcp__computer-use__request_access", "mcp__Claude_Browser__request_access", "mcp__ccd_directory__request_directory", "mcp__ccd_session_mgmt__delete_session"] {
            assert!(del(Claude, tool).in_app, "{tool}");
        }
        for tool in ["mcp__db__delete_row", "mcp__vpn__request_access", "mcp__computer-use__screenshot", "Bash", "PowerShell"] {
            assert!(!del(Claude, tool).in_app, "{tool}");
        }
        assert!(!del(Codex, "mcp__claude-artifacts__delete_artifact").in_app);
    }

    #[test]
    fn ask_user_question_mapping() {
        let v = call("PermissionRequest", QUESTION, asked("Which framework?", json!([{"label": "React", "description": "lib"}, {"label": "Vue"}])));
        let p = plan(Claude, v.clone()).unwrap();
        let q = &p.extra.questions;
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].question, "Which framework?");
        assert_eq!(q[0].options[1].label, "Vue");
        assert!(plan(Codex, v).unwrap().extra.questions.is_empty());
    }

    #[test]
    fn stop_mapping() {
        let stop = |msg: &str| json!({"session_id": "s", "hook_event_name": "Stop", "last_assistant_message": msg, "stop_hook_active": true});
        let done = plan(Claude, stop("All tests pass.")).unwrap();
        assert!(!done.wait);
        assert_eq!(done.extra.notice_kind, Some(NoticeKind::Done));
        assert!(matches!(done.request.kind, HookRequestKind::Stop { .. }));

        for (agent, question) in [(Claude, "Shall I run the migration now?"), (Codex, "Use Postgres or SQLite?")] {
            let ask = plan(agent, stop(question)).unwrap();
            assert!(!ask.wait, "no answers offered: only told");
            assert_eq!(ask.extra.notice_kind, Some(NoticeKind::Ask));
        }

        let dir = jayos_core::files::Temp::new("presets");
        let log = dir.join("log.jsonl");
        let call = json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "mcp__ccd_turn__wrap_up",
            "input": {"ask": "Delete it?", "actions": [{"label": "Keep"}, {"label": "Delete"}]}}]}});
        std::fs::write(&log, call.to_string()).unwrap();
        let mut v = stop("Moved. Delete it?");
        v["transcript_path"] = json!(log);
        let p = plan(Claude, v.clone()).unwrap();
        assert_eq!((p.wait, p.extra.notice_kind), (false, Some(NoticeKind::Ask)), "answered in its own window");
        assert_eq!(p.request.kind, HookRequestKind::Stop { last_message: "Delete it?\n• Keep\n• Delete".into() });
    }

    #[test]
    fn notification_mapping() {
        for (kind, message, want) in [
            ("idle_prompt", "Claude is waiting for your input", Some(NoticeKind::Idle)),
            ("permission_prompt", "x", Some(NoticeKind::Permission)),
            ("elicitation_dialog", "x", Some(NoticeKind::Input)),
            ("auth_success", "x", None),
            ("", "Claude needs your permission to use Bash", Some(NoticeKind::Permission)),
        ] {
            let v = json!({"hook_event_name": "Notification", "notification_type": kind, "message": message});
            assert_eq!(plan(Claude, v).and_then(|w| w.extra.notice_kind), want, "{kind} {message}");
        }
        assert!(plan(Claude, json!({"hook_event_name": "PreCompact"})).is_none());
    }

    #[test]
    fn antigravity_mapping() {
        let stop = |reason: &str, idle: bool| json!({"hookEventName": "Stop", "conversationId": "c1", "terminationReason": reason, "fullyIdle": idle, "lastUserInput": "fix the test"});
        let s = plan(Antigravity, stop("NO_TOOL_CALL", true)).unwrap();
        assert!(!s.wait);
        assert_eq!(s.request.session, "c1");
        assert_eq!(s.extra.notice_kind, Some(NoticeKind::Done));
        assert_eq!(s.extra.note, "fix the test");
        assert!(plan(Antigravity, stop("USER_CANCELED", true)).is_none());
        assert!(plan(Antigravity, stop("NO_TOOL_CALL", false)).is_none());
    }

    fn activity_of(p: &WireRequest) -> (&str, &str) {
        match &p.request.kind {
            HookRequestKind::Activity { event, text } => (event.as_str(), text.as_str()),
            k => panic!("not activity: {k:?}"),
        }
    }

    #[test]
    fn session_activity_mapping() {
        let mut v = call("UserPromptSubmit", "", Value::Null);
        v["prompt"] = json!("Fix the build");
        let p = plan(Claude, v).unwrap();
        assert!(!p.wait);
        assert_eq!(activity_of(&p), ("UserPromptSubmit", "Fix the build"));
        assert_eq!(p.extra.transcript, "C:\\t.jsonl");
        let ls = || json!({"command": "ls", "description": "list"});
        let question = asked("Which?", json!([{"label": "A"}]));
        for (event, tool, input) in [
            ("SessionStart", "", Value::Null),
            ("SubagentStart", "", Value::Null),
            ("SubagentStop", "", Value::Null),
            ("SessionEnd", "", Value::Null),
            ("PostToolUse", "Bash", ls()),
            ("PreToolUse", QUESTION, question),
        ] {
            let v = call(event, tool, input);
            assert_eq!(activity_of(&plan(Claude, v.clone()).unwrap()), (event, tool));
            assert!(out(Claude, &v, Reply::Answer(HookAnswer::Allow)).is_none());
        }
        for event in ["PostToolUse", "PermissionRequest"] {
            assert_eq!(plan(Claude, call(event, "Bash", ls())).unwrap().extra.call, protocol::call_stamp("Bash", &ls()));
        }
    }

    #[test]
    fn deepseek_harness_plugin_events() {
        let perm = call("PermissionRequest", "bash", json!({"command": "npm test", "description": "run tests"}));
        let p = plan(DeepSeek, perm.clone()).unwrap();
        assert_eq!((p.extra.title.as_str(), p.extra.note.as_str()), ("Run a command", "run tests"));
        assert!(p.wait && p.extra.allow_options.is_empty() && p.extra.grants.is_empty());
        assert_eq!(p.request.agent, DeepSeek);
        assert_eq!(decision(DeepSeek, &perm, Reply::Answer(HookAnswer::Allow))["behavior"], "allow");
        assert_eq!(decision(DeepSeek, &perm, Reply::Answer(HookAnswer::Deny { message: None }))["behavior"], "deny");
        assert!(out(DeepSeek, &perm, Reply::Answer(HookAnswer::InTerminal)).is_none(), "the plugin then shows its own card");

        let q = call("PreToolUse", QUESTION, asked("Which DB?", json!([{"label": "Postgres"}, {"label": "SQLite"}])));
        let p = plan(DeepSeek, q.clone()).unwrap();
        assert!(p.wait);
        assert_eq!(p.extra.questions[0].options[1].label, "SQLite");
        let o = out(DeepSeek, &q, Reply::Questions(BTreeMap::from([("Which DB?".to_string(), "SQLite".to_string())]))).unwrap();
        assert_eq!(o["hookSpecificOutput"]["updatedInput"]["answers"], json!({"Which DB?": "SQLite"}));
        assert_eq!(o["hookSpecificOutput"]["updatedInput"]["questions"], q["tool_input"]["questions"]);
        assert!(out(DeepSeek, &q, Reply::Answer(HookAnswer::InTerminal)).is_none());

        for (message, kind) in [("All done.", NoticeKind::Done), ("Shall I deploy it?", NoticeKind::Ask)] {
            let told = plan(DeepSeek, json!({"hook_event_name": "Stop", "last_assistant_message": message})).unwrap();
            assert_eq!((told.wait, told.extra.notice_kind), (false, Some(kind)));
        }
        assert_eq!(activity_of(&plan(DeepSeek, json!({"hook_event_name": "Stop", "status": "aborted"})).unwrap()).0, "Stop");
        let failed = plan(DeepSeek, json!({"hook_event_name": "Stop", "status": "error", "last_assistant_message": "no network?"})).unwrap();
        assert_eq!(failed.extra.notice_kind, Some(NoticeKind::Failed));
    }
}
