use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::*;

const TAIL: u64 = 256 * 1024;
const LONGEST: usize = 60;

pub fn tidy_title(title: &str) -> String {
    title.replace('|', "/").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(LONGEST).collect()
}

fn last(path: &Path, mark: &str, pick: impl Fn(&Value) -> Option<&str>) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let start = f.metadata().ok()?.len().saturating_sub(TAIL);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    let title = |line: &str| pick(&serde_json::from_str(line).ok()?).map(tidy_title);
    String::from_utf8_lossy(&bytes).lines().rev().filter(|l| l.contains(mark)).filter_map(title).find(|t| !t.is_empty())
}

fn title_in(claude: &Path, codex: &Path, m: &Member, transcript: &str) -> Option<String> {
    let stored = || {
        let name = format!("{}.jsonl", m.session);
        std::fs::read_dir(claude.join("projects")).ok()?.flatten().map(|d| d.path().join(&name)).find(|p| p.is_file())
    };
    match m.agent.as_str() {
        "claude" => {
            let file = Some(PathBuf::from(transcript)).filter(|p| p.is_file()).or_else(stored)?;
            last(&file, "custom-title", |v| v["customTitle"].as_str().filter(|_| v["type"] == "custom-title"))
        }
        "codex" => last(&codex.join("session_index.jsonl"), &m.session, |v| v["thread_name"].as_str().filter(|_| v["id"] == m.session.as_str())),
        _ => None,
    }
}

pub fn title_of(m: &Member, transcript: &str) -> Option<String> {
    title_in(&jayos_core::paths::claude_dir(), &jayos_core::paths::codex_dir(), m, transcript)
}

fn keep(path: &Path, titles: Vec<(&Member, String)>) {
    if titles.iter().any(|(m, t)| m.title != *t) {
        Config::update(path, |c| {
            for (m, title) in titles {
                if let Some(m) = c.member_mut(&m.session) {
                    m.title = title;
                }
            }
        });
    }
}

pub fn note_title(path: &Path, m: &Member, transcript: &str) {
    keep(path, title_of(m, transcript).map(|t| (m, t)).into_iter().collect());
}

pub fn learn_titles(path: &Path, other: impl Fn(&Member) -> Option<String>) {
    if let Some(cfg) = Config::open(path) {
        keep(path, cfg.members.iter().filter_map(|m| Some((m, title_of(m, "").or_else(|| other(m))?))).collect());
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::mailbox::tests::{mailbox, tmp};

    #[test]
    fn the_newest_title_of_a_conversation_counts() {
        let d = tmp("titles");
        let line = |t: &str| json!({ "type": "custom-title", "customTitle": t, "sessionId": "s1" }).to_string();
        let quoted = json!({ "type": "user", "message": line("quoted"), "customTitle": "no" }).to_string();
        std::fs::create_dir_all(d.join("projects/p")).unwrap();
        std::fs::write(d.join("projects/p/s1.jsonl"), [line("old"), line(" 游戏\n|  AI "), quoted, line("")].join("\n")).unwrap();
        std::fs::write(d.join("other.jsonl"), line("handed over")).unwrap();
        let index = [("s2", "first"), ("s3", "someone else"), ("s2", "训练")].map(|(id, t)| json!({ "id": id, "thread_name": t }).to_string());
        std::fs::write(d.join("session_index.jsonl"), index.join("\n")).unwrap();
        let title = |agent: &str, session: &str, transcript: &Path| title_in(&d, &d, &Member::new("n", agent, session), &transcript.to_string_lossy());
        assert_eq!(title("claude", "s1", Path::new("")).as_deref(), Some("游戏 / AI"));
        assert_eq!(title("claude", "s1", &d.join("other.jsonl")).as_deref(), Some("handed over"));
        assert_eq!(title("codex", "s2", Path::new("")).as_deref(), Some("训练"));
        assert_eq!((title("codex", "s9", Path::new("")), title("claude", "s9", Path::new("")), title("deepseek", "s1", Path::new(""))), (None, None, None));
    }

    #[test]
    fn titles_are_kept_and_name_the_session() {
        let d = tmp("titlekeep");
        let p = mailbox(&d, "");
        Config::update(&p, |c| c.members = vec![Member::new("scratch-1-Claude", "claude", "s1"), Member::new("JayOS-GPT-2", "codex", "s2"), Member::new("Claude", "claude", "s3")]).unwrap();
        learn_titles(&p, |m| (m.session == "s1").then(|| "游戏".to_string()));
        let c = Config::load_from(&p).unwrap();
        let shown: Vec<String> = c.members.iter().map(Member::shown).collect();
        assert_eq!(shown, ["游戏", "JayOS 2", "Claude"]);
        assert_eq!(c.recipient("游戏", "JayOS-GPT-2").map(|m| m.session.as_str()), Some("s1"));
        assert!(c.recipient("游戏", "scratch-1-Claude").is_none(), "not to oneself");
    }
}
