use std::sync::Mutex;
use std::time::Duration;

use jayos_core::lock;
use jayos_hooks::mailbox::{self as mb, Config, Fate, Sent, Side, Timeline};

use crate::view::{Relay, relay_of};

const EVERY: Duration = Duration::from_millis(1500);
const RECOUNT: u32 = 20;
static NOW: Mutex<(Option<Relay>, Option<usize>)> = Mutex::new((None, None));

pub fn queued() -> Option<usize> {
    lock(&NOW).1
}

pub fn line() -> Option<Relay> {
    if let Ok(v) = std::env::var("JAYOS_DEMO_RELAY") {
        return Some(demo(&v));
    }
    lock(&NOW).0.clone()
}

fn demo(stage: &str) -> Relay {
    let (stage, count) = stage.split_once('*').map_or((stage, 1), |(s, n)| (s, n.parse().unwrap_or(1)));
    let fate = match stage {
        "paused" => Fate::Paused,
        "queued" | "arriving" => Fate::Queued,
        _ => Fate::Delivered,
    };
    let side = |name: &str| Side { name: name.into(), ..Side::default() };
    let letter = Sent { from: side("A-Claude"), to: side("B-DeepSeek"), fate, listening: stage == "arriving", handed: Some(0), ..Sent::default() };
    relay_of(&vec![letter; count], 0)
}

pub fn start(wake: impl Fn() + Send + 'static) {
    let _ = std::thread::Builder::new().name("jayos-mail-line".into()).stack_size(256 * 1024).spawn(move || {
        let (mut settings, mut cfg) = (None, None);
        let mut watch = mb::Watch::default();
        let mut look = true;
        let mut tl = Timeline::default();
        let mut heard: Vec<String> = Vec::new();
        let mut round = 0u32;
        crate::mailtidy::learn_titles();
        loop {
            let set = std::fs::metadata(mb::config_path()).and_then(|m| m.modified()).ok();
            if set != settings {
                settings = set;
                cfg = Config::load().filter(|c| c.enabled);
                if cfg.as_ref().is_some_and(|c| !c.dir.is_dir()) {
                    (settings, cfg) = (None, None);
                }
                look = true;
            }
            let waiting = tl.queued > 0;
            let ears = if waiting { mb::listening_sessions() } else { Vec::new() };
            if look || ears != heard || waiting && round.is_multiple_of(RECOUNT) {
                heard = ears;
                tl = cfg.as_ref().map(mb::timeline).unwrap_or_default();
                tl.letters.truncate(60);
                tl.letters.shrink_to_fit();
            }
            round = round.wrapping_add(1);
            let line = cfg.is_some().then(|| relay_of(&tl.letters, chrono::Utc::now().timestamp()));
            let queued = cfg.as_ref().map(|_| tl.queued);
            if std::mem::replace(&mut *lock(&NOW), (line.clone(), queued)).0 != line {
                wake();
            }
            look = match &cfg {
                Some(c) => watch.wait(&c.dir, EVERY),
                None => {
                    std::thread::sleep(EVERY);
                    false
                }
            };
        }
    });
}
