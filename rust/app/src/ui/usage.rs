use std::time::{Duration, Instant};

use chrono::{Local, TimeZone};
use jayos_core::stats::{Breakdown, DayRow, Group, Named, buckets};

use super::draw::{argb, rect, rgb};
use super::kit::{BOLD, Kit, Panel, PopupKind, R, REGULAR, SEMIBOLD, offscreen};
use super::motion::{Ease, ease};
use super::parts::*;
use super::picture;
use super::system::Cmd;
use crate::i18n::{t, tf};
use crate::usage::{BurnRow, RANGES, UsageData, fmt_cost, outlook_text, pace_text, window_title};
use crate::view::{band, fmt_num, fmt_tok};
use windows::Win32::Foundation::HWND;

pub const W: f32 = 600.0;
pub const H: f32 = 652.0;
const PAD: f32 = 18.0;
const BODY_TOP: f32 = 88.0;
const CLAUDE: u32 = 0xD97757;
const CODEX: u32 = 0x10A37F;

const TOLD: Duration = Duration::from_secs(2);
const TOLD_IN_MS: f32 = 180.0;

const ID_COPY: u32 = 2;
const ID_BAR: u32 = 1000;

const TAB: usize = 0;
const RANGE: usize = 1;
const GROUP: usize = 2;
const METRIC: usize = 3;
const TABLE: usize = 4;
const CHOICES: [(&str, &[&str]); 5] =
    [("TAB", &["spend", "quota"]), ("RANGE", &["7", "30", "90"]), ("GROUP", &["day", "week", "month"]), ("METRIC", &["cost", "tokens"]), ("TABLE", &["models", "projects"])];

fn choice_id(set: usize, i: usize) -> u32 {
    (10 * (set + 1) + i) as u32
}

pub struct Usage {
    data: UsageData,
    chosen: [usize; 5],
    hover_bar: Option<usize>,
    scroll: f32,
    copied: Option<(bool, Instant)>,
    b: Breakdown,
}

fn env(name: &str) -> String {
    std::env::var(format!("JAYOS_USAGE_{name}")).unwrap_or_default()
}

impl Usage {
    pub fn new(data: UsageData) -> Self {
        let chosen = CHOICES.map(|(name, values)| {
            let v = env(name);
            values.iter().position(|x| *x == v).unwrap_or((name == "RANGE") as usize)
        });
        Usage { b: data.breakdown(RANGES[chosen[RANGE]]), chosen, hover_bar: env("HOVER").parse().ok(), scroll: 0.0, copied: None, data }
    }

    fn group(&self) -> Group {
        [Group::Day, Group::Week, Group::Month][self.chosen[GROUP]]
    }

    fn tokens(&self) -> bool {
        self.chosen[METRIC] == 1
    }

    fn value(&self, u: &jayos_core::stats::Usage) -> f64 {
        if self.tokens() { u.tokens as f64 } else { u.cost }
    }

    fn fmt_value(&self, v: f64) -> String {
        if self.tokens() { fmt_tok(v.max(0.0) as u64) } else { fmt_cost(v) }
    }

    fn show(&mut self, data: UsageData) {
        self.b = data.breakdown(RANGES[self.chosen[RANGE]]);
        self.data = data;
        self.scroll = self.scroll.min(self.max_scroll());
    }

    fn quota_h(&self) -> f32 {
        self.data.burns.len().div_ceil(2) as f32 * (CARD_H + 12.0)
    }

    fn max_scroll(&self) -> f32 {
        (self.quota_h() - (H - BODY_TOP - 14.0)).max(0.0)
    }

    fn told(&self) -> Option<(bool, f32)> {
        self.copied.filter(|c| c.1.elapsed() < TOLD).map(|(ok, at)| (ok, at.elapsed().as_secs_f32() * 1000.0))
    }

    fn picture_h(&self) -> f32 {
        if self.chosen[TAB] == 0 || self.data.burns.is_empty() { H } else { BODY_TOP + self.quota_h() + 6.0 }
    }

