use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, SystemTime};

use jayos_core::providers::deepseek::{decompress_all, session_logs};
use jayos_core::providers::util::hash_of;
use jayos_hooks::protocol::NoticeKind;
use serde_json::Value;

const POLL: Duration = Duration::from_secs(2);
const ASKS_A_QUESTION: &str = "It needs you to answer a question";
const NEEDS_PERMISSION: &str = "A permission request needs your attention";
const READ: [&str; 6] = ["\"session\"", "ask_user_question", "\"isError\":true", "\"isError\": true", "turn/end", "assistant/message"];

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub kind: NoticeKind,
    time: i64,
    pub session: String,
    pub key: String,
    pub message: String,
}

fn scan(text: &str, folder: &str) -> Vec<Event> {
    let mut out = Vec::new();
    let mut session = folder.to_string();
    let mut said = String::new();
    for line in text.lines().filter(|l| READ.iter().any(|k| l.contains(k))) {
        let Ok(row) = serde_json::from_str::<Value>(line) else { continue };
        let data = &row["data"];
        let (kind, message) = match row["type"].as_str().unwrap_or("") {
            "session" => {
                if let Some(id) = row["id"].as_str() {
                    session = id.to_string();
                }
                continue;
            }
            "assistant/message" => {
                let parts = data["message"]["content"].as_array().into_iter().flatten().filter(|p| p["type"] == "text");
                let texts: Vec<&str> = parts.filter_map(|p| p["text"].as_str()).map(str::trim).collect();
                if !texts.is_empty() {
                    let all = texts.join("\n");
                    said = all.chars().skip(all.chars().count().saturating_sub(1200)).collect();
                }
                continue;
            }
            "tool/call" if data["name"] == "ask_user_question" => {
                let args: Value = data["arguments"].as_str().and_then(|a| serde_json::from_str(a).ok()).unwrap_or_default();
                let questions: Vec<&str> = args["questions"].as_array().into_iter().flatten().filter_map(|q| q["question"].as_str()).map(str::trim).collect();
                let asked = questions.join(" / ");
                (NoticeKind::Ask, if asked.is_empty() { ASKS_A_QUESTION.to_string() } else { asked })
            }
            "tool/result" if data["isError"] == true => {
                let raw = data["message"]["content"].to_string().to_lowercase();
                if !["permission", "approval", "授权", "允许"].iter().any(|w| raw.contains(w)) {
                    continue;
                }
                (NoticeKind::Ask, NEEDS_PERMISSION.to_string())
            }
            "turn/end" if data["reason"]["kind"] == "completed" => {
                let asks = said.trim_end().ends_with(['?', '？']);
                (if asks { NoticeKind::Ask } else { NoticeKind::Done }, said.clone())
            }
            _ => continue,
        };
        let seq = match &row["seq"] {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        out.push(Event { kind, time: row["time"].as_f64().unwrap_or(0.0) as i64, key: format!("{session}:{seq}"), session: session.clone(), message });
    }
    out
}

struct Cursor([(NoticeKind, i64, String); 2]);

impl Cursor {
    fn since(time: i64) -> Self {
        Cursor([NoticeKind::Done, NoticeKind::Ask].map(|kind| (kind, time - 1, String::new())))
    }

    fn take(&mut self, events: &[Event]) -> Vec<Event> {
        let fresh = self.0.iter_mut().filter_map(|(kind, time, key)| {
            let e = events.iter().filter(|e| e.kind == *kind).max_by_key(|e| e.time)?;
            if e.time <= *time || e.key == *key {
                return None;
            }
            (*time, *key) = (e.time, e.key.clone());
            Some(e.clone())
        });
        fresh.collect()
    }
}

type Stamps = HashMap<PathBuf, (Option<SystemTime>, u64)>;

fn changed(stamps: &mut Stamps) -> Vec<PathBuf> {
    let mut files = session_logs();
    files.retain(|f| {
        let Ok(md) = f.metadata() else { return false };
        let stamp = (md.modified().ok(), md.len());
        stamps.insert(f.clone(), stamp) != Some(stamp)
    });
    files
}

fn read(f: &Path) -> Vec<Event> {
    let folder = f.parent().unwrap_or(f).to_string_lossy();
    decompress_all(f).map(|b| scan(&String::from_utf8_lossy(&b), &folder)).unwrap_or_default()
}

pub fn title(session: &str) -> Option<String> {
    let log = session_logs().into_iter().find(|p| p.parent().is_some_and(|d| d.ends_with(session)))?;
    last_title(&String::from_utf8_lossy(&decompress_all(&log)?))
}

fn last_title(log: &str) -> Option<String> {
    let title = |l: &str| serde_json::from_str::<Value>(l).ok()?["data"]["title"].as_str().map(jayos_hooks::mailbox::tidy_title);
    log.lines().rev().filter(|l| l.contains(r#""type":"session/title","#)).filter_map(title).find(|t| !t.is_empty())
}

pub fn start(wake: impl Fn() + Send + 'static) -> Option<Receiver<Event>> {
    let (tx, rx) = mpsc::channel();
    let (mut stamps, mut cursor) = (Stamps::new(), Cursor::since(crate::media::now_ms()));
    std::thread::Builder::new()
        .name("deepseek-notices".into())
        .spawn(move || {
            changed(&mut stamps);
            loop {
                std::thread::sleep(if jayos_core::paths::dsh_dir().is_dir() { POLL } else { POLL * 15 });
                let events: Vec<Event> = changed(&mut stamps).iter().flat_map(|f| read(f)).collect();
                let new = cursor.take(&events);
                let any = !new.is_empty();
                if new.into_iter().any(|e| tx.send(e).is_err()) {
                    return;
                }
                if any {
                    wake();
                }
            }
        })
        .ok()?;
    Some(rx)
}

pub fn event_id(key: &str) -> String {
    format!("{:016x}{:016x}", hash_of(&format!("deepseek|{key}")), hash_of(&format!("{key}|deepseek")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(rows: &[Value]) -> String {
        rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
    }

    fn assistant(seq: u32, time: i64, text: &str) -> Value {
        serde_json::json!({"type": "assistant/message", "seq": seq, "time": time, "data": {"message": {"content": [{"type": "text", "text": text}]}, "usage": {"totalTokens": 5}}})
    }

    fn turn_end(seq: u32, time: i64) -> Value {
        serde_json::json!({"type": "turn/end", "seq": seq, "time": time, "data": {"reason": {"kind": "completed"}}})
    }

    #[test]
    fn finished_turns_and_questions() {
        let t = lines(&[
            serde_json::json!({"type": "session", "id": "S1"}),
            assistant(1, 1000, "Working on it."),
            turn_end(2, 1100),
            assistant(3, 2000, "All 12 tests pass."),
            turn_end(4, 2100),
        ]);
        let e = scan(&t, "dir");
        let last = e.last().unwrap();
        assert_eq!((e.len(), last.kind, last.time), (2, NoticeKind::Done, 2100));
        assert_eq!((last.session.as_str(), last.key.as_str(), last.message.as_str()), ("S1", "S1:4", "All 12 tests pass."));

        let e = scan(&lines(&[assistant(1, 1000, "Shall I deploy it？"), turn_end(2, 1100)]), "dir");
        assert_eq!((e.len(), e[0].kind, e[0].session.as_str(), e[0].message.as_str()), (1, NoticeKind::Ask, "dir", "Shall I deploy it？"));
    }

    #[test]
    fn ask_tool_and_permission_errors() {
        let one = |v: Value| scan(&v.to_string(), "d").pop().map(|e| {
            assert_eq!(e.kind, NoticeKind::Ask);
            e.message
        });
        let asks = |arguments: &str| one(serde_json::json!({"type": "tool/call", "seq": 5, "time": 500, "data": {"name": "ask_user_question", "arguments": arguments}}));
        assert_eq!(asks(r#"{"questions":[{"question":"Which DB?"},{"question":" Port? "}]}"#).as_deref(), Some("Which DB? / Port?"));
        assert_eq!(asks("{}").as_deref(), Some(ASKS_A_QUESTION));
        let error = |content: &str| one(serde_json::json!({"type": "tool/result", "seq": 6, "time": 600, "data": {"isError": true, "message": {"content": content}}}));
        assert_eq!(error("Permission denied by user").as_deref(), Some(NEEDS_PERMISSION));
        assert_eq!(error("file not found"), None);
        assert_eq!(one(Value::String("garbage".into())), None);
        let spaced = r#"{"type": "tool/result", "seq": 7, "time": 700, "data": {"isError": true, "message": {"content": "needs approval"}}}"#;
        assert_eq!(scan(spaced, "d")[0].key, "d:7", "written with spaces");
    }

    #[test]
    fn cursor_announces_each_event_once_and_nothing_old() {
        let mut c = Cursor::since(1000);
        let at = |kind, time, seq: &str| Event { kind, time, session: "S".into(), key: format!("S:{seq}"), message: "m".into() };
        let mut keys = |events: &[Event]| c.take(events).into_iter().map(|e| (e.kind, e.key)).collect::<Vec<_>>();
        assert!(keys(&[at(NoticeKind::Done, 900, "1")]).is_empty(), "before the notch started");
        let new = [at(NoticeKind::Done, 1500, "2"), at(NoticeKind::Ask, 1400, "3")];
        assert_eq!(keys(&new), [(NoticeKind::Done, "S:2".into()), (NoticeKind::Ask, "S:3".into())]);
        assert!(keys(&new).is_empty(), "the same events again");
        assert_eq!(keys(&[at(NoticeKind::Done, 1600, "4"), at(NoticeKind::Done, 1700, "5")]), [(NoticeKind::Done, "S:5".into())]);
    }

    #[test]
    fn ids_are_stable_hex() {
        let id = event_id("S:5");
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(id, event_id("S:5"));
        assert_ne!(id, event_id("S:6"));
    }
}
