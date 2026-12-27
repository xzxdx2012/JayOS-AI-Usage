use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

use super::*;
use crate::text::s;

const AGENT: &str = "deepseek";
const POLL: Duration = Duration::from_secs(3);
const TURN_END: Duration = Duration::from_secs(10);
const LOST: Duration = Duration::from_secs(120);
const BACKOFF: Duration = Duration::from_secs(30);
const MAX_BACKOFF: Duration = Duration::from_secs(900);

struct Sent {
    session: String,
    letters: Vec<Entry>,
    at: Instant,
}

#[derive(Default)]
pub struct Server {
    path: PathBuf,
    idle_since: HashMap<String, Option<Instant>>,
    sent: HashMap<u64, Sent>,
    refused: HashMap<String, (Instant, Duration)>,
    batch: u64,
    on: Option<bool>,
    wakes: bool,
}

impl Server {
    pub fn new(path: &Path) -> Server {
        Server { path: path.to_path_buf(), ..Server::default() }
    }

    pub fn handle(&mut self, v: &Value, now: Instant) -> Option<Value> {
        let session = s(v, "session").to_string();
        match s(v, "type") {
            "wakes" => self.wakes = true,
            "done" => self.done(v, now),
            kind @ ("send" | "members") => {
                let r = if kind == "send" { self.send(v, &session) } else { self.members(&session) };
                return Some(json!({ "type": "reply", "id": v["id"], "ok": r.is_ok(), "text": r.unwrap_or_else(|e| e) }));
            }
            _ if session.is_empty() => {}
            kind @ ("join" | "prompt") => {
                let event = if kind == "prompt" { "UserPromptSubmit" } else { "SessionStart" };
                crate::mail::on_hook(&self.path, AGENT, &session, s(v, "cwd"), event, s(v, "prompt"), 0);
                self.idle_since.entry(session).or_default();
            }
            "idle" => {
                self.refused.remove(&session);
                self.idle_since.insert(session, Some(now));
            }
            "busy" => {
                self.idle_since.insert(session, None);
            }
            "gone" => {
                self.idle_since.remove(&session);
            }
            _ => {}
        }
        None
    }

    fn done(&mut self, v: &Value, now: Instant) {
        let Some(sent) = v["batch"].as_u64().and_then(|b| self.sent.remove(&b)) else { return };
        if v["ok"] == true {
            self.refused.remove(&sent.session);
            if let Some(c) = Config::open(&self.path)
                && let Some(m) = c.member_of(&sent.session)
            {
                mark(&c, m, &sent.letters);
            }
        } else {
            let why = json!({ "at": chrono::Local::now().to_rfc3339(), "session": sent.session, "why": s(v, "why") });
            note(&self.path.with_file_name("mailbox-refused.json"), &why);
            let wait = self.refused.get(&sent.session).map_or(BACKOFF, |(_, w)| (*w * 2).min(MAX_BACKOFF));
            self.refused.insert(sent.session, (now + wait, wait));
        }
    }

    fn send(&self, v: &Value, session: &str) -> Result<String, String> {
        let cfg = Config::open(&self.path).ok_or("the mailbox is off")?;
        let me = cfg.member_of(session).ok_or("this session is not in the mailbox yet")?;
        let a = crate::mail::SendArgs {
            to: s(v, "to").into(),
            from: me.name.clone(),
            reply_to: s(v, "reply_to").into(),
            subject: s(v, "subject").into(),
            body: s(v, "text").into(),
            no_reply: v["no_reply"] == true,
        };
        crate::mail::send(&cfg, &a, chrono::Local::now()).map(|(_, id)| format!("Sent as {id}. An answer, if any, arrives as a new message after your turn ends; do not wait for it."))
    }

    fn members(&self, session: &str) -> Result<String, String> {
        let cfg = Config::open(&self.path).ok_or("the mailbox is off")?;
        let line = |(_, m): (usize, &Member)| {
            let you = if m.session == session { " (you)" } else { "" };
            m.on.then(|| format!("- {} [{}]{you} \"{}\", last active {}\n", m.name, agent_label(&m.agent), m.shown(), m.last_seen))
        };
        let all: String = cfg.visible_members(chrono::Utc::now()).into_iter().filter_map(line).collect();
        Ok(if all.is_empty() { "Nobody is in the mailbox.".into() } else { all })
    }