    fn paint_picture(&self, k: &mut Kit) {
        let h = self.picture_h();
        k.fill_rgb(rect(0.0, 0.0, W, h), 0.0, 0x141416);
        k.text(&Local::now().format("%Y-%m-%d %H:%M").to_string(), 12.0, REGULAR, GREY, rect(W - PAD - 200.0, 12.0, 200.0, 28.0), 1);
        self.page(k, h, 0.0);
    }

    fn page(&self, k: &mut Kit, h: f32, scroll: f32) {
        k.text(&t("Usage & spend"), 19.0, BOLD, WHITE, rect(PAD + 2.0, 12.0, 260.0, 28.0), 0);
        self.segmented(k, TAB, &["Spend", "Quota"].map(t), PAD, 50.0);
        if self.chosen[TAB] == 0 {
            self.segmented(k, RANGE, &RANGES.map(|d| tf("{0} days", &[&d])), W - PAD, 50.0);
            self.paint_spend(k);
        } else {
            self.paint_quota(k, h, scroll);
        }
    }

    fn copy_button(&self, k: &mut Kit) {
        let (text, color, came) = match self.told() {
            Some((ok, ms)) => (if ok { "Picture copied" } else { "Could not copy the picture" }, if ok { GREEN } else { RED }, ease(Ease::Out, ms / TOLD_IN_MS)),
            None => ("Copy picture", BLUE, 1.0),
        };
        let label = t(text);
        let bw = k.measure(&label, 12.0, SEMIBOLD) + 22.0;
        let br = rect(W - 2.0 - 13.0 - 22.0 - 10.0 - bw, 12.0, bw, 24.0);
        k.fill_rgb(br, 8.0, if k.is_hover(ID_COPY) { LIFTED } else { RAISED });
        faded(k, came, |k| k.text(&label, 12.0, SEMIBOLD, color, br, 2));
        k.hit(br, ID_COPY);
    }

    fn segmented(&self, k: &mut Kit, set: usize, labels: &[String], x: f32, y: f32) {
        let widths: Vec<f32> = labels.iter().map(|l| k.measure(l, 11.5, SEMIBOLD) + 20.0).collect();
        let total: f32 = widths.iter().sum::<f32>() + 4.0;
        let mut x = if matches!(set, RANGE | METRIC) { x - total } else { x };
        k.fill_rgb(rect(x, y, total, 26.0), 8.0, RAISED);
        x += 2.0;
        for (i, (l, w)) in labels.iter().zip(&widths).enumerate() {
            let r = rect(x, y + 2.0, *w, 22.0);
            let id = choice_id(set, i);
            let on = i == self.chosen[set];
            if on || k.is_hover(id) {
                k.fill_rgb(r, 6.5, if on { 0x5A5A5F } else { LIFTED });
            }
            k.text(l, 11.5, SEMIBOLD, if on { 0xFFFFFF } else { SOFT }, r, 2);
            k.hit(r, id);
            x += w;
        }
    }
}

pub fn nice_max(v: f64) -> f64 {
    if v <= 0.0 || !v.is_finite() {
        return 1.0;
    }
    let p = 10f64.powf(v.log10().floor());
    [1.0, 2.0, 2.5, 5.0].into_iter().find(|m| m * p >= v * 0.999_999).unwrap_or(10.0) * p
}

pub fn label_marks(n: usize, want: usize) -> Vec<usize> {
    let mut v: Vec<usize> = (0..n).rev().step_by(n.div_ceil(want).max(1)).collect();
    v.reverse();
    v
}

fn legend(k: &Kit, x: f32, y: f32, color: u32, label: &str) -> f32 {
    k.circle(x + 4.0, y + 7.0, 4.0, opaque(color));
    let w = k.measure(label, 11.0, REGULAR);
    k.text(label, 11.0, REGULAR, SOFT, rect(x + 12.0, y, w + 2.0, 14.0), 0);
    12.0 + w + 12.0
}

const CARD_H: f32 = 168.0;

