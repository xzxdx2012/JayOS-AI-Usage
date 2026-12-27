use serde_json::Value;

pub const DETAIL_MAX: usize = 20_000;
pub const NOTE_MAX: usize = 20_000;
pub const NOTICE_MESSAGE_MAX: usize = 4_000;
pub const JSON_DEPTH_MAX: usize = 100;

fn json_depth(v: &Value) -> usize {
    match v {
        Value::Array(a) => 1 + a.iter().map(json_depth).max().unwrap_or(0),
        Value::Object(o) => 1 + o.values().map(json_depth).max().unwrap_or(0),
        _ => 0,
    }
}

pub fn last_paragraph(text: &str, joint: &str, counts: impl Fn(&str) -> bool) -> String {
    let mut t = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("```")
        && let Some((_, next)) = after.split_once("```")
    {
        t.push_str(before);
        t.push(' ');
        rest = next;
    }
    t.push_str(rest);
    let lines: Vec<&str> = t.trim().lines().collect();
    let said = |p: &[&str]| p.iter().filter(|l| counts(l)).copied().collect::<Vec<_>>().join(joint).trim().to_string();
    lines.split(|l| l.trim().is_empty()).rev().map(said).find(|p| !p.is_empty()).unwrap_or_default()
}

fn last_sentence(paragraph: &str) -> &str {
    let p = paragraph.trim().trim_end_matches(['*', '_', '`', ')', '）', ' ', '"', '”', '\'']);
    p.split_inclusive(['.', '!', '?', '。', '！', '？']).map(str::trim).rfind(|s| !s.is_empty()).unwrap_or("")
}

pub fn ends_with_question(text: &str) -> bool {
    let said = last_paragraph(text, " ", |l| !l.trim_start().starts_with('>'));
    last_sentence(&said).ends_with(['?', '？', '吗', '呢', '吧'])
}

pub fn keep_tail(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let tail: String = text.chars().skip(count - max_chars).collect();
    format!("[…] {tail}")
}

pub fn keep_head(text: &str, max_chars: usize, marker: bool) -> (String, bool) {
    let count = text.chars().count();
    if count <= max_chars {
        return (text.to_string(), false);
    }
    let head: String = text.chars().take(max_chars).collect();
    let cut = if marker { format!("\n\n[… {} more characters not shown]", count - max_chars) } else { " […]".into() };
    (head + &cut, true)
}

pub fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

pub fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
    v[key].as_array().into_iter().flatten()
}

fn str_or_join(v: &Value, sep: &str) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(|x| x.as_str().map_or_else(|| x.to_string(), String::from)).collect::<Vec<_>>().join(sep),
        _ => String::new(),
    }
}

fn diff(old: &str, new: &str) -> String {
    let marked = |sign: char, text: &str| text.lines().map(|l| format!("{sign} {l}\n")).collect::<String>();
    (marked('-', old) + &marked('+', new)).trim_end().to_string()
}

pub struct Summary {
    pub title: String,
    pub detail: String,
    pub note: String,
    pub mono: bool,
    pub too_deep: bool,
}

