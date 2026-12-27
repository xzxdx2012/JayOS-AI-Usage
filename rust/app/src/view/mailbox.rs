use jayos_hooks::mailbox::{Fate, Sent};

use super::*;

pub fn short_agent(name: &str) -> String {
    let n = name.trim();
    let tail = n.rsplit('-').find(|p| p.parse::<u32>().is_err()).unwrap_or(n);
    match tail.to_ascii_lowercase().as_str() {
        "claude" => "Claude".into(),
        "gpt" | "codex" | "chatgpt" => "ChatGPT".into(),
        "deepseek" => "DeepSeek".into(),
        _ => n.chars().take(8).collect(),
    }
}

const ARRIVED_SECS: i64 = 20;

pub fn relay_of(letters: &[Sent], now: i64) -> Relay {
    let on = |l: &Sent, progress: f32, word: &str, color: u32| {
        let line = letters.iter().filter(|x| x.to.name == l.to.name && matches!(x.fate, Fate::Queued | Fate::Paused)).count();
        let mut word = crate::i18n::t(word);
        if line > 1 {
            word += &format!(" ×{line}");
        }
        Relay { from: short_agent(&l.from.name), to: short_agent(&l.to.name), progress, word, color, behind: line.saturating_sub(1), stuck: l.fate == Fate::Paused }
    };
    if let Some(l) = letters.iter().find(|l| l.fate == Fate::Paused) {
        return on(l, 1.0 / 3.0, "Paused, needs you", 0xFF9F0A);
    }
    let queued = || letters.iter().filter(|l| l.fate == Fate::Queued);
    if let Some(newest) = queued().find(|l| l.listening).or_else(|| queued().next()) {
        let l = queued().rfind(|l| l.to.name == newest.to.name).unwrap_or(newest);
        return if l.listening { on(l, 2.0 / 3.0, "Arriving…", 0x0A84FF) } else { on(l, 1.0 / 3.0, "Waiting in line", 0x0A84FF) };
    }
    if let Some(l) = letters.iter().find(|l| l.handed.is_some_and(|t| (0..=ARRIVED_SECS).contains(&(now - t)))) {
        return on(l, 1.0, "Delivered", 0x30D158);
    }
    Relay { color: 0x48484A, ..Relay::default() }
}

pub const MAILBOX_URL: &str = "jayos:mailbox";

#[cfg(test)]
mod mail_line_tests {
    use super::*;
    use jayos_hooks::mailbox::Side;

    fn sent(from: &str, to: &str, fate: Fate, listening: bool, handed: Option<i64>) -> Sent {
        let side = |name: &str| Side { name: name.into(), ..Side::default() };
        Sent { from: side(from), to: side(to), fate, listening, handed, ..Sent::default() }
    }

    #[test]
    fn relay_progress_follows_the_stages() {
        let mut words = Vec::new();
        for (fate, listening, handed, progress, color) in [
            (Fate::Paused, false, None, 1.0 / 3.0, 0xFF9F0A),
            (Fate::Queued, false, None, 1.0 / 3.0, 0x0A84FF),
            (Fate::Queued, true, None, 2.0 / 3.0, 0x0A84FF),
            (Fate::Delivered, true, Some(95), 1.0, 0x30D158),
            (Fate::Delivered, true, Some(10), 0.0, 0x48484A),
            (Fate::Delivered, true, None, 0.0, 0x48484A),
        ] {
            let r = relay_of(&[sent("Alpha", "Beta", fate, listening, handed)], 100);
            let names = if progress > 0.0 { ("Alpha", "Beta") } else { ("", "") };
            assert_eq!((r.from.as_str(), r.to.as_str(), r.progress, r.color), (names.0, names.1, progress, color), "{fate:?} {handed:?}");
            assert!(r.word.is_empty() == (progress == 0.0) && (r.word.is_empty() || !words.contains(&r.word)), "{fate:?}: {}", r.word);
            words.push(r.word);
        }
    }

    #[test]
    fn a_jam_counts_the_letters_behind_the_first() {
        for (letters, from, behind, stuck, why) in [
            (vec![("New", "Gone", Fate::Queued), ("Third", "Beta", Fate::Queued), ("Second", "Beta", Fate::Queued), ("First", "Beta", Fate::Queued), ("Old", "Beta", Fate::Delivered)], "First", 2, false, "the oldest goes first, to the one who listens"),
            (vec![("A", "Beta", Fate::Queued), ("B", "Beta", Fate::Paused)], "B", 1, true, "a paused one needs you"),
            (vec![("A", "Beta", Fate::Queued)], "A", 0, false, "alone"),
        ] {
            let letters: Vec<_> = letters.into_iter().map(|(from, to, fate)| sent(from, to, fate, to == "Beta", None)).collect();
            let r = relay_of(&letters, 0);
            assert_eq!((r.from.as_str(), r.to.as_str(), r.behind, r.stuck), (from, "Beta", behind, stuck), "{why}");
            assert_eq!(r.word.split_once('×').map(|w| w.1.to_string()), (behind > 0).then(|| (behind + 1).to_string()), "{why}");
        }
    }
}