impl Usage {
    fn paint_spend(&self, k: &mut Kit) {
        let x = PAD;
        let w = W - 2.0 * PAD;
        let mut y = BODY_TOP;
        let b = &self.b;
        let days = RANGES[self.chosen[RANGE]] as f64;
        let tiles = [
            (t("Estimated cost"), fmt_cost(b.total.cost), GREEN),
            (t("Tokens"), fmt_tok(b.total.tokens), WHITE),
            (t("Messages"), fmt_num(b.total.messages), WHITE),
            (t("Per day"), fmt_cost(b.total.cost / days), YELLOW),
        ];
        let tw = (w - 3.0 * 10.0) / 4.0;
        for (i, (label, value, color)) in tiles.iter().enumerate() {
            let r = rect(x + i as f32 * (tw + 10.0), y, tw, 54.0);
            k.fill_rgb(r, 12.0, CARD);
            k.text(label, 11.0, REGULAR, GREY, rect(r.left + 12.0, r.top + 8.0, tw - 20.0, 15.0), 0);
            k.text(value, 18.0, BOLD, *color, rect(r.left + 12.0, r.top + 24.0, tw - 20.0, 24.0), 0);
        }
        y += 54.0 + 12.0;

        let card = rect(x, y, w, 236.0);
        k.fill_rgb(card, 14.0, CARD);
        self.segmented(k, GROUP, &["Daily", "Weekly", "Monthly"].map(t), card.left + 12.0, card.top + 10.0);
        self.segmented(k, METRIC, &["Cost", "Tokens"].map(t), card.right - 12.0, card.top + 10.0);
        let mut lx = card.left + 14.0;
        lx += legend(k, lx, card.top + 44.0, CLAUDE, "Claude");
        legend(k, lx, card.top + 44.0, CODEX, "Codex");
        let bars = buckets(&b.days, self.group());
        let plot = rect(card.left + 14.0, card.top + 68.0, w - 28.0 - 44.0, 132.0);
        let top = nice_max(bars.iter().map(|r| self.value(&r.total())).fold(0.0, f64::max));
        for (i, frac) in [0.0f32, 0.5, 1.0].iter().enumerate() {
            let gy = plot.bottom - frac * (plot.bottom - plot.top);
            k.fill(rect(plot.left, gy - 0.5, plot.right - plot.left, 1.0), 0.0, if i == 0 { 0x40FFFFFF } else { 0x16FFFFFF });
            if i > 0 {
                k.text(&self.fmt_value(top * *frac as f64), 10.5, REGULAR, GREY, rect(plot.right + 6.0, gy - 8.0, 44.0, 16.0), 0);
            }
        }
        let n = bars.len().max(1);
        let pitch = (plot.right - plot.left) / n as f32;
        let bw = (pitch * 0.68).clamp(1.5, 34.0);
        let scale = |v: f64| ((v / top) as f32 * (plot.bottom - plot.top)).max(0.0);
        for (i, r) in bars.iter().enumerate() {
            let cx = plot.left + pitch * (i as f32 + 0.5);
            let (hc, hx) = (scale(self.value(&r.claude)), scale(self.value(&r.codex)));
            let radius = (bw / 2.0).min(3.0);
            if self.hover_bar == Some(i) {
                k.fill(rect(cx - pitch / 2.0, plot.top, pitch, plot.bottom - plot.top), 3.0, 0x14FFFFFF);
            }
            for (h, below, color) in [(hx, 0.0, CODEX), (hc, hx, CLAUDE)] {
                if h > 0.3 {
                    k.fill_rgb(rect(cx - bw / 2.0, plot.bottom - below - h, bw, h), radius, color);
                }
            }
            k.hit(rect(cx - pitch / 2.0, plot.top, pitch, plot.bottom - plot.top + 18.0), ID_BAR + i as u32);
        }
        for i in label_marks(bars.len(), if self.group() == Group::Day { 6 } else { 7 }) {
            let cx = plot.left + pitch * (i as f32 + 0.5);
            let d = bars[i].date;
            let label = d.format(if self.group() == Group::Month { "%Y-%m" } else { "%m/%d" }).to_string();
            k.text(&label, 10.5, REGULAR, GREY, rect(cx - 30.0, plot.bottom + 4.0, 60.0, 14.0), 2);
        }
        if let Some(i) = self.hover_bar.filter(|i| *i < bars.len()) {
            self.tooltip(k, &bars[i], plot.left + pitch * (i as f32 + 0.5), plot);
        }
        y = card.bottom + 12.0;

        let card = rect(x, y, w, H - 14.0 - y - if b.catching_up { 22.0 } else { 0.0 });
        k.fill_rgb(card, 14.0, CARD);
        self.segmented(k, TABLE, &["Models", "Projects"].map(t), card.left + 12.0, card.top + 10.0);
        let cols = (card.right - 14.0, card.right - 14.0 - 84.0);
        k.text(&t("Cost"), 11.0, REGULAR, GREY, rect(cols.0 - 80.0, card.top + 14.0, 80.0, 18.0), 1);
        k.text(&t("Tokens"), 11.0, REGULAR, GREY, rect(cols.1 - 80.0, card.top + 14.0, 80.0, 18.0), 1);
        let rows: &[Named] = if self.chosen[TABLE] == 1 { &b.projects } else { &b.models };
        let mut ry = card.top + 44.0;
        let total_cost = b.total.cost.max(1e-9);
        let row_h = 27.0;
        let fit = ((card.bottom - ry - 6.0) / row_h).floor().max(0.0) as usize;
        if rows.is_empty() {
            k.text(&t("No local usage in this range."), 12.0, REGULAR, GREY, rect(card.left, ry, w, 40.0), 2);
        }
        for r in rows.iter().take(fit) {
            let u = r.total();
            let color = if r.other {
                GREY
            } else if r.codex.cost > r.claude.cost || (r.claude.tokens == 0 && r.codex.tokens > 0) {
                CODEX
            } else {
                CLAUDE
            };
            k.circle(card.left + 18.0, ry + 9.0, 4.0, opaque(color));
            let name = if r.other { t("Other") } else if r.name == jayos_core::stats::UNKNOWN { t("Unknown") } else { r.name.clone() };
            k.text(&name, 12.0, REGULAR, WHITE, rect(card.left + 30.0, ry, cols.1 - 110.0 - card.left - 30.0, 18.0), 0);
            k.text(&fmt_tok(u.tokens), 12.0, REGULAR, PALE, rect(cols.1 - 80.0, ry, 80.0, 18.0), 1);
            k.text(&fmt_cost(u.cost), 12.0, SEMIBOLD, WHITE, rect(cols.0 - 80.0, ry, 80.0, 18.0), 1);
            let share = (u.cost / total_cost).clamp(0.0, 1.0) as f32;
            let track = rect(card.left + 30.0, ry + 20.0, cols.0 - card.left - 30.0, 2.5);
            k.fill(track, 1.25, 0x1CFFFFFF);
            if share > 0.002 {
                k.fill_rgb(rect(track.left, track.top, (track.right - track.left) * share, 2.5), 1.25, color);
            }
            ry += row_h;
        }
        if b.catching_up {
            k.text(&t("Still reading the logs for the first time: totals are partial."), 11.5, REGULAR, YELLOW, rect(x + 4.0, H - 14.0 - 18.0, w - 8.0, 16.0), 0);
        }
    }