    pub fn poll(&mut self, now: Instant, clock: SystemTime) -> Vec<Value> {
        let mut out = Vec::new();
        let cfg = Config::open(&self.path);
        if self.on.replace(cfg.is_some()) != Some(cfg.is_some()) {
            out.push(json!({ "type": "state", "on": cfg.is_some() }));
        }
        let Some(cfg) = cfg else { return out };
        self.sent.retain(|_, s| now.duration_since(s.at) < LOST);
        for m in cfg.members.iter().filter(|m| m.agent == AGENT && m.on) {
            let ready = match self.idle_since.get(&m.session) {
                Some(None) => false,
                Some(Some(t)) => now.duration_since(*t) < TURN_END.max(Duration::from_secs(cfg.idle_wait_secs)),
                None => self.wakes && cfg.waits_for(m),
            };
            if !ready || self.sent.values().any(|s| s.session == m.session) || self.refused.get(&m.session).is_some_and(|(t, _)| now < *t) {
                continue;
            }
            let Some((text, letters)) = offer(&cfg, m, clock) else { continue };
            self.batch += 1;
            out.push(json!({ "type": "mail", "batch": self.batch, "session": m.session, "text": text }));
            self.sent.insert(self.batch, Sent { session: m.session.clone(), letters, at: now });
        }
        out
    }
}

fn stamp(exe: &Path) -> Option<(u64, SystemTime)> {
    std::fs::metadata(exe).ok().and_then(|m| Some((m.len(), m.modified().ok()?)))
}

