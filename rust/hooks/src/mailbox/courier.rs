use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use jayos_core::providers::util::run_hidden;

use super::*;

const POLL: Duration = Duration::from_secs(3);
const QUEUE_LIMIT: Duration = Duration::from_secs(20);
const BACKOFF: Duration = Duration::from_secs(60);

pub fn courier(go: impl Fn() -> bool) {
    let path = config_path();
    let mut refused: HashMap<String, Instant> = HashMap::new();
    let mut marks = Marks::at(jayos_core::paths::app_data());
    let mut watch = Watch::default();
    let (mut look, mut settings, mut dir) = (true, None, PathBuf::new());
    let mut tick = 0u32;
    while go() {
        let set = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let round = tick.is_multiple_of(20);
        tick = tick.wrapping_add(1);
        if look || round || set != settings {
            settings = set;
            let cfg = Config::load_from(&path).filter(|c| c.enabled);
            dir = cfg.as_ref().map(|c| c.dir.clone()).unwrap_or_default();
            let cfg = cfg.filter(Config::ready);
            let codex = |c: &Config, m: &Member| m.agent == "codex" && m.on && c.waits_for(m);
            let waiting: Vec<_> = cfg.iter().flat_map(|c| c.members.iter().filter(|m| codex(c, m) && !queued(c, m).is_empty()).map(move |m| (c, m))).collect();
            look = !waiting.is_empty();
            if look || round {
                let exe = running_codex();
                let members = |c| Config::visible_members(c, chrono::Utc::now()).into_iter().filter(move |(_, m)| codex(c, m)).map(|(_, m)| m.session.clone());
                marks.show(cfg.iter().filter(|_| exe.is_some()).flat_map(members).collect());
                for (c, m) in waiting {
                    let Some(exe) = &exe else { break };
                    if refused.get(&m.session).is_some_and(|t| t.elapsed() < BACKOFF) {
                        continue;
                    }
                    match hand_over(c, m, SystemTime::now(), |text| queue(exe, &m.session, &text)) {
                        Some(false) => refused.insert(m.session.clone(), Instant::now()),
                        _ => refused.remove(&m.session),
                    };
                }
            }
        }
        look |= watch.wait(&dir, POLL);
    }
}

fn queue(exe: &Path, session: &str, letters: &str) -> bool {
    let text = format!("{LETTER_MARK} {FROM_AN_AI}\n{letters}");
    let mut cmd = Command::new(exe);
    cmd.args(["queue", "--thread", session, "--message", &text]).stdout(Stdio::null()).stderr(Stdio::null());
    matches!(run_hidden(&mut cmd, QUEUE_LIMIT), Some((Ok(Some(s)), ..)) if s.success())
}

fn running_codex() -> Option<PathBuf> {
    let all = jayos_core::processes().into_iter().filter(|p| p.2.eq_ignore_ascii_case("codex.exe"));
    all.filter_map(|p| jayos_core::process_image(p.0)).map(PathBuf::from).next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::{register, send, tests::letter};
    use crate::mailbox::tests::{age, mailbox, tmp};

    #[test]
    fn a_letter_codex_did_not_take_stays_queued() {
        let d = tmp("courier");
        let path = mailbox(&d, "");
        register(&path, "claude", "c1", r"C:\w\A", "", 0).unwrap();
        let c = register(&path, "codex", "x1", r"C:\w\B", "", 0).unwrap();
        let m = c.member_of("x1").unwrap();
        assert_eq!(hand_over(&c, m, SystemTime::now(), |_| panic!("nothing to send")), None);
        let (p, id) = send(&c, &letter("A-Claude", "B-GPT", "hi"), chrono::Local::now()).unwrap();
        age(&p, 5);
        assert_eq!(hand_over(&c, m, SystemTime::now(), |_| false), Some(false));
        assert_eq!(queued(&c, m).len(), 1);
        let told = std::cell::RefCell::new(String::new());
        assert_eq!(hand_over(&c, m, SystemTime::now(), |t| told.replace(t).is_empty()), Some(true));
        assert!(told.borrow().contains(&id) && told.borrow().contains("--from 'B-GPT'"));
        assert!(queued(&c, m).is_empty());
    }
}
