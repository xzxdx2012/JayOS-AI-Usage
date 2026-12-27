use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::stored::{Stored, deleted};
use super::*;

const DAY: u64 = 86400;
const FRESH_SECS: i64 = 3600;

fn since(t: SystemTime, now: SystemTime) -> u64 {
    now.duration_since(t).unwrap_or_default().as_secs()
}

pub fn old_letters(cfg: &Config, now: SystemTime) -> Vec<PathBuf> {
    let keep = u64::from(cfg.keep_days) * DAY;
    if keep == 0 {
        return Vec::new();
    }
    let all = entries(cfg);
    let mut out = Vec::new();
    for (i, m) in cfg.members.iter().enumerate() {
        let done = delivered_names(cfg, m);
        let log = log_of(cfg, m);
        let just_handed = |name: &str| {
            let at = log.delivered.iter().zip(&log.at).rfind(|(n, at)| *n == name && !at.is_empty());
            at.and_then(|(_, at)| chrono::DateTime::parse_from_rfc3339(at).ok()).is_some_and(|t| since(t.into(), now) < keep)
        };
        let expired = letters(&cfg.inbox_dir(m).join(EXPIRED_DIR));
        let mine = || all.iter().filter(|e| e.owner == i);
        let last = mine().map(|e| &e.letter).chain(&expired).filter_map(|l| seq_of(&l.name)).max();
        let old = |l: &Letter, days: u64| since(l.modified, now) >= days && (last.is_none() || seq_of(&l.name) != last);
        let ended = mine().filter(|e| old(&e.letter, keep) && done.contains(&e.letter.name) && !just_handed(&e.letter.name) && !wants_answer(cfg, &all, e));
        let shown = expired.iter().filter(|l| old(l, keep + TTL_SECS));
        out.extend(ended.map(|e| &e.letter).chain(shown).map(|l| l.path.clone()));
    }
    out
}

pub(super) fn wants_answer(cfg: &Config, all: &[Entry], e: &Entry) -> bool {
    let me = &cfg.members[e.owner].name;
    let answered = |r: &Entry| r.answers(e) || r.ts > e.ts && r.from == *me && cfg.members[r.owner].name == e.from;
    e.head.needs_reply == Some(true) && cfg.members.iter().any(|m| m.name == e.from) && !all.iter().any(answered)
}

fn removed(m: &Member, listening: &[String], stored: &Stored, prompted: &HashMap<String, u64>, now: SystemTime) -> bool {
    let began = m.agent != "claude" || prompted.contains_key(&m.session) || !seen_within(&m.last_seen, now.into(), DAY as i64);
    let waits = m.agent != "codex" && listening.contains(&m.session);
    began && deleted(stored, &m.agent, &m.session) && !waits && !seen_within(&m.last_seen, now.into(), FRESH_SECS)
}

fn away(cfg: &Config, m: &Member, now: SystemTime) -> bool {
    !seen_within(&m.last_seen, now.into(), i64::from(cfg.keep_days) * DAY as i64) && queued(cfg, m).is_empty()
}

fn gone(cfg: &Config, listening: &[String], now: SystemTime) -> Vec<String> {
    let old: HashSet<PathBuf> = old_letters(cfg, now).into_iter().collect();
    let all = entries(cfg);
    let empty = |m: &Member| {
        let dir = cfg.inbox_dir(m);
        let left = [letters(&dir), letters(&dir.join(EXPIRED_DIR))].concat();
        let last = left.iter().max_by_key(|l| seq_of(&l.name));
        let spare = |l: &Letter| {
            last == Some(l) && since(l.modified, now) >= u64::from(cfg.keep_days) * DAY && !all.iter().any(|e| e.letter == *l && wants_answer(cfg, &all, e))
        };
        left.iter().all(|l| old.contains(&l.path) || spare(l))
    };
    let legacy = |m: &Member| cfg.sessions.contains(&m.session) || cfg.claude_sessions.contains(&m.session);
    let leaves = |m: &&Member| m.on && !m.last_seen.is_empty() && !legacy(m) && !listening.contains(&m.session) && away(cfg, m, now) && empty(m);
    cfg.members.iter().filter(leaves).map(|m| m.session.clone()).collect()
}

fn only_ours(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|rd| {
        rd.flatten().all(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if e.path().is_dir() { name == EXPIRED_DIR && only_ours(&e.path()) } else { name == MEMBER_LOG || [".md", ".guard", ".claim", ".tmp"].iter().any(|x| name.ends_with(x)) }
        })
    })
}