pub fn serve() -> i32 {
    let (tx, rx) = channel::<Value>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str(&line)
                && tx.send(v).is_err()
            {
                break;
            }
        }
    });
    let exe = std::env::current_exe().unwrap_or_default();
    let born = stamp(&exe);
    let mut server = Server::new(&config_path());
    let mut marks = Marks::at(jayos_core::paths::app_data());
    let mut last = Instant::now();
    let write = |v: &Value| {
        let mut o = std::io::stdout().lock();
        writeln!(o, "{v}").and_then(|()| o.flush()).is_ok()
    };
    let mut alive = server.poll(last, SystemTime::now()).iter().all(&write);
    while alive {
        alive = match rx.recv_timeout(POLL.saturating_sub(last.elapsed())) {
            Ok(v) => server.handle(&v, Instant::now()).iter().all(&write),
            Err(RecvTimeoutError::Timeout) => {
                last = Instant::now();
                server.poll(last, SystemTime::now()).iter().all(&write) && stamp(&exe) == born
            }
            Err(RecvTimeoutError::Disconnected) => false,
        };
        let on = server.on == Some(true);
        marks.show(server.idle_since.keys().filter(|_| on).cloned().collect());
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use jayos_core::files::Temp;
    use crate::mail::{register, send, tests::letter};
    use crate::mailbox::tests::{age, mailbox, tmp};

    const MESSAGE_LIMIT: usize = 52_000;

    fn setup(tag: &str) -> (Temp, PathBuf, Server, Instant) {
        let d = tmp(tag);
        let path = mailbox(&d, "box");
        register(&path, "codex", "cx", r"C:\w\Shop", "", 0).unwrap();
        let mut s = Server::new(&path);
        let now = Instant::now();
        s.handle(&json!({ "type": "prompt", "session": "d1", "cwd": r"C:\w\Files", "prompt": "hello" }), now);
        assert_eq!(s.poll(now, SystemTime::now()), [json!({ "type": "state", "on": true })], "says once that it is on");
        (d, path, s, now)
    }

    fn write_to(path: &Path, to: &str, body: &str) -> String {
        let c = Config::load_from(path).unwrap();
        let (p, id) = send(&c, &letter("Shop-GPT", to, body), chrono::Local::now()).unwrap();
        age(&p, 5);
        id
    }

    #[test]
    fn letters_wait_for_the_turn_to_end_and_count_once_taken() {
        let (_d, path, mut s, now) = setup("serve");
        assert_eq!(Config::load_from(&path).unwrap().member_of("d1").unwrap().name, "Files-DeepSeek");
        let id = write_to(&path, "Files-DeepSeek", "please download the logo");
        assert!(s.poll(now, SystemTime::now()).is_empty(), "working: not interrupted");
        s.handle(&json!({ "type": "idle", "session": "d1" }), now);
        let out = s.poll(now, SystemTime::now());
        assert_eq!((out.len(), out[0]["type"].as_str(), out[0]["session"].as_str()), (1, Some("mail"), Some("d1")));
        let text = out[0]["text"].as_str().unwrap();
        assert!(text.contains("please download the logo") && text.contains(&id) && text.contains("Shop-GPT"));
        assert!(s.poll(now, SystemTime::now()).is_empty(), "not offered twice while on its way");

        s.handle(&json!({ "type": "done", "batch": out[0]["batch"], "ok": false }), now);
        assert!(s.poll(now, SystemTime::now()).is_empty());
        let out = s.poll(now + BACKOFF, SystemTime::now());
        assert_eq!(out.len(), 1);
        s.handle(&json!({ "type": "done", "batch": out[0]["batch"], "ok": true }), now);
        let c = Config::load_from(&path).unwrap();
        assert!(queued(&c, c.member_of("d1").unwrap()).is_empty());
        assert!(s.poll(now + LOST, SystemTime::now()).is_empty());
    }

    #[test]
    fn a_pile_of_long_letters_comes_in_parts() {
        let (_d, path, mut s, now) = setup("serve-pile");
        let long = "字".repeat(12_000);
        let ids: Vec<String> = (0..7).map(|i| write_to(&path, "Files-DeepSeek", &format!("{i} {long}"))).collect();
        s.handle(&json!({ "type": "idle", "session": "d1" }), now);
        let (mut seen, mut rounds) = (String::new(), 0);
        while let Some(m) = s.poll(now, SystemTime::now()).pop() {
            let text = m["text"].as_str().unwrap();
            assert!(text.chars().count() < MESSAGE_LIMIT, "{} characters at once", text.chars().count());
            seen.push_str(text);
            rounds += 1;
            s.handle(&json!({ "type": "done", "batch": m["batch"], "ok": true }), now);
        }
        assert_eq!(rounds, 3);
        assert!(ids.iter().all(|id| seen.matches(&format!("（编号 {id}，")).count() == 1), "each letter exactly once");
    }

    #[test]
    fn a_lost_batch_comes_back() {
        let (_d, path, mut s, now) = setup("serve-lost");
        write_to(&path, "Files-DeepSeek", "x");
        s.handle(&json!({ "type": "idle", "session": "d1" }), now);
        assert_eq!(s.poll(now, SystemTime::now()).len(), 1);
        assert!(s.poll(now + LOST / 2, SystemTime::now()).is_empty());
        assert_eq!(s.poll(now + LOST, SystemTime::now()).len(), 1);
    }

    #[test]
    fn a_sleeping_session_is_woken_unless_nobody_should_wait() {
        let (_d, path, mut s, now) = setup("serve-sleep");
        s.handle(&json!({ "type": "gone", "session": "d1" }), now);
        Config::update(&path, |c| c.idle_wait_secs = 0).unwrap();
        write_to(&path, "Files-DeepSeek", "x");
        s.handle(&json!({ "type": "wakes" }), now);
        assert!(s.poll(now, SystemTime::now()).is_empty(), "Don't wait: nobody is woken");
        s.handle(&json!({ "type": "idle", "session": "d1" }), now);
        assert!(s.poll(now + TURN_END, SystemTime::now()).is_empty(), "long after the turn");
        assert_eq!(s.poll(now + TURN_END / 2, SystemTime::now()).len(), 1, "as the turn ends");

        let (_d, path, mut s, now) = setup("serve-sleep2");
        s.handle(&json!({ "type": "gone", "session": "d1" }), now);
        write_to(&path, "Files-DeepSeek", "x");
        assert!(s.poll(now, SystemTime::now()).is_empty(), "the Harness is still starting");
        s.handle(&json!({ "type": "wakes" }), now);
        assert_eq!(s.poll(now, SystemTime::now()).len(), 1);
    }

    #[test]
    fn the_tools_send_as_the_session() {
        let (_d, path, mut s, now) = setup("serve-tools");
        let r = s.handle(&json!({ "type": "members", "id": 1, "session": "d1" }), now).unwrap();
        let text = r["text"].as_str().unwrap();
        assert!(text.contains("Shop-GPT [Codex]") && text.contains("Files-DeepSeek [DeepSeek Harness] (you)"), "{text}");
        let r = s.handle(&json!({ "type": "send", "id": 2, "session": "d1", "to": "Codex", "text": "done, see out.png" }), now).unwrap();
        assert_eq!((r["id"].as_u64(), r["ok"].as_bool()), (Some(2), Some(true)), "{r}");
        let c = Config::load_from(&path).unwrap();
        let inbox = letters(&c.inbox_dir(c.member_of("cx").unwrap()));
        let body = std::fs::read_to_string(&inbox[0].path).unwrap();
        assert!(body.starts_with("发件人：Files-DeepSeek\n收件人：Shop-GPT\n") && body.contains("done, see out.png"));
        assert_eq!(s.handle(&json!({ "type": "send", "id": 3, "session": "d1", "to": "Nobody", "text": "x" }), now).unwrap()["ok"], false);
        assert_eq!(s.handle(&json!({ "type": "send", "id": 4, "session": "other", "to": "Codex", "text": "x" }), now).unwrap()["ok"], false);
    }

    #[test]
    fn turning_the_mailbox_or_the_member_off_stops_delivery() {
        let (_d, path, mut s, now) = setup("serve-off");
        write_to(&path, "Files-DeepSeek", "x");
        s.handle(&json!({ "type": "idle", "session": "d1" }), now);
        Config::update(&path, |c| c.members.iter_mut().for_each(|m| m.on = false)).unwrap();
        assert!(s.poll(now, SystemTime::now()).is_empty());
        Config::update(&path, |c| c.enabled = false).unwrap();
        assert_eq!(s.poll(now, SystemTime::now()), [json!({ "type": "state", "on": false })]);
        assert_eq!(s.handle(&json!({ "type": "send", "id": 1, "session": "d1", "to": "Codex", "text": "x" }), now).unwrap()["ok"], false);
    }
}