pub fn summarize(tool: &str, input: &Value) -> Summary {
    let get = |key: &str| s(input, key);
    let every = |e: &Value| if e["replace_all"] == true { "   (every occurrence)" } else { "" };
    let either = |a: String, b: String| if a.is_empty() { b } else { a };
    let mut note = String::new();
    let mut too_deep = false;
    let (title, detail, mono) = match tool {
        "Bash" | "bash" | "PowerShell" | "shell" | "local_shell" | "exec_command" | "unified_exec" => {
            note = [get("justification"), get("description")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n");
            ("Run a command", either(str_or_join(&input["command"], " "), get("cmd").into()), true)
        }
        "run_command" => {
            note = get("toolSummary").into();
            ("Run a command", get("CommandLine").into(), true)
        }
        "apply_patch" => ("Edit files", either(str_or_join(&input["command"], "\n"), str_or_join(&input["input"], "\n")), true),
        "Edit" => ("Edit a file", format!("{}{}\n\n{}", get("file_path"), every(input), diff(get("old_string"), get("new_string"))), true),
        "MultiEdit" => {
            let edits = list(input, "edits").enumerate();
            let each = edits.map(|(i, e)| format!("\n\n@@ change {}{}\n\n{}", i + 1, every(e), diff(s(e, "old_string"), s(e, "new_string"))));
            ("Edit a file", get("file_path").to_string() + &each.collect::<String>(), true)
        }
        "edit_file" => ("Edit a file", format!("{}\n\n{}", get("Path"), diff(get("Target"), get("Replacement"))), true),
        "NotebookEdit" => {
            let text = format!("{}   cell {}   {}\n\n{}", get("notebook_path"), get("cell_id"), get("edit_mode"), diff("", get("new_source")));
            ("Edit a file", text.trim().to_string(), true)
        }
        "Write" => ("Write a file", format!("{}\n\n{}", get("file_path"), get("content")), true),
        "write_file" => ("Write a file", format!("{}\n\n{}", get("Path"), get("Content")), true),
        "Read" => ("Read a file", get("file_path").into(), false),
        "read_file" => ("Read a file", get("Path").into(), false),
        "WebFetch" => ("Open a web page", get("url").into(), false),
        "WebSearch" | "search_web" => ("Search the web", get("query").into(), false),
        "ExitPlanMode" => ("Approve the plan", get("plan").into(), false),
        "AskUserQuestion" => ("Answer a question", String::new(), false),
        _ => match app_ask(tool, input) {
            Some((title, detail)) => {
                note = get("reason").into();
                (title, detail, false)
            }
            None => {
                too_deep = json_depth(input) > JSON_DEPTH_MAX;
                (&*format!("Use {}", tool.trim_start_matches("mcp__").replace("__", " · ")), input.to_string(), true)
            }
        },
    };
    Summary { title: title.into(), detail, note, mono, too_deep }
}

fn app_ask(tool: &str, input: &Value) -> Option<(&'static str, String)> {
    let (server, name) = tool.strip_prefix("mcp__")?.rsplit_once("__")?;
    let named = |key: &str| {
        let one = |v: &Value| v.as_str().or_else(|| v["displayName"].as_str()).map(String::from);
        match &input[key] {
            Value::Array(a) => a.iter().filter_map(one).collect::<Vec<_>>().join("\n"),
            v => one(v).unwrap_or_default(),
        }
    };
    Some(match name {
        "request_access" if server == "computer-use" => ("Use your screen", named("apps")),
        "request_access" if server.to_lowercase().contains("browser") => ("Open a website", named("url")),
        "request_directory" | "request_cowork_directory" => ("Use a folder", named("path")),
        "delete_artifact" => ("Delete a web page", named("slug")),
        _ => return None,
    })
}

pub fn rule(r: &Value) -> String {
    match (s(r, "toolName"), s(r, "ruleContent")) {
        (tool, "") => tool.into(),
        (tool, content) => format!("{tool}({content})"),
    }
}

pub fn format_grants(input: &Value) -> Vec<String> {
    let line = |sug: &Value| {
        let kind = s(sug, "type");
        let what = match kind {
            "addRules" | "replaceRules" | "removeRules" => {
                let label = match kind {
                    "addRules" => "Rule",
                    "replaceRules" => "Replace rules",
                    _ => "Remove rule",
                };
                format!("{label} ({}): {}", s(sug, "behavior"), list(sug, "rules").map(rule).collect::<Vec<_>>().join(", "))
            }
            "setMode" => format!("Permission mode: {}", s(sug, "mode")),
            "addDirectories" => format!("Folder access: {}", str_or_join(&sug["directories"], ", ")),
            "removeDirectories" => format!("Remove folder access: {}", str_or_join(&sug["directories"], ", ")),
            other => other.to_string(),
        };
        match s(sug, "destination") {
            "" => what,
            dest => format!("{what}  · {dest}"),
        }
    };
    list(input, "permission_suggestions").map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn question_detection() {
        assert!(ends_with_question("Done the refactor.\n\nShall I run the tests?"));
        assert!(ends_with_question("改好了。\n\n要我继续吗"));
        assert!(ends_with_question("要继续吗？"));
        assert!(!ends_with_question("All done. Tests pass."));
        assert!(!ends_with_question("Run this:\n\n```\nok?\n```"));
        assert!(!ends_with_question("Done.\n\n> Should I?\nAll good."));
        assert!(ends_with_question("**Shall I continue?**"));
        assert!(!ends_with_question(""));
    }

    #[test]
    fn last_sentence_splits() {
        assert_eq!(last_sentence("First. Second! Third?"), "Third?");
        assert_eq!(last_sentence("第一句。第二句？"), "第二句？");
    }

    #[test]
    fn tails_and_heads() {
        assert_eq!(keep_tail("abcdef", 3), "[…] def");
        assert_eq!(keep_tail("abc", 3), "abc");
        let (h, cut) = keep_head("abcdef", 3, false);
        assert!(cut && h == "abc […]");
    }

    #[test]
    fn summaries() {
        let s1 = summarize("Bash", &json!({"command": "ls -la", "description": "List files"}));
        assert_eq!((s1.title.as_str(), s1.detail.as_str(), s1.note.as_str(), s1.mono), ("Run a command", "ls -la", "List files", true));
        let s2 = summarize("shell", &json!({"command": ["git", "status"], "justification": "check"}));
        assert_eq!(s2.detail, "git status");
        let s3 = summarize("run_command", &json!({"CommandLine": "npm test"}));
        assert_eq!(s3.detail, "npm test");
        let s4 = summarize("Edit", &json!({"file_path": "a.rs", "old_string": "x", "new_string": "y"}));
        assert_eq!(s4.detail, "a.rs\n\n- x\n+ y");
        let s5 = summarize("mcp__github__create_issue", &json!({"title": "t"}));
        assert_eq!(s5.title, "Use github · create_issue");
        let s6 = summarize("mcp__computer-use__request_access", &json!({"apps": ["Notepad", "Paint"], "reason": "to draw"}));
        assert_eq!((s6.title.as_str(), s6.detail.as_str(), s6.note.as_str(), s6.mono), ("Use your screen", "Notepad\nPaint", "to draw", false));
    }

    #[test]
    fn grants() {
        let grants = |v: Value| format_grants(&json!({"permission_suggestions": v}));
        let g = grants(json!([
            {"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "npm test"}], "behavior": "allow", "destination": "localSettings"},
            {"type": "setMode", "mode": "acceptEdits", "destination": "session"}
        ]));
        assert_eq!(g, vec!["Rule (allow): Bash(npm test)  · localSettings", "Permission mode: acceptEdits  · session"]);
        let d = grants(json!([
            {"type": "addDirectories", "directories": ["C:\\a", "C:\\b"]},
            {"type": "removeDirectories", "directories": ["C:\\c"], "destination": "session"}
        ]));
        assert_eq!(d, vec!["Folder access: C:\\a, C:\\b", "Remove folder access: C:\\c  · session"]);
    }

    #[test]
    fn json_depth_and_too_deep_inputs() {
        assert_eq!(json_depth(&json!(1)), 0);
        assert_eq!(json_depth(&json!({"a": [1, {"b": 2}]})), 3);
        let mut deep = json!(0);
        for _ in 0..120 {
            deep = json!([deep]);
        }
        assert!(json_depth(&deep) > JSON_DEPTH_MAX);
        assert!(summarize("mcp__x__y", &json!({"v": deep})).too_deep);
        let mut ok = json!(0);
        for _ in 0..99 {
            ok = json!([ok]);
        }
        assert!(!summarize("mcp__x__y", &ok).too_deep, "exactly 99 + the value itself is fine");
    }
}
