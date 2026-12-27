use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use jayos_hooks::protocol::call_stamp;
use serde_json::Value;

const INTERRUPT_MARK: &str = "[Request interrupted by user";
const POLL: Duration = Duration::from_secs(1);
const LOOK_BACK: u64 = 512 * 1024;
const MAX_READ: u64 = 1024 * 1024;

pub fn passed_by(event: &str, call: &str, card_call: &str) -> bool {
    match event {
        "UserPromptSubmit" | "Stop" | "SessionEnd" | "report:working" | "report:done" | "report:idle" | "report:ended" => true,
        "PostToolUse" | "PostToolUseFailure" => !card_call.is_empty() && call == card_call,
        _ => false,
    }
}

fn parts<'a>(record: &'a Value, kind: &str) -> &'a [Value] {
    match &record["message"]["content"] {
        _ if record["type"] != kind => &[],
        Value::Array(a) => a,
        text @ Value::String(_) => std::slice::from_ref(text),
        _ => &[],
    }
}

fn answers(line: &str, stamp: &str, ids: &mut HashSet<String>) -> bool {
    if !line.starts_with('{') {
        return false;
    }
    let Ok(record) = serde_json::from_str::<Value>(line) else { return false };
    for p in parts(&record, "assistant").iter().filter(|p| p["type"] == "tool_use") {
        if let (Some(id), Some(name)) = (p["id"].as_str(), p["name"].as_str())
            && call_stamp(name, &p["input"]) == stamp
        {
            ids.insert(id.to_string());
        }
    }
    let mut answered = false;
    for p in parts(&record, "user") {
        let text = p.as_str().or(p["text"].as_str().filter(|_| p["type"] == "text"));
        answered |= text.is_some_and(|t| t.starts_with(INTERRUPT_MARK));
        answered |= p["type"] == "tool_result" && p["tool_use_id"].as_str().is_some_and(|id| ids.remove(id));
    }
    answered
}

struct Watch {
    id: u64,
    path: PathBuf,
    stamp: String,
    pos: u64,
    ids: HashSet<String>,
}

fn len_of(p: &Path) -> Option<u64> {
    std::fs::metadata(p).ok().map(|m| m.len())
}

fn read_lines(p: &Path, from: u64, to: u64) -> Option<(String, u64)> {
    let to = to.min(from + MAX_READ);
    let mut f = std::fs::File::open(p).ok()?;
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut buf = vec![0u8; (to - from) as usize];
    f.read_exact(&mut buf).ok()?;
    let Some(end) = buf.iter().rposition(|b| *b == b'\n').map(|i| i + 1) else {
        return Some((String::new(), if to == from + MAX_READ { to } else { from }));
    };
    Some((String::from_utf8_lossy(&buf[..end]).into_owned(), from + end as u64))
}

impl Watch {
    fn new(id: u64, path: PathBuf, stamp: String) -> Option<Self> {
        let len = len_of(&path)?;
        let from = len.saturating_sub(LOOK_BACK);
        let (text, pos) = read_lines(&path, from, len).unwrap_or((String::new(), len));
        let mut ids = HashSet::new();
        for l in text.lines().skip((from > 0) as usize) {
            answers(l, &stamp, &mut ids);
        }
        Some(Watch { id, path, stamp, pos, ids })
    }

    fn check(&mut self) -> bool {
        let Some(len) = len_of(&self.path) else { return false };
        if len <= self.pos {
            self.pos = len;
            return false;
        }
        let Some((text, next)) = read_lines(&self.path, self.pos, len) else { return false };
        self.pos = next;
        text.lines().any(|l| answers(l, &self.stamp, &mut self.ids))
    }
}

enum Msg {
    Watch { id: u64, path: PathBuf, stamp: String },
    Forget(u64),
}

pub struct Watcher {
    tx: Sender<Msg>,
    pub rx: Receiver<u64>,
}

impl Watcher {
    pub fn start(wake: impl Fn() + Send + 'static) -> Option<Self> {
        let (tx, in_rx) = mpsc::channel::<Msg>();
        let (out_tx, rx) = mpsc::channel::<u64>();
        std::thread::Builder::new()
            .name("jayos-answered".into())
            .spawn(move || {
                let mut watches: Vec<Watch> = Vec::new();
                loop {
                    let msg = if watches.is_empty() { in_rx.recv().ok() } else { in_rx.recv_timeout(POLL).ok() };
                    match msg {
                        Some(Msg::Watch { id, path, stamp }) => watches.extend(Watch::new(id, path, stamp)),
                        Some(Msg::Forget(id)) => watches.retain(|w| w.id != id),
                        None if watches.is_empty() => return,
                        None => {
                            let done: Vec<u64> = watches.extract_if(.., |w| w.check()).map(|w| w.id).collect();
                            if done.into_iter().filter(|id| out_tx.send(*id).is_ok()).count() > 0 {
                                wake();
                            }
                        }
                    }
                }
            })
            .ok()?;
        Some(Watcher { tx, rx })
    }

