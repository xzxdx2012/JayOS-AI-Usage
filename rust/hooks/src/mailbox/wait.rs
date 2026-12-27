use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use jayos_core::files::{drop_left_over, read_json};
use jayos_core::open_process;
use serde_json::{Value, json};
use windows::Win32::Foundation::{FILETIME, HANDLE, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, PROCESS_MODE_BACKGROUND_BEGIN, PROCESS_MODE_BACKGROUND_END,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, SetPriorityClass, WaitForSingleObject,
};
use windows::core::Owned;

use super::*;

const POLL: Duration = Duration::from_secs(3);
const CLOCK_SLACK: i64 = 60;

pub const FOREVER: u64 = u64::MAX;

fn marker_path(dir: &Path, session: &str) -> PathBuf {
    let safe: String = session.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(64).collect();
    dir.join(format!("mailbox-wait-{safe}.json"))
}

pub fn clear_listening(session: &str) {
    let _ = std::fs::remove_file(marker_path(&jayos_core::paths::app_data(), session));
}

pub(super) struct Marks {
    dir: PathBuf,
    shown: Vec<String>,
}

impl Marks {
    pub(super) fn at(dir: PathBuf) -> Marks {
        Marks { dir, shown: Vec::new() }
    }

    pub(super) fn show(&mut self, now: Vec<String>) {
        for s in self.shown.iter().filter(|s| !now.contains(s) && self.ours(s)) {
            let _ = std::fs::remove_file(marker_path(&self.dir, s));
        }
        for s in now.iter().filter(|s| !self.shown.contains(s)) {
            note(&marker_path(&self.dir, s), &json!({ "pid": std::process::id(), "session": s, "since": chrono::Local::now().to_rfc3339() }));
        }
        self.shown = now;
    }

    fn ours(&self, session: &str) -> bool {
        read_json::<Value>(&marker_path(&self.dir, session)).is_some_and(|v| v["pid"] == std::process::id())
    }
}

impl Drop for Marks {
    fn drop(&mut self) {
        self.show(Vec::new());
    }
}

fn running(process: &Owned<HANDLE>) -> bool {
    unsafe { WaitForSingleObject(**process, 0) == WAIT_TIMEOUT }
}

pub(super) fn alive(pid: u32) -> bool {
    open_process(pid, PROCESS_SYNCHRONIZE).is_some_and(|h| running(&h))
}

fn started(pid: u32) -> Option<i64> {
    let h = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let [mut made, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    unsafe { GetProcessTimes(*h, &mut made, &mut exit, &mut kernel, &mut user) }.ok()?;
    let ticks = u64::from(made.dwHighDateTime) << 32 | u64::from(made.dwLowDateTime);
    Some((ticks / 10_000_000) as i64 - 11_644_473_600)
}

fn held(marker: &Value) -> bool {
    let Some(pid) = marker["pid"].as_u64().map(|p| p as u32) else { return false };
    let since = marker["since"].as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|t| t.timestamp());
    alive(pid) && since.zip(started(pid)).is_none_or(|(since, born)| born <= since + CLOCK_SLACK)
}

fn markers(dir: &Path) -> Vec<(PathBuf, Value)> {
    let ours = |p: &PathBuf| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("mailbox-wait-")) && p.extension().is_some_and(|e| e == "json");
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(ours);
    files.filter_map(|p| read_json(&p).map(|v| (p, v))).collect()
}

pub(super) fn listening_in(dir: &Path) -> Vec<String> {
    markers(dir).into_iter().filter(|(_, v)| held(v)).filter_map(|(_, v)| Some(v["session"].as_str()?.to_string())).collect()
}

pub fn listening_sessions() -> Vec<String> {
    listening_in(&jayos_core::paths::app_data())
}

pub(super) fn drop_dead_markers(dir: &Path) {
    for (path, _) in markers(dir).iter().filter(|(_, v)| !held(v)) {
        let _ = std::fs::remove_file(path);
    }
    drop_left_over(dir);
}

pub(super) struct Listener<'a> {
    pub(super) session: &'a str,
    pub(super) marks: Marks,
    pub(super) after: Duration,
    pub(super) poll: Duration,
}

impl Listener<'_> {
    pub(super) fn hear(self, load: &dyn Fn() -> Option<Config>, alive: &dyn Fn() -> bool) -> Option<String> {
        let start = Instant::now();
        while alive() && self.marks.ours(self.session) {
            if let Some(waited) = start.elapsed().checked_sub(self.after) {
                let cfg = load().filter(|c| c.applies(self.session) && waited.as_secs() < c.idle_wait_secs)?;
                if let Some(text) = take_text(&cfg, cfg.member_of(self.session)?, SystemTime::now()) {
                    return Some(text);
                }
            }
            std::thread::sleep(self.poll);
        }
        None
    }
}

