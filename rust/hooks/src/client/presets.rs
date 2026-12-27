use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::Value;

const TOOL: &str = "mcp__ccd_turn__wrap_up";
const TAIL: u64 = 512 * 1024;
const QUESTION_MAX: usize = 300;
const LABEL_MAX: usize = 40;
const ANSWERS_MAX: usize = 3;

pub fn read(transcript: &Path) -> Option<String> {
    let mut f = std::fs::File::open(transcript).ok()?;
    f.seek(SeekFrom::Start(f.metadata().ok()?.len().saturating_sub(TAIL))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    find(&String::from_utf8_lossy(&buf))
}

fn find(tail: &str) -> Option<String> {
    for line in tail.lines().rev() {
        let ours = line.contains(TOOL);
        if !ours && !line.contains("\"user\"") && !line.contains("stop_hook_summary") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if v["isSidechain"] == true {
            continue;
        }
        if v["type"] == "system" && v["subtype"] == "stop_hook_summary" || is_prompt(&v) {
            return None;
        }
        let calls = v["message"]["content"].as_array().filter(|_| ours && v["type"] == "assistant");
        if let Some(call) = calls.and_then(|a| a.iter().rfind(|c| c["type"] == "tool_use" && c["name"] == TOOL)) {
            return parse(&call["input"]);
        }
    }
    None
}

fn is_prompt(v: &Value) -> bool {
    v["type"] == "user" && !v["message"]["content"].as_array().is_some_and(|a| a.iter().any(|c| c["type"] == "tool_result"))
}

fn parse(input: &Value) -> Option<String> {
    let question = input["ask"].as_str()?.trim();
    let actions = input["actions"].as_array()?;
    if question.is_empty() || actions.is_empty() || actions.iter().any(|a| a["action"].is_string()) {
        return None;
    }
    let answers: Vec<String> = actions.iter().filter_map(|a| a["label"].as_str()).map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
    if answers.len() != actions.len() || answers.len() > ANSWERS_MAX || answers.iter().any(|a| a.chars().count() > LABEL_MAX) {
        return None;
    }
    Some(format!("{}\n• {}", crate::text::keep_head(question, QUESTION_MAX, false).0, answers.join("\n• ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(input: Value) -> String {
        json!({"type": "assistant", "isSidechain": false, "message": {"content": [{"type": "tool_use", "name": TOOL, "input": input}]}}).to_string()
    }

    fn ask() -> String {
        call(json!({"ask": "Delete the cache?", "actions": [{"label": "Keep it"}, {"label": "Delete it"}], "recap": "Moved."}))
    }

    fn log(lines: &[String]) -> Option<String> {
        find(&lines.join("\n"))
    }

    #[test]
    fn answers_of_the_turn_that_just_ended() {
        let result = json!({"type": "user", "message": {"content": [{"type": "tool_result", "content": "Shown"}]}}).to_string();
        let last = json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Done. Delete the cache?"}]}}).to_string();
        let got = log(&["half a line\"}".into(), ask(), result.clone(), last.clone()]).unwrap();
        assert_eq!(got, "Delete the cache?\n• Keep it\n• Delete it");

        let prompt = json!({"type": "user", "message": {"content": "do something else"}}).to_string();
        let ended = json!({"type": "system", "subtype": "stop_hook_summary"}).to_string();
        assert_eq!(log(&[ask(), result.clone(), prompt, last.clone()]), None);
        assert_eq!(log(&[ask(), result, ended, last]), None);
    }

    #[test]
    fn nothing_to_offer() {
        assert_eq!(log(&[call(json!({"recap": "All done."}))]), None);
        assert_eq!(log(&[call(json!({"ask": "Commit?", "actions": [{"action": "commit"}, {"label": "Not now"}]}))]), None);
        assert_eq!(log(&[call(json!({"ask": "Well?", "actions": [{"label": "x".repeat(41)}]}))]), None);
        assert_eq!(log(&[ask(), call(json!({"recap": "All done."}))]), None);
        assert_eq!(read(Path::new("Z:/no/such/file.jsonl")), None);
    }
}
