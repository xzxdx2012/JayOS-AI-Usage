use jayos_core::model::{AgentKind, HookRequestKind};
use serde_json::json;

use super::*;
use crate::protocol::{NoticeKind, RequestExtra, WireRequest};
use crate::text;

pub fn report(args: &[String]) -> i32 {
    let Some(mut wire) = report_request(args) else { return 2 };
    wire.extra.chain = ancestor_chain();
    tell(&wire, crate::pipe_name());
    0
}

pub fn report_request(args: &[String]) -> Option<WireRequest> {
    let name = flag(args, "--name").or_else(|| flag(args, "--tool"))?.trim().to_string();
    let id = id_flag(args, &name);
    if id.is_empty() {
        return None;
    }
    let state = flag(args, "--state")?.trim().to_ascii_lowercase();
    let state = match state.as_str() {
        "approval" | "question" => "waiting",
        s @ ("started" | "working" | "waiting" | "done" | "idle" | "ended") => s,
        _ => return None,
    };
    let session = flag(args, "--session").filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "main".into());
    let cwd = flag(args, "--cwd").or_else(|| flag(args, "--project")).unwrap_or_default();
    let title = text::keep_head(&flag(args, "--title").unwrap_or_default(), 300, false).0;
    let message = text::keep_tail(&flag(args, "--message").unwrap_or_default(), text::NOTICE_MESSAGE_MAX);
    let mut extra = RequestExtra { tool_name: name, tool_id: id, ..Default::default() };
    let kind = if state == "done" {
        extra.notice_kind = Some(NoticeKind::Done);
        HookRequestKind::Stop { last_message: message }
    } else {
        HookRequestKind::Activity { event: format!("report:{state}"), text: title }
    };
    Some(wire(AgentKind::Other, &json!({ "session_id": session, "cwd": cwd }), kind, extra))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::map::tests::{asked, call, plan};

    #[test]
    fn generic_adapter_and_report() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let c = Caller::parse(&args(&["claude", "--name", "Qoder CN"]));
        assert_eq!(c, Caller { agent: AgentKind::Other, name: "Qoder CN".into(), id: "qoder-cn".into() });
        assert_eq!(Caller::parse(&args(&["claude", "--name=Tool", "--id", "my_tool"])).id, "my-tool");
        assert_eq!(Caller::parse(&args(&["claude"])).agent, AgentKind::Claude);
        assert_eq!(Caller::parse(&args(&["dsh"])).agent, AgentKind::DeepSeek);
        assert_eq!(Caller::parse(&args(&["codex", "--name", "X"])).agent, AgentKind::Codex, "a name does not change Codex");
        assert_eq!(tool_id("  Kimi  Code!! "), "kimi-code");

        let q = call("PreToolUse", QUESTION, asked("Q?", json!([{"label": "A"}])));
        assert_eq!(plan(AgentKind::Other, q).unwrap().extra.questions[0].question, "Q?");

        let r = report_request(&args(&["--name", "My Tool", "--state", "working", "--session", "42", "--cwd", "C:\\w", "--title", "Build it"])).unwrap();
        assert!(!r.wait);
        assert_eq!((r.request.agent, r.request.session.as_str(), r.request.cwd.as_str()), (AgentKind::Other, "42", "C:\\w"));
        assert_eq!(r.request.kind, HookRequestKind::Activity { event: "report:working".into(), text: "Build it".into() });
        assert_eq!((r.extra.tool_name.as_str(), r.extra.tool_id.as_str()), ("My Tool", "my-tool"));
        let d = report_request(&args(&["--tool", "T", "--state", "done", "--message", "Finished."])).unwrap();
        assert_eq!(d.request.kind, HookRequestKind::Stop { last_message: "Finished.".into() });
        assert_eq!((d.request.session.as_str(), d.extra.notice_kind), ("main", Some(NoticeKind::Done)));
        assert_eq!(report_request(&args(&["--name", "T", "--state", "approval"])).unwrap().request.kind, HookRequestKind::Activity { event: "report:waiting".into(), text: String::new() });
        assert!(report_request(&args(&["--name", "T", "--state", "dancing"])).is_none());
        assert!(report_request(&args(&["--state", "working"])).is_none());
        assert!(report_request(&args(&["--name", "!!", "--state", "working"])).is_none());
    }
}