    fn tooltip(&self, k: &Kit, r: &DayRow, cx: f32, plot: R) {
        let date = match self.group() {
            Group::Day => r.date.format("%Y-%m-%d").to_string(),
            Group::Week => tf("Week of {0}", &[&r.date.format("%Y-%m-%d")]),
            Group::Month => r.date.format("%Y-%m").to_string(),
        };
        let line = |name: &str, u: &jayos_core::stats::Usage| format!("{name}  {}  ·  {} {}", fmt_cost(u.cost), fmt_tok(u.tokens), t("tokens"));
        let lines = [line("Claude", &r.claude), line("Codex", &r.codex)];
        let w = lines.iter().map(|l| k.measure(l, 11.0, REGULAR) + 12.0).fold(k.measure(&date, 11.0, SEMIBOLD), f32::max) + 26.0;
        let h = 62.0;
        let x = (cx - w / 2.0).clamp(plot.left - 6.0, plot.right + 40.0 - w);
        let y = plot.top - 4.0;
        let tip = rect(x, y, w, h);
        k.fill(tip, 9.0, 0xF02C2C2E);
        k.stroke(tip, 9.0, 0x30FFFFFF, 1.0);
        k.text(&date, 11.0, SEMIBOLD, WHITE, rect(x + 12.0, y + 6.0, w - 24.0, 16.0), 0);
        for (i, (l, c)) in lines.iter().zip([CLAUDE, CODEX]).enumerate() {
            let ly = y + 24.0 + i as f32 * 17.0;
            k.circle(x + 15.0, ly + 8.0, 3.5, opaque(c));
            k.text(l, 11.0, REGULAR, PALE, rect(x + 24.0, ly, w - 34.0, 16.0), 0);
        }
    }

