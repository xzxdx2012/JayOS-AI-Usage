use jayos_core::model::{AgentKind, HookAnswer, HookRequestKind};
use serde_json::{Value, json};

use super::map::QUESTION;
use crate::protocol::{AllowKind, AllowOption, Reply, Scope, WireRequest};
use crate::text::{self, list, s};

pub fn render_output(input: &Value, wire: &WireRequest, reply: &Reply) -> Option<String> {
    let HookRequestKind::Permission { tool, .. } = &wire.request.kind else { return None };
    let agent = wire.request.agent;
    let before = s(input, "hook_event_name") == "PreToolUse";
    let decision = match reply {
        Reply::Questions(answers) if tool == QUESTION && agent != AgentKind::Codex => {
            let mut updated = input["tool_input"].clone();
            updated["answers"] = json!(answers);
            if before {
                return Some(json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "allow", "updatedInput": updated}}).to_string());
            }
            json!({"behavior": "allow", "updatedInput": updated})
        }
        _ if before => return None,
        Reply::Answer(HookAnswer::Deny { message }) => {
            let why = message.as_deref().filter(|m| !m.trim().is_empty()).unwrap_or("The user declined this in JayOS AI Usage.");
            json!({"behavior": "deny", "message": why})
        }
        Reply::Answer(HookAnswer::Allow | HookAnswer::AllowAlways) | Reply::AllowWith(_) if tool != QUESTION => {
            let mut d = json!({"behavior": "allow"});
            if tool == "ExitPlanMode" && agent == AgentKind::Claude {
                d["updatedInput"] = input["tool_input"].clone();
            }
            let kept: Vec<Value> = match reply {
                Reply::AllowWith(i) => allow_options(agent, input).into_iter().skip(*i as usize).take(1).map(|(_, entry)| entry).collect(),
                Reply::Answer(HookAnswer::AllowAlways) => list(input, "permission_suggestions").filter(|x| !x.is_null()).cloned().collect(),
                _ => Vec::new(),
            };
            if matches!(agent, AgentKind::Claude | AgentKind::Other) && !kept.is_empty() {
                d["updatedPermissions"] = Value::Array(kept);
            }
            d
        }
        _ => return None,
    };
    Some(json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": decision}}).to_string())
}

pub fn allow_options(agent: AgentKind, input: &Value) -> Vec<(AllowOption, Value)> {
    let mut out: Vec<(AllowOption, Value)> = Vec::new();
    for sug in list(input, "permission_suggestions") {
        let Some(scope) = Scope::from_destination(s(sug, "destination")) else { continue };
        let (kind, what) = match s(sug, "type") {
            "addRules" if sug["behavior"].as_str().unwrap_or("allow") == "allow" => {
                let rules = list(sug, "rules").filter(|r| !s(r, "toolName").is_empty()).map(|r| match (s(r, "toolName"), s(r, "ruleContent")) {
                    ("Bash" | "PowerShell", c) if !c.is_empty() => c.to_string(),
                    _ => text::rule(r),
                });
                (AllowKind::Rule, rules.collect::<Vec<_>>().join(", "))
            }
            "addDirectories" => (AllowKind::Folder, list(sug, "directories").filter_map(Value::as_str).collect::<Vec<_>>().join(", ")),
            "setMode" => (AllowKind::Mode, s(sug, "mode").to_string()),
            _ => continue,
        };
        let option = AllowOption { kind, what, scope };
        if !option.what.is_empty() && out.iter().all(|(o, _)| *o != option) {
            out.push((option, sug.clone()));
        }
    }
    if agent == AgentKind::Claude
        && matches!(s(input, "permission_mode"), "default" | "acceptEdits")
        && out.iter().all(|(o, _)| o.kind != AllowKind::Mode || o.what != "auto")
    {
        let auto = AllowOption { kind: AllowKind::Mode, what: "auto".into(), scope: Scope::Session };
        out.push((auto, json!({"type": "setMode", "mode": "auto", "destination": "session"})));
    }
    out
}

#[cfg(test)]
pub(in crate::client) mod tests {
    use super::*;
    use AgentKind::*;
    use crate::client::map::map_input;
    use crate::client::map::tests::{asked, bash_request, call, plan};
    use std::collections::BTreeMap;

    pub(in crate::client) fn out(agent: AgentKind, v: &Value, reply: Reply) -> Option<Value> {
        let p = map_input(agent, v).expect("plan");
        render_output(v, &p, &reply).map(|s| serde_json::from_str(&s).unwrap())
    }

    pub(in crate::client) fn decision(agent: AgentKind, v: &Value, reply: Reply) -> Value {
        out(agent, v, reply).unwrap()["hookSpecificOutput"]["decision"].clone()
    }

