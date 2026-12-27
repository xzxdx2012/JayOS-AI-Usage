use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jayos_core::files::Temp;
use jayos_hooks::mail::{self, SendArgs};
use jayos_hooks::mailbox::{self as mb, Config};

struct Room(Temp);

impl Room {
    fn new(tag: &str) -> Room {
        let d = Temp::new(&format!("stress-{tag}"));
        std::fs::create_dir_all(d.join("box")).unwrap();
        Config { enabled: true, dir: d.join("box"), ..Config::default() }.save_to(&d.join("mailbox.json")).unwrap();
        Room(d)
    }

    fn config(&self) -> Config {
        Config::load_from(&self.0.join("mailbox.json")).unwrap()
    }

    fn agents(&self, role: &str, n: usize) {
        let at = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() + 700;
        let start = |i: usize| -> Child {
            Command::new(std::env::current_exe().unwrap())
                .args(["agent", "--exact", "--ignored", "--nocapture"])
                .envs([("STRESS_ROOM", self.0.display().to_string()), ("STRESS_ROLE", role.into()), ("STRESS_ME", i.to_string()), ("STRESS_ALL", n.to_string()), ("STRESS_AT", at.to_string())])
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        };
        let mut all: Vec<Child> = (0..n).map(start).collect();
        for c in &mut all {
            assert!(c.wait().unwrap().success(), "an agent failed ({role})");
        }
    }

    fn notes(&self) -> BTreeMap<String, Vec<String>> {
        let mut m: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for e in std::fs::read_dir(&*self.0).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("note-")) {
            for l in std::fs::read_to_string(e.path()).unwrap().lines() {
                let (k, v) = l.split_once(' ').unwrap();
                m.entry(k.into()).or_default().push(v.into());
            }
        }
        m
    }
}

fn kind(i: usize) -> &'static str {
    ["claude", "codex", "deepseek"][i % 3]
}

#[test]
#[ignore]
fn agent() {
    let Ok(room) = std::env::var("STRESS_ROOM") else { return };
    let num = |k: &str| std::env::var(k).unwrap().parse::<u128>().unwrap();
    let (room, me, all, at) = (PathBuf::from(room), num("STRESS_ME") as usize, num("STRESS_ALL") as usize, num("STRESS_AT"));
    let path = room.join("mailbox.json");
    let session = format!("s{me}");
    while SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() < at {
        std::thread::sleep(Duration::from_millis(1));
    }
    mail::on_hook(&path, kind(me), &session, r"C:\w\Shop", "SessionStart", "", 0).expect("joined");
    mail::on_hook(&path, kind(me), &session, r"C:\w\Shop", "UserPromptSubmit", "go", 0).expect("prompted");
    let mut notes = String::new();
    match std::env::var("STRESS_ROLE").unwrap().as_str() {
        "burst" if me > 0 => {
            wait_for(&path, all);
            for k in 0..2 {
                notes += &write(&path, &session, "s0", &format!("b{me}.{k}"), "");
            }
        }
        "all" => talk(&path, &session, me, all, &mut notes),
        _ => {}
    }
    std::fs::write(room.join(format!("note-{me}")), notes).unwrap();
}

fn wait_for(path: &Path, n: usize) {
    let end = Instant::now() + Duration::from_secs(10);
    while Config::load_from(path).is_none_or(|c| c.members.len() < n) {
        assert!(Instant::now() < end, "not everybody joined");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn write(path: &Path, from: &str, to: &str, text: &str, reply_to: &str) -> String {
    let c = Config::load_from(path).unwrap();
    let name = |s: &str| c.member_of(s).unwrap().name.clone();
    let a = SendArgs { to: name(to), from: name(from), body: text.into(), reply_to: reply_to.into(), ..SendArgs::default() };
    match mail::send(&c, &a, chrono::Local::now()) {
        Ok((_, id)) => format!("sent {text}\nid {id}\n"),
        Err(e) => format!("refused {e}\n"),
    }
}

fn talk(path: &Path, session: &str, me: usize, all: usize, notes: &mut String) {
    wait_for(path, all);
    for other in (0..all).filter(|o| *o != me) {
        *notes += &write(path, session, &format!("s{other}"), &format!("0/{me}>{other}"), "");
    }
    let mut quiet = Instant::now();
    while quiet.elapsed() < Duration::from_secs(5) {
        let c = Config::load_from(path).unwrap();
        let Some(out) = mb::take(&c, c.member_of(session).unwrap()) else {
            std::thread::sleep(Duration::from_millis(60));
            continue;
        };
        quiet = Instant::now();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        for line in v["reason"].as_str().unwrap().lines().filter(|l| l.contains("（编号 ")) {
            let file = line.split_once('：').unwrap().1.rsplit_once("（编号 ").unwrap();
            let id = file.1.trim_end_matches('）');
            let text = std::fs::read_to_string(file.0).unwrap();
            let body = text.trim().lines().last().unwrap().to_string();
            *notes += &format!("got {body}\n");
            let (depth, way) = body.split_once('/').unwrap();
            let (from, _) = way.split_once('>').unwrap();
            let to = match depth {
                "0" => from.parse::<usize>().unwrap(),
                "1" => (me + 1) % all,
                _ => continue,
            };
            let next = depth.parse::<u32>().unwrap() + 1;
            *notes += &write(path, session, &format!("s{to}"), &format!("{next}/{me}>{to}#{id}"), id);
        }
    }
}

fn unique(v: &[String]) -> usize {
    v.iter().collect::<BTreeSet<_>>().len()
}

#[test]
fn everybody_starts_at_once() {
    let room = Room::new("start");
    room.agents("start", 16);
    let c = room.config();
    let names: Vec<String> = c.members.iter().map(|m| m.name.clone()).collect();
    assert_eq!((names.len(), unique(&names)), (16, 16), "{names:?}");
    let inboxes: Vec<String> = c.members.iter().map(|m| m.inbox_name().to_lowercase()).collect();
    assert_eq!(unique(&inboxes), 16, "two share an inbox: {inboxes:?}");
}

#[test]
fn a_burst_to_one_inbox_loses_nothing() {
    let room = Room::new("burst");
    room.agents("burst", 16);
    let n = room.notes();
    assert!(!n.contains_key("refused"), "{:?}", n["refused"]);
    assert_eq!(unique(&n["id"]), 30, "two letters with one number");
    std::thread::sleep(Duration::from_millis(2100));
    let c = room.config();
    let out = mb::take(&c, c.member_of("s0").unwrap()).unwrap();
    assert!(out.contains("你有 30 封新信"), "{}", &out[..out.len().min(300)]);
    let bodies: BTreeSet<String> = mb::letters(&c.inbox_dir(c.member_of("s0").unwrap())).iter().map(|l| std::fs::read_to_string(&l.path).unwrap().trim().lines().last().unwrap().to_string()).collect();
    assert_eq!(bodies.len(), 30);
}

#[test]
fn everybody_writes_to_everybody() {
    let room = Room::new("all");
    room.agents("all", 7);
    let n = room.notes();
    let none = Vec::new();
    let (sent, got) = (&n["sent"], &n["got"]);
    let lost: Vec<_> = sent.iter().filter(|s| !got.contains(s)).collect();
    assert!(lost.is_empty(), "lost {} of {}: {lost:?}", lost.len(), sent.len());
    assert_eq!(got.len(), unique(got), "a letter was handed over twice");
    assert_eq!(n.get("refused").unwrap_or(&none), &none);
    assert_eq!(sent.len(), 42 * 3);
}