    fn paint_quota(&self, k: &mut Kit, h: f32, scroll: f32) {
        let x = PAD;
        let w = W - 2.0 * PAD;
        if self.data.burns.is_empty() {
            k.text(&t("No limit windows with a reset time yet."), 12.5, REGULAR, GREY, rect(x, BODY_TOP + 40.0, w, 30.0), 2);
            return;
        }
        k.push_clip(rect(0.0, BODY_TOP - 2.0, W, h - BODY_TOP - 10.0), 0.0);
        let cw = (w - 12.0) / 2.0;
        for (i, row) in self.data.burns.iter().enumerate() {
            let cx = x + (i % 2) as f32 * (cw + 12.0);
            let cy = BODY_TOP + (i / 2) as f32 * (CARD_H + 12.0) - scroll;
            if cy > h || cy + CARD_H < BODY_TOP - 4.0 {
                continue;
            }
            burn_card(k, row, rect(cx, cy, cw, CARD_H));
        }
        k.pop_clip();
    }
}

fn burn_card(k: &mut Kit, row: &BurnRow, r: R) {
    let b = &row.burn;
    k.fill_rgb(r, 14.0, CARD);
    k.provider_tile(row.id, r.left + 12.0, r.top + 11.0, 18.0, 5.0);
    let title = format!("{} · {}", super::system::provider_name(row.id), window_title(&row.label));
    let (pace, pace_color) = pace_text(b);
    let pw = k.measure(&pace, 11.0, SEMIBOLD).min(110.0);
    k.text(&title, 12.0, SEMIBOLD, WHITE, rect(r.left + 36.0, r.top + 10.0, r.right - r.left - 36.0 - pw - 18.0, 20.0), 0);
    k.text(&pace, 11.0, SEMIBOLD, pace_color, rect(r.right - 12.0 - pw, r.top + 10.0, pw, 20.0), 1);

    let plot = rect(r.left + 12.0, r.top + 40.0, r.right - r.left - 24.0, 78.0);
    k.fill(plot, 6.0, 0x0AFFFFFF);
    let span = (b.reset - b.start).max(1) as f32;
    let px = |ts: i64| plot.left + ((ts - b.start) as f32 / span).clamp(0.0, 1.0) * (plot.right - plot.left);
    let py = |used: f32| plot.top + used.clamp(0.0, 100.0) / 100.0 * (plot.bottom - plot.top);
    let R { left: x0, top: y0, right: x1, bottom: y1 } = plot;
    k.figure(&format!("M{x0},{y0} L{x1},{y1}"), argb(0x8C8E8E93), Some((1.2, &k.res.dots)));
    let nx = px(b.now);
    k.fill(rect(nx - 0.5, plot.top, 1.0, plot.bottom - plot.top), 0.0, 0x26FFFFFF);
    let color = band(b.used);
    let used: String = b.points.iter().map(|(ts, u)| format!(" L{},{}", px(*ts), py(*u))).collect();
    let (x, y) = b.points.last().map_or((x0, y0), |(ts, u)| (px(*ts), py(*u)));
    if !used.is_empty() {
        k.figure(&format!("M{x0},{y1} L{x0},{y0}{used} L{x},{y1} Z"), argb(0x2E00_0000 | color), None);
        k.figure(&format!("M{x0},{y0}{used}"), rgb(color, 1.0), Some((1.8, &k.res.round)));
    }
    k.circle(x, y, 3.5, opaque(color));
    k.ring(x, y, 3.5, rgb(CARD, 1.0), 1.0);
    let fmt = |ts: i64| {
        let form = if b.reset - b.start <= 86_400 { "%H:%M" } else { "%m/%d %H:%M" };
        Local.timestamp_opt(ts, 0).single().map(|l| l.format(form).to_string()).unwrap_or_default()
    };
    k.text(&fmt(b.start), 10.0, REGULAR, GREY, rect(plot.left, plot.bottom + 3.0, 90.0, 14.0), 0);
    k.text(&fmt(b.reset), 10.0, REGULAR, GREY, rect(plot.right - 90.0, plot.bottom + 3.0, 90.0, 14.0), 1);
    let left = 100.0 - b.used;
    let line = format!("{}  ·  {}", tf("{0}% left", &[&(left.round() as i64)]), outlook_text(b));
    k.text(&line, 11.5, REGULAR, PALE, rect(r.left + 12.0, r.bottom - 28.0, r.right - r.left - 24.0, 18.0), 0);
}