    pub fn watch(&self, id: u64, path: PathBuf, stamp: String) {
        let _ = self.tx.send(Msg::Watch { id, path, stamp });
    }

    pub fn forget(&self, id: u64) {
        let _ = self.tx.send(Msg::Forget(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(id: &str, cmd: &str) -> String {
        json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": id, "name": "Bash", "input": {"command": cmd}}]}}).to_string()
    }
    fn result(id: &str) -> String {
        json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": id, "is_error": true, "content": "The user doesn't want to proceed with this tool use."}]}}).to_string()
    }

    #[test]
    fn hook_events_that_close_a_card() {
        for (event, call, card, closes) in [
            ("UserPromptSubmit", "", "abc", true),
            ("Stop", "", "", true),
            ("PostToolUse", "abc", "abc", true),
            ("PostToolUseFailure", "abc", "abc", true),
            ("PostToolUse", "zzz", "abc", false),
            ("PostToolUse", "", "", false),
            ("PreToolUse", "abc", "abc", false),
            ("SubagentStart", "", "abc", false),
        ] {
            assert_eq!(passed_by(event, call, card), closes, "{event} {call} {card}");
        }
    }

    #[test]
    fn transcript_lines() {
        let stamp = call_stamp("Bash", &json!({"command": "rm -rf x"}));
        let mut ids = HashSet::new();
        assert!(!answers(&call("t1", "rm -rf x"), &stamp, &mut ids));
        assert!(!answers(&call("t2", "ls"), &stamp, &mut ids));
        assert_eq!(ids, HashSet::from(["t1".to_string()]));
        assert!(!answers(&result("t2"), &stamp, &mut ids), "another call's result");
        assert!(answers(&result("t1"), &stamp, &mut ids));
        for content in [json!([{"type": "text", "text": "[Request interrupted by user for tool use]"}]), json!("[Request interrupted by user]")] {
            let stopped = json!({"type": "user", "message": {"content": content}}).to_string();
            assert!(answers(&stopped, "x", &mut HashSet::new()));
        }
        assert!(!answers("garbage", "x", &mut HashSet::new()));
        assert!(!answers("{broken", "x", &mut HashSet::new()));
    }

    #[test]
    fn watch_follows_a_growing_transcript() {
        let dir = jayos_core::files::Temp::new("answered");
        let p = dir.join("t.jsonl");
        let stamp = call_stamp("Bash", &json!({"command": "rm -rf x"}));
        let head = [call("t0", "rm -rf x"), result("t0"), call("t1", "rm -rf x")].join("\n") + "\n";
        std::fs::write(&p, &head).unwrap();
        let mut w = Watch::new(7, p.clone(), stamp).unwrap();
        assert_eq!(w.ids, HashSet::from(["t1".to_string()]), "the earlier call is done");
        assert!(!w.check(), "nothing new");
        let r = result("t1");
        let (a, b) = r.split_at(10);
        std::fs::write(&p, format!("{head}{a}")).unwrap();
        assert!(!w.check());
        std::fs::write(&p, format!("{head}{a}{b}\n")).unwrap();
        assert!(w.check(), "refused in the terminal");
        let (a, b) = head.split_at(head.len() - 9);
        std::fs::write(&p, a).unwrap();
        let mut w = Watch::new(9, p.clone(), w.stamp).unwrap();
        assert!(w.ids.is_empty() && !w.check(), "the call itself is only half written");
        std::fs::write(&p, format!("{a}{b}{r}\n")).unwrap();
        assert!(w.check());
        let long = format!("{head}{}\n", "x".repeat(2 * MAX_READ as usize + 9));
        std::fs::write(&p, format!("{long}{r}\n")).unwrap();
        let mut w = Watch { id: 8, path: p.clone(), stamp: String::new(), pos: head.len() as u64, ids: HashSet::from(["t1".to_string()]) };
        assert!(!w.check() && !w.check() && w.pos > head.len() as u64 + MAX_READ, "a line longer than one read is passed over");
        assert!((0..3).any(|_| w.check()), "and what follows it is still seen");
    }
}
