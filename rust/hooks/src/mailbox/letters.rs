use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use jayos_core::files::{beside, patiently, read_json, write_atomic};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::*;

pub(super) fn note(path: &Path, v: &Value) {
    let _ = write_atomic(path, v.to_string().as_bytes());
}

pub(crate) fn save_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    write_atomic(path, &serde_json::to_vec_pretty(value).unwrap_or_default())
}

pub(crate) fn with_lock<T>(path: &Path, f: impl FnOnce() -> Option<T>) -> Option<T> {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let file = patiently(|| File::options().write(true).create(true).truncate(false).open(beside(path, ".guard"))).ok()?;
    let end = Instant::now() + Duration::from_secs(10);
    while file.try_lock().is_err() {
        if Instant::now() > end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    f()
}

pub const CLAIM_TRIES: usize = 2000;

pub fn post(dir: &Path, floor: u64, write: impl Fn(u64) -> (String, String)) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let last = || [dir.to_path_buf(), dir.join(EXPIRED_DIR)].iter().flat_map(|d| letters(d)).filter_map(|l| seq_of(&l.name)).max().unwrap_or(0).max(floor);
    let mut seq = last() + 1;
    for _ in 0..=CLAIM_TRIES {
        let claim = dir.join(format!(".{seq}.claim"));
        match File::create_new(&claim) {
            Ok(_) => {}
            Err(e) if matches!(e.kind(), std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::PermissionDenied) => {
                seq += 1;
                continue;
            }
            Err(e) => return Err(e),
        }
        let done = (last() < seq).then(|| {
            let (name, text) = write(seq);
            let path = dir.join(name);
            write_atomic(&path, text.as_bytes()).map(|()| path)
        });
        let _ = std::fs::remove_file(&claim);
        if let Some(done) = done {
            return done;
        }
        seq = last() + 1;
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

pub fn seq_of(name: &str) -> Option<u64> {
    name[..name.len() - name.trim_start_matches(|c: char| c.is_ascii_digit()).len()].parse().ok()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Letter {
    pub name: String,
    pub path: PathBuf,
    pub modified: SystemTime,
}

pub fn letters(dir: &Path) -> Vec<Letter> {
    let letter = |e: std::fs::DirEntry| {
        let name = e.file_name().to_string_lossy().into_owned();
        let wanted = name.to_ascii_lowercase().ends_with(".md") && e.file_type().is_ok_and(|t| t.is_file());
        let modified = e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        wanted.then(|| Letter { name, path: e.path(), modified })
    };
    let mut v: Vec<Letter> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(letter).collect();
    v.sort_by_cached_key(|l| (seq_of(&l.name).unwrap_or(u64::MAX), l.name.clone()));
    v
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadLog {
    pub delivered: Vec<String>,
    pub at: Vec<String>,
    pub ids: Vec<String>,
}

impl ReadLog {
    pub fn load(dir: &Path, name: &str) -> ReadLog {
        read_json(&dir.join(name)).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path, name: &str) -> std::io::Result<()> {
        save_json(&dir.join(name), self)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Header {
    pub from: String,
    pub id: String,
    pub reply_id: String,
    pub needs_reply: Option<bool>,
    pub summary: String,
    pub first: String,
    pub replies_to: String,
}

const KEYS: [&str; 7] = ["要不要回", "最晚什么时候要", "一句话结论", "发件人", "收件人", "编号", "回复"];

fn keyed(line: &str) -> Option<(&'static str, &str)> {
    KEYS.iter().find_map(|k| Some((*k, line.strip_prefix(k)?.trim_start().strip_prefix(['：', ':'])?.trim())))
}

fn fill(slot: &mut String, value: &str) {
    if slot.is_empty() {
        *slot = value.to_string();
    }
}

fn answered_path(line: &str) -> Option<String> {
    let (folder, rest) = line.split_once("回")?.1.trim_start().strip_prefix("给")?.split_once(['\\', '/'])?;
    Some(format!("给{folder}\\{:03}", seq_of(rest)?))
}

pub fn header(text: &str) -> Header {
    let mut h = Header::default();
    let (mut any, mut over) = (false, false);
    for line in text.lines().take(12) {
        let l = line.trim_start_matches('\u{feff}').trim().trim_start_matches(['#', '>', '-', '*', ' ']);
        over |= any && l.is_empty();
        if let Some((key, v)) = keyed(l).filter(|_| !over) {
            any = true;
            match key {
                "要不要回" => h.needs_reply = h.needs_reply.or(Some(!v.starts_with("不"))),
                "一句话结论" => fill(&mut h.summary, v),
                "发件人" => fill(&mut h.from, v),
                "编号" => fill(&mut h.id, v),
                "回复" => fill(&mut h.reply_id, v.trim_start_matches("无").trim()),
                _ => {}
            }
        }
        fill(&mut h.replies_to, &answered_path(l).unwrap_or_default());
    }
    h
}

fn body(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(|l| l.trim_start_matches('\u{feff}').trim().trim_start_matches(['#', '>', '-', '*', '=', ' ']).trim_end_matches('\u{fffd}'))
        .filter(|l| !l.is_empty() && keyed(l).is_none())
}

pub fn says_no_reply(text: &str) -> bool {
    const NOT: [&str; 8] = ["不需要", "不用", "不必", "无需", "无须", "毋需", "不要", "请勿"];
    const ANSWER: [&str; 4] = ["回信", "回复", "答复", "回执"];
    const TO_ME: [&str; 9] = ["我", "给我", "了", "本", "此", "这", "该", "确认", "吧"];
    const ENGLISH: [&str; 7] = ["no reply needed", "no reply is needed", "no reply necessary", "no need to reply", "no response needed", "do not reply", "don't reply"];
    let answer_after = |rest: &str| {
        let near: String = rest.chars().take_while(|c| !"。！？；，：,.!?;:".contains(*c)).filter(|c| !c.is_whitespace()).take(12).collect();
        let to_me = |after: &str| after.is_empty() || TO_ME.iter().any(|w| after.starts_with(w));
        !near.contains(['等', '忘']) && (ANSWER.iter().any(|a| near.split_once(a).is_some_and(|(_, after)| to_me(after))) || near == "回" || near == "回了")
    };
    body(text).any(|l| {
        let low = l.to_lowercase();
        let to_me = |after: &str| after.trim_start().strip_prefix("to ").is_none_or(|who| ["me", "this", "it"].contains(&who.split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default()));
        ENGLISH.iter().any(|p| low.match_indices(p).any(|(i, _)| to_me(&low[i + p.len()..]))) || NOT.iter().any(|n| l.match_indices(n).any(|(i, _)| answer_after(&l[i + n.len()..])))
    })
}

pub fn reply_ref(h: &Header) -> Option<&str> {
    [&h.reply_id, &h.replies_to].into_iter().find(|r| !r.is_empty()).map(String::as_str)
}

fn read_head(p: &Path) -> String {
    use std::io::Read;
    let mut buf = Vec::new();
    let _ = File::open(p).and_then(|f| f.take(2048).read_to_end(&mut buf));
    String::from_utf8_lossy(&buf).into_owned()
}

pub(super) fn epoch(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs()
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub owner: usize,
    pub letter: Letter,
    pub head: Header,
    pub id: String,
    pub from: String,
    pub ts: u64,
}

impl Entry {
    pub(super) fn sender(&self) -> &str {
        if self.from.is_empty() { "?" } else { &self.from }
    }

    pub(super) fn answers(&self, e: &Entry) -> bool {
        self.letter.path != e.letter.path && self.ts >= e.ts && reply_ref(&self.head) == Some(&e.id)
    }
}

pub(super) fn entry_of(m: &Member, owner: usize, l: Letter) -> Entry {
    let text = read_head(&l.path);
    let mut head = Header { first: body(&text).next().unwrap_or_default().replace("**", ""), ..header(&text) };
    if says_no_reply(&text) {
        head.needs_reply = Some(false);
    }
    let mut id = head.id.clone();
    fill(&mut id, &format!("{}\\{}", m.inbox_name(), seq_of(&l.name).map_or_else(|| l.name.clone(), |n| format!("{n:03}"))));
    let mut from = head.from.clone();
    fill(&mut from, &m.peer);
    Entry { owner, ts: epoch(l.modified), letter: l, head, id, from }
}

pub fn letters_from(cfg: &Config, m: &Member, from: &str, since: SystemTime) -> usize {
    letters(&cfg.inbox_dir(m)).into_iter().filter(|l| l.modified > since).filter(|l| entry_of(m, 0, l.clone()).from == from).count()
}

pub fn entries(cfg: &Config) -> Vec<Entry> {
    let of = |(i, m)| letters(&cfg.inbox_dir(m)).into_iter().map(move |l| entry_of(m, i, l));
    cfg.members.iter().enumerate().flat_map(of).collect()
}