pub fn tidy(path: &Path, listening: &[String], stored: &Stored, now: SystemTime, discard: impl Fn(&Config, &[PathBuf]) -> bool) -> (usize, usize) {
    if let Some(dir) = path.parent() {
        drop_dead_markers(dir);
    }
    let Some(cfg) = Config::open(path) else { return (0, 0) };
    cfg.members.iter().for_each(|m| sweep(&cfg, m, now));
    if cfg.keep_days == 0 {
        return (0, 0);
    }
    let prompted = read_prompts(&cfg);
    let leaving = gone(&cfg, listening, now);
    let old = old_letters(&cfg, now);
    if !old.is_empty() && !discard(&cfg, &old) {
        return (0, 0);
    }
    let mut left = 0;
    if !leaving.is_empty() || cfg.members.iter().any(|m| removed(m, listening, stored, &prompted, now)) {
        Config::update(path, |c| {
            let all = c.clone();
            c.members.retain(|m| {
                let dir = all.inbox_dir(m);
                let goes = leaving.contains(&m.session) && away(&all, m, now) || removed(m, listening, stored, &prompted, now);
                !(goes && (!dir.exists() || only_ours(&dir) && discard(&all, &[dir])))
            });
            left = all.members.len() - c.members.len();
            let here = |s: &String| all.member_of(s).is_none() || c.members.iter().any(|m| m.session == *s);
            c.sessions.retain(here);
            c.claude_sessions.retain(here);
        });
    }
    (old.len(), left)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{age, mailbox, tmp};
    use super::*;
    use jayos_core::files::Temp;

    const D: u64 = DAY;

    fn setup(tag: &str) -> (Temp, PathBuf) {
        let d = tmp(tag);
        let ago = |days: i64| (chrono::Utc::now() - chrono::Duration::days(days)).to_rfc3339();
        let p = mailbox(&d, "");
        let mut c = Config::load_from(&p).unwrap();
        for (n, a, s, days) in [("A", "claude", "sa", 0), ("B", "codex", "sb", 0), ("C", "claude", "sc", 40)] {
            c.members.push(Member { last_seen: ago(days), ..Member::new(n, a, s) });
            std::fs::create_dir_all(d.join(n)).unwrap();
        }
        c.save_to(&p).unwrap();
        (d, p)
    }

    fn put(d: &Path, to: &str, name: &str, from: &str, wants: bool, days: u64, delivered: bool) {
        let p = d.join(to).join(name);
        std::fs::write(&p, format!("发件人：{from}\n收件人：{to}\n编号：{to}-{}\n要不要回：{}\n\nhi", seq_of(name).unwrap(), if wants { "要" } else { "不用" })).unwrap();
        age(&p, days * D + 60);
        if delivered {
            let log = format!("{to}/{MEMBER_LOG}");
            let mut l = ReadLog::load(d, &log);
            l.delivered.push(name.into());
            l.at.push((chrono::Utc::now() - chrono::Duration::days(days as i64) - chrono::Duration::minutes(1)).to_rfc3339());
            l.save(d, &log).unwrap();
        }
    }

    fn delete(_: &Config, all: &[PathBuf]) -> bool {
        all.iter().all(|p| if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) }.is_ok())
    }

    fn run(p: &Path, listening: &[&str], stored: &Stored) -> (usize, usize) {
        let listening: Vec<String> = listening.iter().map(|s| s.to_string()).collect();
        tidy(p, &listening, stored, SystemTime::now(), delete)
    }

    fn names(d: &Path) -> Vec<String> {
        letters(d).into_iter().map(|l| l.name).collect()
    }

    #[test]
    fn only_old_letters_that_are_done_go() {
        let (d, p) = setup("tidy");
        put(&d, "B", "001_done.md", "A", false, 40, true);
        put(&d, "B", "002_unanswered.md", "C", true, 40, true);
        put(&d, "B", "003_answered.md", "A", true, 40, true);
        put(&d, "B", "004_queued.md", "A", false, 5, false);
        put(&d, "C", "001_late.md", "A", false, 8, false);
        put(&d, "B", "005_young.md", "A", false, 29, true);
        put(&d, "A", "001_answer.md", "B", false, 35, true);
        put(&d, "A", "002_last.md", "B", false, 31, true);
        std::fs::create_dir_all(d.join("附件")).unwrap();
        std::fs::write(d.join("附件/big.md"), "x").unwrap();
        age(&d.join("附件/big.md"), 400 * D);
        std::fs::create_dir_all(d.join("B").join(EXPIRED_DIR)).unwrap();
        for (n, days) in [("000_x.md", 38), ("000_y.md", 36)] {
            let f = d.join("B").join(EXPIRED_DIR).join(n);
            std::fs::write(&f, "x").unwrap();
            age(&f, days * D);
        }
        let now = SystemTime::now();
        assert_eq!(run(&p, &["sc"], &Stored::new()), (4, 0));
        assert_eq!(names(&d.join("B")), ["002_unanswered.md", "004_queued.md", "005_young.md"]);
        assert_eq!(names(&d.join("B").join(EXPIRED_DIR)), ["000_y.md"]);
        assert_eq!(names(&d.join("A")), ["002_last.md"], "the next number comes from it");
        assert_eq!((names(&d.join("C")).len(), names(&d.join("C").join(EXPIRED_DIR))), (0, vec!["001_late.md".to_string()]), "nobody read it for a week");
        assert!(d.join("附件/big.md").is_file());
        assert_eq!(run(&p, &["sc"], &Stored::new()), (0, 0), "nothing twice");

        let c = Config::load_from(&p).unwrap();
        let (_, id) = crate::mail::send(&c, &crate::mail::tests::letter("B", "A", "new"), chrono::Local::now()).unwrap();
        assert_eq!(id, "A-3");
        assert!(take_at(&c, &c.members[0], now + Duration::from_secs(10)).unwrap().contains("A-3"));
    }

    #[test]
    fn keep_everything_and_failures_change_nothing() {
        let (d, p) = setup("tidykeep");
        put(&d, "B", "001_done.md", "A", false, 400, true);
        put(&d, "B", "002_last.md", "A", false, 400, true);
        let now = SystemTime::now();
        assert_eq!(tidy(&p, &[], &Stored::new(), now, |_, _| false), (0, 0), "no bin: nothing is dropped");
        assert_eq!(Config::load_from(&p).unwrap().members.len(), 3);
        Config::update(&p, |c| c.keep_days = 0).unwrap();
        assert_eq!(run(&p, &[], &Stored::new()), (0, 0));
        assert_eq!(names(&d.join("B")).len(), 2);
        assert_eq!(serde_json::from_str::<Config>("{}").unwrap().keep_days, 30);
    }

    #[test]
    fn sessions_long_gone_leave_with_their_folder() {
        let (d, p) = setup("tidygone");
        put(&d, "C", "001_x.md", "A", false, 41, true);
        put(&d, "C", "002_y.md", "A", false, 40, true);
        assert_eq!(run(&p, &["sc"], &Stored::new()), (1, 0), "it is listening");
        put(&d, "C", "003_z.md", "A", false, 3, false);
        assert_eq!(run(&p, &[], &Stored::new()).1, 0);
        std::fs::remove_file(d.join("C/003_z.md")).unwrap();
        std::fs::write(d.join("C/mine.txt"), "x").unwrap();
        assert_eq!(run(&p, &[], &Stored::new()).1, 0);
        std::fs::remove_file(d.join("C/mine.txt")).unwrap();
        assert_eq!(run(&p, &[], &Stored::new()).1, 1);
        assert!(!d.join("C").exists());
        let left: Vec<String> = Config::load_from(&p).unwrap().members.into_iter().map(|m| m.name).collect();
        assert_eq!(left, ["A", "B"]);
        assert_eq!(crate::mail::register(&p, "claude", "sc", r"C:\w\C", "", 0).unwrap().members.len(), 3);
    }

    #[test]
    fn a_deleted_conversation_leaves_with_its_letters() {
        let (d, p) = setup("tidydel");
        let now = SystemTime::now();
        let old = (chrono::Utc::now() - chrono::Duration::hours(2)).to_rfc3339();
        Config::update(&p, |c| {
            c.members.iter_mut().for_each(|m| m.last_seen = old.clone());
            c.sessions = vec!["sb".into()];
        })
        .unwrap();
        put(&d, "B", "001_x.md", "C", true, 1, false);
        put(&d, "A", "001_y.md", "B", true, 40, true);
        put(&d, "A", "002_z.md", "C", false, 1, true);
        let stored = |claude: &[&str], codex: &[&str]| -> Stored {
            [("claude", claude), ("codex", codex)].into_iter().map(|(a, n)| (a.to_string(), n.iter().map(|x| format!("{x}.jsonl")).collect())).collect()
        };
        assert_eq!(run(&p, &[], &stored(&["sa", "sc"], &["sb"])), (0, 0), "all still there");
        assert_eq!(tidy(&p, &[], &stored(&["sa", "sc"], &["other"]), now, |_, _| false), (0, 0), "no bin: it stays");
        assert_eq!(run(&p, &["sb"], &stored(&["sa", "sc"], &["other"])), (0, 1), "the notch listens for Codex, so that says nothing");
        assert!(!d.join("B").exists());
        let c = Config::load_from(&p).unwrap();
        assert_eq!(c.members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["A", "C"]);
        assert!(c.sessions.is_empty());
        assert_eq!(run(&p, &[], &Stored::new()), (1, 0), "nobody is left to answer");
        assert_eq!(names(&d.join("A")), ["002_z.md"]);
        assert_eq!(run(&p, &[], &stored(&["sc"], &["other"])), (0, 0), "a conversation that never began has no file yet");
        note_prompt(&c, "sa");
        assert_eq!(run(&p, &["sa"], &stored(&["sc"], &["other"])), (0, 0), "it is listening");
        assert_eq!(run(&p, &[], &stored(&["sc"], &["other"])), (0, 1));
        assert!(!d.join("A").exists());
    }

    #[test]
    fn markers_of_dead_listeners_are_swept() {
        let (d, p) = setup("tidymark");
        let marker = d.join("mailbox-wait-sa.json");
        std::fs::write(&marker, r#"{"pid":0,"session":"sa"}"#).unwrap();
        run(&p, &[], &Stored::new());
        assert!(!marker.exists());
    }
}
