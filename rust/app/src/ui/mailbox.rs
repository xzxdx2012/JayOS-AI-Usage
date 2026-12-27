use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use chrono::{Local, TimeZone};
use jayos_hooks::mailbox::{self as mb, Config, Fate, Timeline};

use super::draw::rect;
use super::glide::Glide;
use super::kit::{Kit, Panel, PopupKind, REGULAR, SEMIBOLD};
use super::parts::*;
use super::system::{Cmd, Open};
use crate::i18n::{t, tf};

pub const W: f32 = 400.0;
pub const H: f32 = 560.0;
const PAD: f32 = 20.0;
const ROW_H: f32 = 74.0;
const LIST_TOP: f32 = 84.0;
const VIEW_H: f32 = H - 14.0 - LIST_TOP;
const EVERY: Duration = Duration::from_secs(3);
const ID_SETUP: u32 = 2;

fn title_of(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    let sep = |c: char| matches!(c, '_' | '-' | ' ' | '.');
    let mut rest = stem.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches(sep);
    for n in [8, 4] {
        let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits == n {
            rest = rest[n..].trim_start_matches(sep);
        }
    }
    if rest.is_empty() { stem.to_string() } else { rest.to_string() }
}

fn summary_of(s: &str) -> String {
    let s = s.trim();
    if s.strip_prefix('回').is_some_and(|r| r.trim_start().starts_with('给'))
        && let Some(i) = s.find(['，', ',', '：', ':'])
    {
        let c = s[i..].chars().next().map_or(1, char::len_utf8);
        return s[i + c..].trim().to_string();
    }
    s.to_string()
}

fn text_of(name: &str, summary: &str, first: &str) -> String {
    let summary = summary_of(summary);
    if !summary.is_empty() {
        return summary;
    }
    let title = title_of(name).replace('_', " ");
    let title = title.strip_prefix("Re ").unwrap_or(&title).trim();
    let named = !title.is_empty() && title != "信" && !title.chars().all(|c| c.is_ascii_digit());
    if named || first.is_empty() { title.to_string() } else { summary_of(first) }
}

fn fate_of(fate: Fate, open: bool) -> (&'static str, u32) {
    match fate {
        Fate::Replied => ("{0} answered", GREEN),
        Fate::Paused => ("Paused: say something to either one", ORANGE),
        Fate::Expired => ("Not delivered within 7 days", GREY),
        Fate::Delivered if open => ("{0} has read it, no answer yet", BLUE),
        Fate::Delivered => ("{0} has read it", GREY),
        Fate::Queued => ("{0} has not read it yet", BLUE),
    }
}

fn relative(ts: i64, now: i64) -> String {
    let d = now - ts;
    if d < 60 {
        return t("just now");
    }
    if d < 3600 {
        return tf("{0} min ago", &[&(d / 60)]);
    }
    let (Some(a), Some(b)) = (Local.timestamp_opt(ts, 0).single(), Local.timestamp_opt(now, 0).single()) else { return String::new() };
    match (b.date_naive() - a.date_naive()).num_days() {
        0 => a.format("%H:%M").to_string(),
        1 => t("Yesterday"),
        _ => a.format("%m-%d").to_string(),
    }
}

#[derive(Default, PartialEq)]
struct Data {
    on: bool,
    tl: Timeline,
}

impl Data {
    fn read() -> Data {
        Config::load().map_or_else(Data::default, |cfg| Data { on: cfg.enabled && cfg.dir.is_dir(), tl: mb::timeline(&cfg) })
    }
}

pub struct Mailbox {
    data: Data,
    scroll: Glide,
    read_at: Instant,
    reading: Option<Receiver<Data>>,
}

impl Mailbox {
    pub fn new() -> Self {
        let mut m = Mailbox { data: Data::default(), scroll: Glide::default(), read_at: Instant::now(), reading: None };
        m.show(Data::read());
        m
    }

    fn show(&mut self, data: Data) {
        if data != self.data {
            self.data = data;
            self.scroll.limit(self.max_scroll());
        }
    }