    #[test]
    fn permission_outputs() {
        let v = bash_request(true);
        assert_eq!(
            out(Claude, &v, Reply::Answer(HookAnswer::Allow)).unwrap(),
            json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "allow"}}})
        );
        assert_eq!(decision(Claude, &v, Reply::Answer(HookAnswer::AllowAlways))["updatedPermissions"], v["permission_suggestions"]);
        assert_eq!(decision(Codex, &v, Reply::Answer(HookAnswer::AllowAlways)), json!({"behavior": "allow"}));
        assert_eq!(
            out(Claude, &v, Reply::Answer(HookAnswer::Deny { message: Some("not now".into()) })).unwrap()["hookSpecificOutput"]["decision"],
            json!({"behavior": "deny", "message": "not now"})
        );
        assert!(out(Claude, &v, Reply::Answer(HookAnswer::InTerminal)).is_none());

        let plan_req = call("PermissionRequest", "ExitPlanMode", json!({"plan": "1. do it"}));
        assert_eq!(
            decision(Claude, &plan_req, Reply::Answer(HookAnswer::Allow)),
            json!({"behavior": "allow", "updatedInput": {"plan": "1. do it"}})
        );

        let q = call("PermissionRequest", QUESTION, asked("Which?", json!([{"label": "A"}])));
        assert!(out(Claude, &q, Reply::Answer(HookAnswer::Allow)).is_none(), "bare allow would skip the questions");
        let answers = BTreeMap::from([("Which?".to_string(), "A".to_string())]);
        let updated = decision(Claude, &q, Reply::Questions(answers.clone()))["updatedInput"].clone();
        assert_eq!((&updated["answers"], &updated["questions"]), (&json!({"Which?": "A"}), &q["tool_input"]["questions"]));
        assert!(out(Codex, &q, Reply::Questions(answers)).is_none());
    }

    #[test]
    fn stop_outputs() {
        let done = json!({"session_id": "s", "hook_event_name": "Stop", "last_assistant_message": "Done."});
        assert!(out(Claude, &done, Reply::Answer(HookAnswer::Allow)).is_none());
    }

    #[test]
    fn scoped_allow_options_and_answers() {
        let v = json!({
            "session_id": "s", "cwd": "D:\\proj", "permission_mode": "default", "hook_event_name": "PermissionRequest",
            "tool_name": "Bash", "tool_input": {"command": "echo OK"},
            "permission_suggestions": [
                {"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "echo OK *"}], "behavior": "allow", "destination": "localSettings"},
                {"type": "addDirectories", "directories": ["D:\\data"], "destination": "session"},
                {"type": "addRules", "rules": [{"toolName": "mcp__db__query"}], "behavior": "allow", "destination": "userSettings"},
                {"type": "setMode", "mode": "acceptEdits", "destination": "session"},
                {"type": "removeRules", "rules": [{"toolName": "Bash"}], "behavior": "deny", "destination": "session"},
                {"type": "addRules", "rules": [{"toolName": "Read", "ruleContent": "//etc/**"}], "behavior": "deny", "destination": "session"},
                {"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "x"}], "behavior": "allow", "destination": "nowhere"}
            ]
        });
        let p = plan(Claude, v.clone()).unwrap();
        let o = &p.extra.allow_options;
        let shown: Vec<(AllowKind, &str, Scope)> = o.iter().map(|x| (x.kind, x.what.as_str(), x.scope)).collect();
        assert_eq!(
            shown,
            vec![
                (AllowKind::Rule, "echo OK *", Scope::Project),
                (AllowKind::Folder, "D:\\data", Scope::Session),
                (AllowKind::Rule, "mcp__db__query", Scope::User),
                (AllowKind::Mode, "acceptEdits", Scope::Session),
                (AllowKind::Mode, "auto", Scope::Session),
            ]
        );
        let pick = |i: u32| decision(Claude, &v, Reply::AllowWith(i)).clone();
        assert_eq!(pick(0), json!({"behavior": "allow", "updatedPermissions": [v["permission_suggestions"][0]]}));
        assert_eq!(pick(1)["updatedPermissions"], json!([v["permission_suggestions"][1]]));
        assert_eq!(pick(4)["updatedPermissions"], json!([{"type": "setMode", "mode": "auto", "destination": "session"}]));
        assert_eq!(pick(9), json!({"behavior": "allow"}), "unknown index: plain allow");
        let mut plan_mode = v.clone();
        plan_mode["permission_mode"] = json!("plan");
        assert!(!plan(Claude, plan_mode).unwrap().extra.allow_options.iter().any(|o| o.what == "auto"));
        assert!(plan(Codex, v.clone()).unwrap().extra.allow_options.is_empty());
        assert_eq!(decision(Codex, &v, Reply::AllowWith(0)), json!({"behavior": "allow"}));
        let mut long = v.clone();
        long["tool_input"]["command"] = Value::String("x".repeat(text::DETAIL_MAX + 5));
        assert!(plan(Claude, long).unwrap().extra.allow_options.is_empty());
    }
}