impl Panel for Usage {
    fn kind(&self) -> PopupKind {
        PopupKind::Usage
    }

    fn size(&self) -> (f32, f32) {
        (W, H)
    }

    fn snap_name(&self) -> String {
        if self.chosen[TAB] == 1 {
            return format!("usage-quota-{}", self.scroll as i32);
        }
        let [_, range, group, metric, table] = [0, 1, 2, 3, 4].map(|i| CHOICES[i].1[self.chosen[i]]);
        let bar = self.hover_bar.map(|h| format!("-bar{h}")).unwrap_or_default();
        format!("usage-spend-{range}d-{group}-{metric}-{table}{bar}")
    }

    fn paint(&mut self, k: &mut Kit) {
        k.sheet(W, H);
        self.page(k, H, self.scroll);
        self.copy_button(k);
        k.close_button(W - 2.0 - 13.0 - 22.0, 13.0);
    }

    fn copy(&mut self, owner: HWND) {
        self.hover_bar = None;
        let ok = picture::copy(owner, (W, self.picture_h()), |k| self.paint_picture(k));
        self.copied = Some((ok, Instant::now()));
    }

    fn animating(&self) -> bool {
        !offscreen() && self.told().is_some()
    }

    fn click(&mut self, id: u32) -> Vec<Cmd> {
        match id {
            ID_COPY => return vec![Cmd::CopyPicture],
            10..60 => {
                let set = (id / 10 - 1) as usize;
                self.chosen[set] = (id % 10) as usize;
                if set == RANGE {
                    self.b = self.data.breakdown(RANGES[self.chosen[RANGE]]);
                }
                if set <= GROUP {
                    self.hover_bar = None;
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn hover(&mut self, id: Option<u32>) -> Vec<Cmd> {
        self.hover_bar = id.and_then(|i| i.checked_sub(ID_BAR)).map(|i| i as usize);
        Vec::new()
    }

    fn tick_ms(&self) -> Option<u32> {
        Some(30_000)
    }

    fn tick(&mut self) -> Vec<Cmd> {
        if let Some(data) = super::with_app(|a| crate::usage::collect(&a.backend.state().snapshots, &a.settings.hidden)) {
            self.show(data);
        }
        Vec::new()
    }

    fn wheel(&mut self, delta: i32) -> Vec<Cmd> {
        if self.chosen[TAB] == 1 {
            self.scroll = (self.scroll - delta as f32 / 2.0).clamp(0.0, self.max_scroll());
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copied_picture_is_the_page_you_see() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        let burn = |used: f32| jayos_core::details::burndown::burndown("Week", used, Some(604_800), 300_000, &[(100_000, used / 4.0), (200_000, used / 2.0)]).unwrap();
        let burns = (1..=9).map(|i| BurnRow { id: jayos_core::model::ProviderId::Claude, label: "Week".into(), burn: burn(i as f32 * 10.0) }).collect();
        let mut u = Usage::new(UsageData { daily: crate::usage::demo_daily(today), today: Some(today), burns });
        let mut seen: Vec<picture::Picture> = Vec::new();
        for (set, i) in [(RANGE, 0), (RANGE, 1), (RANGE, 2), (METRIC, 1), (GROUP, 1), (TABLE, 1), (TAB, 1)] {
            u.click(choice_id(set, i));
            u.scroll = if set == TAB { 50.0 } else { 0.0 };
            let p = picture::render((W, u.picture_h()), |k| u.paint_picture(k)).unwrap();
            assert_eq!((p.w, p.h), ((W * 2.0) as u32, (u.picture_h() * 2.0).ceil() as u32));
            assert!(p.bgra.chunks(4).all(|c| c[3] == 255), "no see-through corners");
            assert!(seen.iter().all(|s| s.bgra != p.bgra), "every choice gives its own picture");
            if let Some(dir) = std::env::var_os("JAYOS_TEST_OUT") {
                std::fs::write(std::path::Path::new(&dir).join(format!("copy{}.png", seen.len())), picture::encode_png(&p).unwrap()).unwrap();
            }
            seen.push(p);
        }
        assert!(u.told().is_none());
        u.copied = Some((true, Instant::now()));
        assert!(u.told().is_some_and(|x| x.0) && u.animating());
        u.copied = Some((false, Instant::now() - TOLD));
        assert!(u.told().is_none() && !u.animating());
    }

    #[test]
    fn axis_tops_are_round() {
        assert_eq!(nice_max(0.0), 1.0);
        assert_eq!(nice_max(0.7), 1.0);
        assert_eq!(nice_max(1.3), 2.0);
        assert_eq!(nice_max(2.2), 2.5);
        assert_eq!(nice_max(37.0), 50.0);
        assert_eq!(nice_max(100.0), 100.0);
        assert_eq!(nice_max(6_100_000.0), 10_000_000.0);
    }

    #[test]
    fn date_labels_end_on_the_last_bar() {
        assert_eq!(label_marks(0, 6), Vec::<usize>::new());
        assert_eq!(label_marks(5, 6), vec![0, 1, 2, 3, 4]);
        let m = label_marks(30, 6);
        assert_eq!(*m.last().unwrap(), 29);
        assert!(m.len() <= 6 && m.len() >= 5, "{m:?}");
        assert_eq!(*label_marks(90, 6).last().unwrap(), 89);
    }

    #[test]
    fn tabs_ranges_and_hover() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        let data = UsageData { daily: crate::usage::demo_daily(today), today: Some(today), burns: Vec::new() };
        let mut u = Usage::new(data);
        u.click(choice_id(RANGE, 2));
        assert_eq!(u.b.days.len(), 90);
        u.click(choice_id(GROUP, 2));
        assert!(buckets(&u.b.days, u.group()).len() <= 4);
        u.hover(Some(ID_BAR + 1));
        assert_eq!(u.hover_bar, Some(1));
        u.hover(Some(super::super::kit::ID_CLOSE));
        assert_eq!(u.hover_bar, None);
        u.click(choice_id(TAB, 1));
        assert_eq!(u.chosen[TAB], 1);
        assert!(matches!(u.click(ID_COPY)[0], Cmd::CopyPicture));
        assert_eq!(u.max_scroll(), 0.0, "no burndowns, nothing to scroll");
        u.scroll = 300.0;
        u.show(UsageData { daily: crate::usage::demo_daily(today), today: Some(today), burns: Vec::new() });
        assert_eq!(u.scroll, 0.0, "fewer limits than before: the page is not left scrolled past its end");
    }
}