pub fn listen(session: &str, chain: &[u32], after: Duration) -> Option<String> {
    Config::load().filter(|c| c.applies(session))?;
    let mut marks = Marks::at(jayos_core::paths::app_data());
    marks.show(vec![session.to_string()]);
    let watched: Vec<_> = chain.iter().take(2).filter_map(|p| open_process(*p, PROCESS_SYNCHRONIZE)).collect();
    let background = |mode| unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), mode);
    };
    background(PROCESS_MODE_BACKGROUND_BEGIN);
    let heard = Listener { session, marks, after, poll: POLL }.hear(&Config::load, &|| watched.iter().all(running));
    background(PROCESS_MODE_BACKGROUND_END);
    heard
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mailbox::tests::{age, cfg, letter, tmp};
    use jayos_core::files::Temp;
    use std::cell::Cell;

    fn listener(d: &Temp, after: Duration) -> Listener<'static> {
        let mut marks = Marks::at(d.to_path_buf());
        marks.show(vec!["s1".into()]);
        Listener { session: "s1", marks, after, poll: Duration::from_millis(5) }
    }

    fn waiting(d: &Temp) -> Config {
        Config { idle_wait_secs: FOREVER, ..cfg(d) }
    }

    #[test]
    fn letters_wait_while_a_question_is_open() {
        let d = tmp("ask");
        letter(&d, "001.md");
        let (rounds, looked) = (Cell::new(0), Cell::new(0));
        let load = || {
            looked.set(looked.get() + 1);
            Some(waiting(&d))
        };
        let hear = |after, act: &dyn Fn(u32) -> bool| {
            rounds.set(0);
            listener(&d, after).hear(&load, &|| {
                rounds.set(rounds.get() + 1);
                act(rounds.get())
            })
        };
        assert_eq!(hear(Duration::from_secs(60), &|n| n < 4), None);
        let went_on = |n| {
            if n == 2 {
                std::fs::remove_file(marker_path(&d, "s1")).unwrap();
            }
            true
        };
        assert_eq!((hear(Duration::from_secs(60), &went_on), rounds.get(), looked.get()), (None, 2, 0), "the user went on in the terminal");
        assert!(hear(Duration::from_millis(20), &|_| true).is_some_and(|text| text.contains("001.md")));
    }

    #[test]
    fn a_listener_picks_up_a_late_letter_and_obeys_the_settings() {
        let d = tmp("wait");
        let c = waiting(&d);
        let rounds = Cell::new(0);
        let below = |n: u32| {
            rounds.set(rounds.get() + 1);
            rounds.get() <= n
        };
        let hear = |load: &dyn Fn() -> Option<Config>, alive: &dyn Fn() -> bool| {
            rounds.set(0);
            listener(&d, Duration::ZERO).hear(load, alive)
        };
        assert_eq!(hear(&|| Some(c.clone()), &|| below(3)), None);
        assert_eq!(rounds.get(), 4);
        assert!(!marker_path(&d, "s1").exists());
        assert_eq!(hear(&|| Some(Config { enabled: rounds.get() < 3, ..c.clone() }), &|| below(9)), None);
        assert_eq!(rounds.get(), 3);
        assert_eq!(hear(&|| Some(Config { idle_wait_secs: 0, ..c.clone() }), &|| below(9)), None);
        assert_eq!(rounds.get(), 1);
        let late = || {
            if rounds.get() == 2 {
                letter(&d, "005.md");
            }
            below(9)
        };
        let Some(text) = hear(&|| Some(c.clone()), &late) else { panic!("no letter") };
        assert!(text.contains("005.md") && !text.contains("decision"));
        assert_eq!(rounds.get(), 3);
    }

    #[test]
    fn a_marker_of_a_dead_or_another_process_is_not_listening() {
        let d = crate::mailbox::tests::tmp("markers");
        let put = |session: &str, pid: u32, since: chrono::DateTime<chrono::Local>| {
            let marker = json!({ "pid": pid, "session": session, "since": since.to_rfc3339() });
            std::fs::write(d.join(format!("mailbox-wait-{session}.json")), marker.to_string()).unwrap();
        };
        let now = chrono::Local::now();
        let mut child = std::process::Command::new("cmd").args(["/c", "exit"]).spawn().unwrap();
        child.wait().unwrap();
        put("live", std::process::id(), now);
        put("dead", child.id(), now);
        put("reused", std::process::id(), now - chrono::Duration::days(1));
        for (name, secs) in [("stats-v1.json.7.0.tmp", 7200), ("mailbox.json.7.1.tmp", 7200), ("state.json.7.2.tmp", 0)] {
            std::fs::write(d.join(name), "").unwrap();
            age(&d.join(name), secs);
        }
        assert_eq!(listening_in(&d), ["live"]);
        drop_dead_markers(&d);
        assert_eq!(markers(&d).len(), 1);
        assert_eq!(["stats-v1.json.7.0.tmp", "mailbox.json.7.1.tmp", "state.json.7.2.tmp"].map(|f| d.join(f).exists()), [false, false, true], "only what a dead process left behind");
        assert!(d.join("mailbox-wait-live.json").is_file());
    }
}