    fn max_scroll(&self) -> f32 {
        (self.data.tl.letters.len() as f32 * ROW_H - VIEW_H).max(0.0)
    }
}

impl Panel for Mailbox {
    fn kind(&self) -> PopupKind {
        PopupKind::Mailbox
    }

    fn size(&self) -> (f32, f32) {
        (W, H)
    }

    fn tick_ms(&self) -> Option<u32> {
        Some(250)
    }

    fn tick(&mut self) -> Vec<Cmd> {
        if let Some(data) = self.reading.as_ref().and_then(|r| r.try_recv().ok()) {
            self.reading = None;
            self.show(data);
        }
        if self.reading.is_none() && self.read_at.elapsed() >= EVERY {
            self.read_at = Instant::now();
            let (tx, rx) = channel();
            self.reading = Some(rx);
            std::thread::spawn(move || tx.send(Data::read()));
        }
        Vec::new()
    }

    fn animating(&self) -> bool {
        self.scroll.moving()
    }

    fn close_on_deactivate(&self) -> bool {
        true
    }

    fn paint(&mut self, k: &mut Kit) {
        k.sheet(W, H);
        k.text(&t("Mailbox"), 26.0, SEMIBOLD, WHITE, rect(PAD, 16.0, 260.0, 34.0), 0);
        let d = &self.data.tl;
        if let Some((n, line, color)) = [(d.paused, "{0} letters paused", ORANGE), (d.queued, "{0} letters not read yet", BLUE)].into_iter().find(|l| l.0 > 0) {
            k.text(&tf(line, &[&n]), 13.0, REGULAR, color, rect(PAD + 1.0, 53.0, W - 2.0 * PAD, 18.0), 0);
        }
        k.close_button(W - 2.0 - 13.0 - 22.0, 13.0);
        let setup = t(if self.data.on { "Settings" } else { "Set up…" });
        k.end_button(W - 2.0 - 13.0 - 22.0 - 10.0, 11.0, (24.0, 26.0), &setup, false, ID_SETUP);

        let view = rect(16.0, LIST_TOP, W - 32.0, VIEW_H);
        let scroll = self.scroll.step();
        let letters = &self.data.tl.letters;
        if letters.is_empty() {
            k.text(&t("No letters yet"), 14.0, REGULAR, GREY, view, 2);
        } else {
            let now = Local::now().timestamp();
            rows(k, view, 12.0, letters.len(), ROW_H, scroll, |k, i, r| {
                let l = &letters[i];
                let (tx, right) = (r.left + 56.0, r.right - 14.0);
                if i > 0 {
                    k.fill(rect(tx, r.top - 0.5, r.right - tx, 1.0), 0.0, 0x1EFFFFFF);
                }
                match super::settings::provider(&l.from.agent) {
                    Some(p) => k.provider_tile(p, r.left + 14.0, r.top + 12.0, 30.0, 7.5),
                    None => {
                        k.fill_rgb(rect(r.left + 14.0, r.top + 12.0, 30.0, 30.0), 7.5, LIFTED);
                        k.line_icon(crate::view::Icon::Chat.data(), r.left + 21.0, r.top + 19.0, 16.0, PALE, 1.4);
                    }
                }
                let when = relative(l.ts, now);
                let ww = k.measure(&when, 12.0, REGULAR) + 2.0;
                k.text(&when, 12.0, REGULAR, GREY, rect(right - ww, r.top + 10.0, ww, 18.0), 1);
                let who = format!("{} → {}", l.from.label(letters), l.to.label(letters));
                k.text(&who, 14.0, SEMIBOLD, WHITE, rect(tx, r.top + 9.0, right - 84.0 - tx, 20.0), 0);
                let text: String = text_of(&l.name, &l.summary, &l.first).chars().take(200).collect();
                k.text(&text, 12.5, REGULAR, PALE, rect(tx, r.top + 29.0, right - tx, 18.0), 0);
                let (fate, color) = fate_of(l.fate, l.open);
                k.circle(tx + 3.5, r.top + 57.0, 3.0, opaque(color));
                k.text(&tf(fate, &[&l.to.ai()]), 12.0, REGULAR, color, rect(tx + 12.0, r.top + 48.0, right - tx - 12.0, 18.0), 0);
            });
        }
    }

