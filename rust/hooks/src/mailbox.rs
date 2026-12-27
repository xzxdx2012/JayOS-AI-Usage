use std::time::Duration;

mod config;
mod letters;
mod delivery;
mod wait;
mod status;
mod serve;
mod courier;
mod watch;
mod tidy;
mod stored;
mod titles;

pub use config::*;
pub use letters::*;
pub use delivery::*;
pub use wait::*;
pub use status::*;
pub use serve::serve;
pub use courier::courier;
pub use watch::Watch;
pub use tidy::tidy;
pub use stored::{Stored, stored};
pub use titles::*;

pub const READ_LOG: &str = "已读.json";
pub const CLAUDE_LOG: &str = "已送达Claude.json";
pub const PEER_READ_LOG: &str = "Claude已读.json";
pub const MEMBER_LOG: &str = "已送达.json";
pub const PROMPT_LOG: &str = "提示记录.json";
pub const EXPIRED_DIR: &str = "过期";
const SETTLE: Duration = Duration::from_secs(2);
pub const MAX_QUEUED: usize = 50;
pub const MAX_HOPS: usize = 20;
pub const MAX_PER_HOUR: usize = 30;
pub const TTL_SECS: u64 = 7 * 86400;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use jayos_core::files::Temp;
    use std::path::{Path, PathBuf};
    use std::time::SystemTime;
    use serde_json::Value;

    pub fn mailbox(d: &Path, folder: &str) -> PathBuf {
        let path = d.join("mailbox.json");
        let dir = d.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        Config { enabled: true, dir, ..Config::default() }.save_to(&path).unwrap();
        path
    }

    pub fn tmp(tag: &str) -> Temp {
        let d = Temp::new(&format!("mailbox-{tag}"));
        for inbox in ["给GPT", "给Claude"] {
            std::fs::create_dir(d.join(inbox)).unwrap();
        }
        d
    }

    pub(super) fn cfg(dir: &Path) -> Config {
        Config { enabled: true, dir: dir.to_path_buf(), sessions: vec!["s1".into()], idle_wait_secs: 0, ..Config::default() }.normalized()
    }

    pub fn age(p: &Path, secs: u64) {
        let f = std::fs::File::options().write(true).open(p).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(secs)).unwrap();
    }

    pub(super) fn letter(dir: &Path, name: &str) {
        put(dir, "给GPT", name, "hi", 10);
    }

    fn put(dir: &Path, inbox: &str, name: &str, text: &str, secs: u64) {
        std::fs::create_dir_all(dir.join(inbox)).unwrap();
        let p = dir.join(inbox).join(name);
        std::fs::write(&p, text).unwrap();
        age(&p, secs);
    }

    fn two(dir: &Path) -> Config {
        let mut c = Config { enabled: true, dir: dir.to_path_buf(), idle_wait_secs: 0, ..Config::default() };
        c.members = vec![Member::new("A", "claude", "sa"), Member::new("B", "codex", "sb")];
        c
    }

    fn shown(c: &Config, name: &str) -> Sent {
        timeline(c).letters.into_iter().find(|l| l.name == name).unwrap()
    }

    #[test]
    fn delivers_all_ready_letters_in_one_instruction() {
        let d = tmp("order");
        let c = cfg(&d);
        letter(&d, "010-b.md");
        letter(&d, "002-a.md");
        letter(&d, "notes.txt");
        let m = &c.members[0];
        let first = take(&c, m).unwrap();
        let r: Value = serde_json::from_str(&first).unwrap();
        assert_eq!(r["decision"], "block");
        assert_eq!(r.as_object().unwrap().len(), 2, "only decision and reason");
        let reason = r["reason"].as_str().unwrap();
        assert!(reason.find("002-a.md").unwrap() < reason.find("010-b.md").unwrap(), "oldest first");
        assert_eq!(take(&c, m), None);
        assert_eq!(ReadLog::load(&d, READ_LOG).delivered, vec!["002-a.md", "010-b.md"]);
    }

    #[test]
    fn letters_in_the_members_own_read_log_are_never_redelivered() {
        let d = tmp("ownlog");
        let mut c = cfg(&d);
        c.claude_sessions = vec!["cl1".into()];
        let c = c.normalized();
        let y = c.member_of("cl1").unwrap().clone();
        put(&d, "给Claude", "001_a.md", "x", 10);
        put(&d, "给Claude", "002_b.md", "x", 10);
        std::fs::write(d.join(PEER_READ_LOG), r#"{"delivered":["001_a.md"],"at":[]}"#).unwrap();
        let out = take(&c, &y).unwrap();
        assert!(out.contains("002_b.md") && !out.contains("001_a.md"));
        assert_eq!(take(&c, &y), None);
        assert_eq!(ReadLog::load(&d, CLAUDE_LOG).delivered, vec!["002_b.md"]);
    }

    #[test]
    fn other_sessions_and_disabled_are_untouched() {
        let d = tmp("filter");
        let mut c = cfg(&d);
        assert!(c.applies("s1") && !c.applies("other") && !c.applies(""));
        c.enabled = false;
        assert!(!c.applies("s1"));
        c.enabled = true;
        c.members[0].on = false;
        assert!(!c.applies("s1"));
    }

    #[test]
    fn unsettled_letter_waits_and_blocks_later_ones() {
        let d = tmp("settle");
        let c = cfg(&d);
        std::fs::write(d.join("给GPT").join("001.md"), "half").unwrap();
        letter(&d, "002.md");
        assert_eq!(take(&c, &c.members[0].clone()), None);
    }

    #[test]
    fn duplicate_ids_are_delivered_once() {
        let d = tmp("dupe");
        let c = two(&d);
        let l = |id: &str| format!("发件人：A\n收件人：B\n编号：{id}\n\nhi");
        put(&d, "B", "001_x.md", &l("B-1"), 10);
        put(&d, "B", "002_copy.md", &l("B-1"), 10);
        let b = c.members[1].clone();
        let out = take(&c, &b).unwrap();
        assert!(out.contains("001_x.md") && !out.contains("002_copy.md"));
        assert_eq!(take(&c, &b), None);
        assert_eq!(ReadLog::load(&d, "B/已送达.json").delivered.len(), 2, "the copy is marked, not handed over");
    }

    #[test]
    fn long_reply_chain_pauses_until_a_human_prompts() {
        let d = tmp("hops");
        let c = two(&d);
        for n in 1..=22usize {
            let (from, to) = if n % 2 == 1 { ("A", "B") } else { ("B", "A") };
            let reply = if n == 1 { String::new() } else { format!("回复：L{}\n", n - 1) };
            put(&d, to, &format!("{n:03}_x.md"), &format!("发件人：{from}\n收件人：{to}\n编号：L{n}\n{reply}\nhi"), 1000 - n as u64);
        }
        let all = entries(&c);
        let last = all.iter().find(|e| e.id == "L21").unwrap();
        assert_eq!(hops(&c, &read_prompts(&c), &all, last), 21);
        let b = c.members[1].clone();
        let out = take(&c, &b).unwrap();
        assert!(out.contains("L19") && !out.contains("L21"), "{out}");
        assert!(out.contains("后面还有 1 封"));
        assert_eq!(take(&c, &b), None, "paused");
        assert_eq!(shown(&c, "021_x.md").fate, Fate::Paused);
        note_prompt(&c, "sa");
        assert!(take(&c, &b).unwrap().contains("L21"), "a human prompt resets the count");
    }

    #[test]
    fn old_undelivered_letters_move_to_expired() {
        let d = tmp("ttl");
        let c = cfg(&d);
        let g = c.members[0].clone();
        put(&d, "给GPT", "001_old.md", "x", TTL_SECS + 100);
        put(&d, "给GPT", "002_new.md", "x", 10);
        let out = take(&c, &g).unwrap();
        assert!(out.contains("002_new.md") && !out.contains("001_old.md"));
        assert!(d.join("给GPT").join(EXPIRED_DIR).join("001_old.md").is_file());
        assert!(!d.join("给GPT").join("001_old.md").exists());
        assert_eq!(shown(&c, "001_old.md").fate, Fate::Expired);
    }

    #[test]
    fn header_and_timeline() {
        let h = header("发件人：A\n收件人：B\n编号：B-3\n回复：A-2\n要不要回：不用\n最晚什么时候要：今晚\n一句话结论：好的\n\n回 给GPT\\003\n");
        assert_eq!((h.from.as_str(), h.id.as_str(), h.reply_id.as_str()), ("A", "B-3", "A-2"));
        assert_eq!(h.needs_reply, Some(false));
        assert_eq!(h.summary, "好的");
        assert_eq!(h.replies_to, "给GPT\\003");
        assert_eq!(reply_ref(&header("回 给GPT\\003\n")), Some("给GPT\\003"));
        let d = tmp("timeline");
        let mut c = cfg(&d);
        c.claude_sessions = vec!["cl1".into()];
        let c = c.normalized();
        letter(&d, "003_x.md");
        letter(&d, "004_y.md");
        put(&d, "给Claude", "001_r.md", "要不要回：要\n一句话结论：收到\n回 给GPT\\003\n", 10);
        take_at(&c, &c.members[0], SystemTime::now());
        let find = |name: &str| shown(&c, name);
        assert_eq!(find("003_x.md").fate, Fate::Replied);
        assert_eq!(find("003_x.md").to.name, "GPT");
        let r = find("001_r.md");
        assert_eq!((r.from.agent.as_str(), r.to.agent.as_str()), ("codex", "claude"));
        assert_eq!((r.open, r.first.as_str()), (true, "回 给GPT\\003"));
        assert!(!find("003_x.md").open);
        assert_eq!(find("003_x.md").first, "hi");
        assert_eq!(find("004_y.md").fate, Fate::Delivered, "the batch took both");
        assert_eq!(r.fate, Fate::Queued);
    }

    #[test]
    fn quoted_lines_in_the_body_are_not_the_header() {
        let h = header("发件人：A\n收件人：B\n编号：B-1\n要不要回：要\n\n回复如下：\n> 发件人：C\n> 编号：C-9\n> 要不要回：不用\n回 给GPT\\003\n");
        assert_eq!((h.from.as_str(), h.id.as_str(), h.reply_id.as_str(), h.needs_reply), ("A", "B-1", "", Some(true)));
        assert_eq!(h.replies_to, "给GPT\\003");
        assert_eq!(header("\u{feff}发件人：A\n").from, "A", "saved by Windows PowerShell");
        let h = header("编号：B-1\n编号：B-2\n回复 的话\n");
        assert_eq!((h.id.as_str(), h.reply_id.as_str()), ("B-1", ""), "the first one counts, and a key has a colon");
    }

    #[test]
    fn a_folder_that_refuses_every_claim_gives_up() {
        let d = tmp("claims");
        for seq in 1..=CLAIM_TRIES + 1 {
            std::fs::write(d.join(format!(".{seq}.claim")), "").unwrap();
        }
        assert!(post(&d, 0, |_| ("x.md".into(), String::new())).is_err());
    }

    #[test]
    fn the_command_survives_a_folder_name_with_a_space() {
        let full = r"C:\Users\Ann Lee\jayos.exe";
        assert_eq!(spelled(r"C:\JayOS\jayos.exe", None, true), "C:/JayOS/jayos.exe");
        assert_eq!(spelled(full, Some(r"C:\Users\ANNLEE~1\jayos.exe".into()), true), "C:/Users/ANNLEE~1/jayos.exe");
        assert_eq!(spelled(full, Some(full.into()), false), "\"C:/Users/Ann Lee/jayos.exe\"");
        assert_eq!(spelled(full, None, true), "& \"C:/Users/Ann Lee/jayos.exe\"");
    }

    #[test]
    fn a_letter_that_wants_no_answer_waits_for_none() {
        for yes in ["收到，已独核9329帧。无需再下载或回信。", "已确认，不用回。", "好了\n\n不必回复", "Thanks. No reply needed.", "请勿回复", "不用回信给我", "无需回复本信", "Do not reply to this letter."] {
            assert!(says_no_reply(yes), "{yes}");
        }
        for no in ["要不要回：要\n\n看完请回信", "不用等我回信，先做", "无需下载。做完请回信", "不要改文件，改完回复我", "不用回退", "请核对，不要忘了回信", "请勿忘记回复", "先别急，不要回复用户，查完回信给我。", "不要回复给Codex", "Don't reply to the user yet; send me the numbers first."] {
            assert!(!says_no_reply(no), "{no}");
        }
        let d = tmp("noreply");
        let c = two(&d);
        put(&d, "B", "001_信.md", "发件人：A\n收件人：B\n编号：B-1\n要不要回：要\n\n收到。无需再下载或回信。\n", 10);
        put(&d, "B", "002_信.md", "发件人：A\n收件人：B\n编号：B-2\n要不要回：要\n\n请核对\n", 10);
        take(&c, &c.members[1]).unwrap();
        let open = |name: &str| shown(&c, name).open;
        assert_eq!((open("001_信.md"), open("002_信.md")), (false, true));
        let (p, _) = crate::mail::send(&c, &crate::mail::tests::letter("A", "B", "已收到，不用回信"), chrono::Local::now()).unwrap();
        assert!(std::fs::read_to_string(p).unwrap().contains("要不要回：不用"));
    }

    #[test]
    fn reminder_and_queue() {
        let d = tmp("status");
        let c = cfg(&d);
        let g = c.members[0].clone();
        assert_eq!(reminder(&c, &g, "UserPromptSubmit"), None);
        letter(&d, "001.md");
        let r: Value = serde_json::from_str(&reminder(&c, &g, "UserPromptSubmit").unwrap()).unwrap();
        assert_eq!(r["hookSpecificOutput"]["hookEventName"], "UserPromptSubmit");
        assert_eq!(timeline(&c).queued, 1);
        assert_eq!(seq_of("012-x.md"), Some(12));
    }
}