    fn click(&mut self, id: u32) -> Vec<Cmd> {
        match id {
            ID_SETUP => vec![Cmd::Open(if self.data.on { Open::MailSettings } else { Open::MailSetup })],
            _ => row_of(id).and_then(|i| self.data.tl.letters.get(i)).map(|l| Cmd::Url(l.path.display().to_string())).into_iter().collect(),
        }
    }

    fn wheel(&mut self, delta: i32) -> Vec<Cmd> {
        self.scroll.wheel(delta, self.max_scroll());
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jayos_hooks::mailbox::{Sent, Side};

    #[test]
    fn titles_lose_number_date_and_extension() {
        assert_eq!(title_of("006_20261220_1442_精简对接.md"), "精简对接");
        assert_eq!(title_of("003-hello.md"), "hello");
        assert_eq!(title_of("007.md"), "007");
        assert_eq!(title_of("012_20261220_notes.md"), "notes");
    }

    #[test]
    fn summaries_lose_the_reply_marker() {
        assert_eq!(summary_of("回 给GPT\\005，已经改好了"), "已经改好了");
        assert_eq!(summary_of("普通结论"), "普通结论");
        assert_eq!(summary_of(""), "");
    }

    #[test]
    fn states() {
        assert_eq!(fate_of(Fate::Queued, true), ("{0} has not read it yet", BLUE));
        assert_eq!(fate_of(Fate::Delivered, true), ("{0} has read it, no answer yet", BLUE));
        assert_eq!(fate_of(Fate::Delivered, false), ("{0} has read it", GREY));
        assert_eq!(fate_of(Fate::Replied, false), ("{0} answered", GREEN));
        assert_eq!(fate_of(Fate::Paused, true), ("Paused: say something to either one", ORANGE));
        assert_eq!(fate_of(Fate::Expired, false), ("Not delivered within 7 days", GREY));
    }

    #[test]
    fn a_letter_without_a_title_shows_how_it_begins() {
        assert_eq!(text_of("001_20261224_0241_信.md", "", "先看这个"), "先看这个");
        assert_eq!(text_of("001_20261224_0241_Re__已确认.md", "", "x"), "已确认");
        assert_eq!(text_of("001_20261224_0241_精简_对接.md", "", "x"), "精简 对接");
        assert_eq!(text_of("001_20261224_0241_精简.md", "回 给GPT\\005，改好了", "x"), "改好了");
        assert_eq!(text_of("007.md", "", ""), "007");
    }

    #[test]
    fn sessions_are_named_only_where_an_ai_has_several() {
        let side = |agent: &str, name: &str| Side { agent: agent.into(), name: name.into(), ..Side::default() };
        let row = |from, to| Sent { from, to, ..Sent::default() };
        let rows = [row(side("codex", "GPT"), side("deepseek", "1-DeepSeek")), row(side("claude", "Claude"), side("claude", "JayOS-Claude-2"))];
        let names: Vec<String> = rows.iter().flat_map(|r| [r.from.label(&rows), r.to.label(&rows)]).collect();
        assert_eq!(names, ["Codex", "DeepSeek", "Claude", "Claude (JayOS 2)"]);
    }

    #[test]
    fn relative_times() {
        let now = Local.with_ymd_and_hms(2026, 12, 20, 15, 0, 0).unwrap().timestamp();
        assert_eq!(relative(now - 10, now), "just now");
        assert_eq!(relative(now - 300, now), "5 min ago");
        assert_eq!(relative(now - 3 * 3600, now), "12:00");
        assert_eq!(relative(now - 24 * 3600, now), "Yesterday");
        assert_eq!(relative(now - 3 * 86400, now), "12-17");
    }
}
