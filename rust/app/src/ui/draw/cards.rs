use std::time::Instant;

use jayos_core::model::ProviderId;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows_numerics::Matrix3x2;

use super::{App, BOLD, HitAction, Painter, REGULAR, SEMIBOLD, rect, rgb};
use crate::i18n::t;
use crate::ui::deck::{self, Deck};
use crate::view::{Card, Fill, Line, Mini, Part, PillKind, Row, SPECTRUM, band, band_dark, provider_name};

const ROW_H: f32 = 20.0;
const TRACK_GAP: f32 = 6.0;
const TRACK_H: f32 = 5.0;
const WORD_H: f32 = 3.0 + 14.0;
const BADGE_H: f32 = 6.0 + 19.0;
const SPARK_H: f32 = 4.0 + 14.0;
const ROW_GAP: f32 = 9.0;
const MINI_BIG: f32 = 20.0 + 9.0;
const MINI_SMALL: f32 = 16.0 + 6.0;
const STAT_ROW: f32 = 22.0;
const STATS_W: f32 = 196.0;
const C_LABEL_W: f32 = 58.0;
const C_ROW: f32 = 18.0 + 8.0;
const C_SPARK: f32 = 14.0 + 8.0;
const INCIDENT_H: f32 = 20.0;

fn line_h(l: &Line) -> f32 {
    (l.size * 1.45).ceil() + 6.0
}

fn row_h(r: &Row) -> f32 {
    if r.bar.is_none() {
        return ROW_H + ROW_GAP;
    }
    let badge = if r.limit { BADGE_H } else { 0.0 };
    let below = if r.spark.len() >= 2 {
        SPARK_H
    } else if !r.limit && (r.pill.is_some() || !r.word.is_empty()) {
        WORD_H
    } else {
        0.0
    };
    ROW_H + TRACK_GAP + TRACK_H + badge + below + ROW_GAP
}

fn card_row_h(c: &Card, r: &Row) -> f32 {
    match c.compact {
        true if r.spark.len() >= 2 => C_ROW + C_SPARK,
        true => C_ROW,
        false => row_h(r),
    }
}

fn mini_h(m: &Mini) -> f32 {
    if m.big { MINI_BIG } else { MINI_SMALL }
}

fn extras(c: &Card) -> (&[Mini], &[Line]) {
    match c.compact {
        true if c.rows.is_empty() => (&[], &c.lines),
        true => (&[], &[]),
        false => (&c.minis, &c.lines),
    }
}

fn left_h(c: &Card) -> f32 {
    let (minis, lines) = extras(c);
    let rows = c.rows.iter().map(|r| card_row_h(c, r)).sum::<f32>();
    let incident = if c.incident.is_some() { INCIDENT_H } else { 0.0 };
    rows + minis.iter().map(mini_h).sum::<f32>() + lines.iter().map(line_h).sum::<f32>() + incident
}

pub fn hero_height(c: &Card) -> f32 {
    let right = if c.compact { 0.0 } else { c.stats.len() as f32 * STAT_ROW };
    10.0 + 30.0 + 10.0 + left_h(c).max(right).max(40.0) + 8.0
}

pub fn draw_cards(p: &mut Painter, f: &App, x0: f32, y0: f32, inner: f32, hero_h: f32) {
    let v = &f.view;
    if v.cards.is_empty() {
        let mid = y0 + hero_h / 2.0;
        p.text(&t("No AI connected yet"), 15.0, SEMIBOLD, 0xF5F5F7, rect(x0, mid - 34.0, inner, 22.0), 2);
        let label = t("Connect an AI");
        let bw = p.measure(&label, 13.0, SEMIBOLD) + 36.0;
        let b = rect(x0 + (inner - bw) / 2.0, mid + 2.0, bw, 32.0);
        p.fill_rgb(b, 10.0, 0x0A84FF);
        p.text(&label, 13.0, SEMIBOLD, 0xFFFFFF, b, 2);
        p.hit(b, HitAction::Accounts);
        return;
    }
    let now = Instant::now();
    let mut slots = deck::layout(v, f.hero, f.deck.order(), inner, hero_h);
    slots.sort_by_key(|(_, _, is_hero)| *is_hero);
    let (alpha, interactive) = (p.alpha, p.interactive);
    p.interactive &= !f.deck.switching();
    for (i, r, is_hero) in slots {
        let c = &v.cards[i];
        let (x, y) = (x0 + r[0], y0 + r[1]);
        let moving = f.deck.motion(c.id, r, now).map(|(sx, sy, dx, dy, a)| {
            p.alpha = alpha * a;
            p.push_transform(Matrix3x2 { m11: sx, m12: 0.0, m21: 0.0, m22: sy, m31: x + dx - x * sx, m32: y + dy - y * sy })
        });
        let r = rect(x, y, r[2], r[3]);
        if is_hero {
            draw_hero(p, f, c, r);
        } else {
            draw_rail(p, f, c, i, r);
        }
        if let Some(old) = moving {
            p.set_transform(old);
        }
        p.alpha = alpha;
    }
    p.interactive = interactive;
}

fn card_chrome(p: &Painter, r: D2D_RECT_F, radius: f32) {
    p.fade(r, radius, &[(0.0, 0x12FFFFFF), (1.0, 0x08FFFFFF)]);
    p.stroke(r, radius, 0x1CFFFFFF, 1.0);
}

fn meter(p: &Painter, c: &Card, dk: &Deck, row: &Row, r: D2D_RECT_F, target: f32) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    p.fill(r, h / 2.0, 0x1CFFFFFF);
    let fw = w * dk.bar(c.id, &row.key, target, Instant::now()).clamp(0.0, 100.0) / 100.0;
    if fw >= 0.5 {
        let stops: Vec<_> = match row.fill {
            Fill::Spectrum(used) => SPECTRUM.iter().map(|(at, c)| ((at / used.clamp(1.0, 100.0)).min(4.0), 0xFF00_0000 | c)).collect(),
            Fill::Band(used) => vec![(0.0, 0xFF00_0000 | band_dark(used)), (1.0, 0xFF00_0000 | band(used))],
        };
        p.gradient(rect(r.left, r.top, fw.max(h), h), h / 2.0, &stops, (r.left, r.top), (r.left + fw, r.top));
    }
    if let Some(pm) = &row.pace {
        let x = r.left + w * pm.tick.clamp(0.0, 100.0) / 100.0;
        p.fill(rect(x - 1.75, r.top - 3.0, 3.5, h + 6.0), 1.5, 0xB0000000);
        p.fill_rgb(rect(x - 0.9, r.top - 2.4, 1.8, h + 4.8), 0.9, pm.color);
    }
}

fn draw_incident(p: &mut Painter, c: &Card, px: f32, ly: f32, left_w: f32) {
    let Some(i) = &c.incident else { return };
    p.ellipse(px + 8.0, ly + 9.0, 3.5, rgb(i.color, 1.0));
    p.text(&i.text, 11.0, SEMIBOLD, i.color, rect(px + 24.0, ly, left_w - 24.0, 18.0), 0);
    let w = p.measure(&i.text, 11.0, SEMIBOLD).min(left_w - 24.0);
    p.hit(rect(px, ly, w + 24.0, 18.0), HitAction::OpenUrl(i.url.clone()));
}

fn spark(p: &Painter, x: f32, y: f32, w: f32, h: f32, values: &[f32], color: u32) {
    let n = (values.len() - 1) as f32;
    let at = |i: usize| (x + i as f32 / n * w, y + h - values[i] * h);
    let mut line = format!("M{x},{}", at(0).1);
    for i in 1..values.len() {
        let ((x1, y1), (x2, y2)) = (at(i - 1), at(i));
        line += &format!(" Q{x1},{y1} {},{}", (x1 + x2) / 2.0, (y1 + y2) / 2.0);
    }
    let (right, last) = at(values.len() - 1);
    line += &format!(" L{right},{last}");
    let foot = y + h;
    p.figure(&format!("{line} L{},{foot} L{x},{foot} Z", x + w), rgb(color, 0.22), None);
    p.figure(&line, rgb(color, 1.0), Some((1.5, &p.res.round)));
}

fn draw_header(p: &mut Painter, f: &App, c: &Card, px: f32, py: f32, inner: f32) {
    p.hit(rect(px, py, 30.0, 30.0), HitAction::OpenApp(c.id));
    super::strip_icons::tile(p, &f.strip, c.id, (px, py, 30.0, 8.0), true);
    let nw = p.label(provider_name(c.id), 16.5, BOLD, 0xF5F5F7, px + 40.0, py, 29.0);
    let (ptxt, kind) = &c.pill;
    let pw = p.measure(ptxt, 11.5, REGULAR);
    let chev_x = px + inner - 10.0;
    let pill_w = 8.0 + 7.0 + 6.0 + pw + 10.0;
    let pill = rect(chev_x - 9.0 - pill_w, py + 3.5, pill_w, 23.0);
    let tag_x = px + 40.0 + nw + 8.0;
    let mut room = pill.left - 8.0 - tag_x;
    if c.compact && !c.detail.is_empty() {
        let dw = p.measure(&c.detail, 11.0, REGULAR);
        let dx = pill.left - 8.0 - dw - 1.0;
        if dx >= tag_x {
            p.text(&c.detail, 11.0, REGULAR, 0x8E8E93, rect(dx, py, dw + 2.0, 30.0), 0);
            room -= dw + 9.0;
        }
    }
    if let Some(tag) = &c.tag {
        let tw = (p.measure(tag, 10.5, REGULAR) + 16.0).min(room);
        if tw >= 40.0 {
            let pr = rect(tag_x, py + 5.5, tw, 19.0);
            p.boxed(pr, 8.0, 0x0DFFFFFF, 0x22FFFFFF);
            let fg = if matches!(c.id, ProviderId::Claude | ProviderId::Codex | ProviderId::Cursor | ProviderId::Grok) { 0x5C7A96 } else { 0xA1A1A6 };
            p.text(tag, 10.5, REGULAR, fg, rect(pr.left + 6.0, pr.top, tw - 12.0, 19.0), 2);
        }
    }
    let (bg, bd) = kind.bg_border();
    p.boxed(pill, 9.0, bg, bd);
    p.ellipse(pill.left + 8.0 + 3.5, py + 15.0, 3.5, rgb(c.dot.unwrap_or(kind.dot()), 1.0));
    p.text(ptxt, 11.5, REGULAR, kind.color(), rect(pill.left + 21.0, pill.top, pw + 2.0, 23.0), 0);
    if *kind == PillKind::SignIn {
        p.hit(pill, HitAction::Connect(c.id));
    }
    p.icon(crate::view::Icon::ChevDown, chev_x - 3.0, py + 7.0, 16.0, 0x7C7C82, 1.3);
}

fn draw_hero(p: &mut Painter, f: &App, c: &Card, r: D2D_RECT_F) {
    card_chrome(p, r, 14.0);
    let (px, py) = (r.left + 12.0, r.top + 10.0);
    let inner = r.right - r.left - 24.0;
    let bottom = r.bottom - 8.0;
    draw_header(p, f, c, px, py, inner);

    let base = p.alpha;
    p.alpha *= c.dim;
    let by = py + 30.0 + 10.0;
    let has_stats = !c.compact && !c.stats.is_empty() && inner > 360.0;
    let left_w = if has_stats { inner - STATS_W - 14.0 } else { inner };
    let mut ly = by;
    for row in &c.rows {
        if c.compact {
            draw_compact_row(p, c, &f.deck, row, px, ly, left_w);
        } else {
            draw_row(p, c, &f.deck, row, px, ly, left_w);
        }
        ly += card_row_h(c, row);
    }
    let (minis, lines) = extras(c);
    for m in minis {
        draw_mini(p, m, px, ly, left_w);
        ly += mini_h(m);
    }
    let mut spare = bottom - by - left_h(c);
    for l in lines {
        ly += draw_line(p, c, l, px, ly, left_w, &mut spare);
    }
    draw_incident(p, c, px, ly, left_w);
    if has_stats {
        let area = rect(px + left_w + 14.0, by, STATS_W, bottom - by);
        draw_stats(p, c, area);
        p.hit(area, HitAction::Usage(c.id));
    }
    p.alpha = base;
}

fn draw_side(p: &Painter, row: &Row, right: f32, y: f32) -> f32 {
    let mut x = right;
    if row.limit {
        return 0.0;
    }
    if let Some((text, color)) = &row.pill {
        let w = p.measure(text, 9.5, SEMIBOLD).ceil() + 10.0;
        let r = rect((x - w).round(), (y + 2.0).round(), w, 15.0);
        x -= w + 8.0;
        p.fill_rr(r, 7.5, rgb(*color, 0.18));
        p.text(text, 9.5, SEMIBOLD, *color, r, 2);
    }
    if !row.word.is_empty() {
        let w = p.measure(&row.word, 10.5, REGULAR).ceil() + 1.0;
        p.text(&row.word, 10.5, REGULAR, 0x8E8E93, rect(x - w, y + 3.0, w, 14.0), 0);
        x -= w + 8.0;
    }
    right - x
}

fn draw_row(p: &mut Painter, c: &Card, dk: &Deck, row: &Row, px: f32, ly: f32, left_w: f32) {
    p.icon(row.icon, px, ly + 2.0, 16.0, row.color, 1.5);
    let sub_w = if row.sub.is_empty() { 0.0 } else { p.measure(&row.sub, 11.0, REGULAR).max(72.0) };
    let vw = p.measure(&row.value, 15.5, BOLD);
    let sub_x = px + left_w - sub_w;
    let val_x = sub_x - vw - if row.sub.is_empty() { 0.0 } else { 10.0 };
    p.text(&row.label, 12.5, REGULAR, 0xEDEDF0, rect(px + 24.0, ly, (val_x - 6.0 - px - 24.0).max(20.0), ROW_H), 0);
    p.text(&row.value, 15.5, BOLD, row.color, rect(val_x, ly - 1.0, vw + 2.0, ROW_H + 2.0), 0);
    p.text(&row.sub, 11.0, REGULAR, 0x8E8E93, rect(sub_x, ly, sub_w, ROW_H), 1);
    let Some(target) = row.bar else { return };
    let tx = px + 24.0;
    let tw = left_w - 24.0;
    let mut y = ly + ROW_H + TRACK_GAP;
    meter(p, c, dk, row, rect(tx, y, tw, TRACK_H), target);
    y += TRACK_H;
    if row.limit {
        let text = t("Used up · limit reached");
        let tw2 = p.measure(&text, 11.0, REGULAR);
        let bw = 7.0 + 13.0 + 5.0 + tw2 + 9.0;
        let br = rect(px + left_w - bw, y + 6.0, bw, 19.0);
        p.boxed(br, 8.0, 0x26FF453A, 0x99FF453A);
        p.ellipse(br.left + 7.0 + 6.5, br.top + 9.5, 6.5, rgb(0xFF453A, 1.0));
        p.text("!", 10.0, BOLD, 0x1C0B0A, rect(br.left + 7.0, br.top, 13.0, 18.0), 2);
        p.text(&text, 11.0, REGULAR, 0xFF6961, rect(br.left + 25.0, br.top, tw2 + 2.0, 19.0), 0);
        y += BADGE_H;
    }
    let side = draw_side(p, row, tx + tw, y);
    if row.spark.len() >= 2 {
        spark(p, tx, y + 4.0, tw - side, 14.0, &row.spark, row.spark_color);
    }
}

fn draw_compact_row(p: &mut Painter, c: &Card, dk: &Deck, row: &Row, px: f32, ly: f32, left_w: f32) {
    p.text(&row.short, 10.5, SEMIBOLD, row.short_color, rect(px, ly, C_LABEL_W - 2.0, 18.0), 0);
    let vw = (p.measure(&row.value, 13.0, SEMIBOLD) + 4.0).max(34.0);
    let bar_w = (left_w - C_LABEL_W - 8.0 - vw).max(40.0);
    if let Some(target) = row.bar {
        meter(p, c, dk, row, rect(px + C_LABEL_W, ly + 6.0, bar_w, 6.0), target);
    }
    let vx = px + C_LABEL_W + bar_w + 8.0;
    p.text(&row.value, 13.0, SEMIBOLD, row.color, rect(vx, ly - 1.0, px + left_w - vx, 20.0), 1);
    if row.spark.len() >= 2 {
        spark(p, px + C_LABEL_W, ly + C_ROW, bar_w, 14.0, &row.spark, row.spark_color);
    }
}

fn draw_mini(p: &mut Painter, m: &Mini, px: f32, ly: f32, left_w: f32) {
    let x = px + 24.0;
    let (size, weight, color, y, h, label_w, value_x) = if m.big {
        p.icon(m.icon, px, ly + 2.0, 16.0, m.icon_color, 1.5);
        let w = p.measure(&m.label, 12.5, REGULAR);
        (12.5, SEMIBOLD, 0xA1A1A6, ly, ROW_H, w + 2.0, x + w + 12.0)
    } else {
        p.icon(m.icon, px, ly + 0.5, 15.0, m.icon_color, 1.35);
        (11.5, REGULAR, 0x8E8E93, ly - 1.0, 17.0, 90.0, x + 92.0)
    };
    p.text(&m.label, size, REGULAR, color, rect(x, y, label_w, h), 0);
    p.text(&m.value, size, weight, m.value_color, rect(value_x, y, (px + left_w - value_x).max(10.0), h), 0);
}

fn draw_line(p: &mut Painter, c: &Card, l: &Line, px: f32, ly: f32, left_w: f32, spare: &mut f32) -> f32 {
    let lh = line_h(l);
    let one = lh - 6.0;
    let room = left_w - 24.0;
    let r = rect(px + 24.0, ly, room, one);
    let weight = if l.bold { SEMIBOLD } else { REGULAR };
    let w = p.measure(&l.text, l.size, weight);
    if !l.link && *spare >= one && w > room {
        *spare -= one;
        p.wrapped(p.face, &l.text, l.size, weight, l.color, r.left, ly + 1.0, room, 2.0 * one);
        return lh + one;
    }
    p.text(&l.text, l.size, weight, l.color, r, 0);
    if l.link {
        p.hit(rect(r.left, r.top, w.min(room), one), HitAction::Connect(c.id));
    }
    lh
}

fn stat_size(total: f32, room: f32, parts: usize) -> f32 {
    if total <= room {
        return 11.5;
    }
    ((115.0 * (room - parts as f32) / total).floor() / 10.0).clamp(9.5, 11.5)
}

fn draw_stats(p: &mut Painter, c: &Card, r: D2D_RECT_F) {
    p.fill(rect(r.left, r.top, 1.0, r.bottom - r.top), 0.0, 0x16FFFFFF);
    let right = r.right;
    let mut sy = r.top + 1.0;
    let x1 = r.left + 13.0;
    let col_w = (c.stats.iter().map(|s| p.measure(&s.label, 11.5, REGULAR)).fold(0.0, f32::max) + 6.0).clamp(56.0, 80.0);
    let style = |part: &Part| match part.color {
        Some(col) => (REGULAR, col),
        None if part.strong => (SEMIBOLD, 0xF5F5F7),
        None => (REGULAR, 0x8E8E93),
    };
    for s in &c.stats {
        p.icon(s.icon, x1, sy, 15.0, s.color, 1.35);
        p.text(&s.label, 11.5, REGULAR, 0x8E8E93, rect(x1 + 19.0, sy - 1.0, col_w, 17.0), 0);
        let mut vx = x1 + 19.0 + col_w;
        let total: f32 = s.value.iter().map(|part| p.measure(&part.text, 11.5, style(part).0)).sum();
        if total > right - vx {
            vx = vx.min(x1 + 19.0 + p.measure(&s.label, 11.5, REGULAR) + 6.0);
        }
        let size = stat_size(total, right - vx, s.value.len());
        for part in &s.value {
            if vx >= right - 4.0 {
                break;
            }
            let (wgt, col) = style(part);
            let pw = p.measure(&part.text, size, wgt);
            p.text(&part.text, size, wgt, col, rect(vx, sy - 1.0, (right - vx).min(pw + 1.0), 17.0), 0);
            vx += pw;
        }
        sy += STAT_ROW;
    }
}

fn draw_rail(p: &mut Painter, f: &App, c: &Card, index: usize, r: D2D_RECT_F) {
    let (x, y, w, h) = (r.left, r.top, r.right - r.left, r.bottom - r.top);
    card_chrome(p, r, 11.0);
    p.hit(r, HitAction::SelectCard(index));
    super::strip_icons::tile(p, &f.strip, c.id, (x + 8.0, y + 8.0, 24.0, 7.0), false);
    let roomy = h >= 66.0;
    let (text, color) = c.metrics.first().map_or(("--", 0x8E8E93), |m| (m.1.as_str(), m.2));
    let value_w = if roomy { 0.0 } else { p.measure(text, 12.0, SEMIBOLD).ceil() + 1.0 };
    let name_w = w - 8.0 - 24.0 - 6.0 - 8.0 - value_w;
    let short = match c.id {
        ProviderId::DeepSeek => "DeepSeek",
        ProviderId::Grok => "Grok",
        id => provider_name(id),
    };
    p.text(short, 11.5, BOLD, 0xF5F5F7, rect(x + 38.0, y + 8.0, name_w, 24.0), 0);
    if let Some(i) = &c.incident {
        p.ellipse(x + w - 9.0, y + 9.0, 3.0, rgb(i.color, 1.0));
    }
    if !roomy {
        p.text(text, 12.0, SEMIBOLD, color, rect(x + w - 8.0 - value_w, y + 8.0, value_w, 24.0), 1);
        return;
    }
    let parts: Vec<String> = c.metrics.iter().map(|(l, t, _)| format!("{l} {t}").trim_start().to_string()).collect();
    p.text(&parts.join("  ·  "), 12.5, SEMIBOLD, 0xF5F5F7, rect(x + 10.0, y + 40.0, w - 20.0, 18.0), 0);
    if let Some(pct) = c.main_pct {
        p.progress(rect(x + 10.0, y + 64.0, w - 20.0, 3.0), pct / 100.0, 0x26FFFFFF, band(pct));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jayos_core::model::{ProviderSnapshot, ProviderStatus};

    #[test]
    fn heights_follow_content_and_options() {
        let mut s = ProviderSnapshot::new(ProviderId::Claude, ProviderStatus::Ok);
        s.windows = vec![crate::view::window("5h", 82.0, 2), crate::view::window("Week", 100.0, 60)];
        let o = crate::ui::settings::Settings::default();
        let full = crate::view::card_with(&s, &o, chrono::Utc::now());
        assert_eq!(row_h(&full.rows[0]), ROW_H + TRACK_GAP + TRACK_H + WORD_H + ROW_GAP);
        assert_eq!(row_h(&full.rows[1]), ROW_H + TRACK_GAP + TRACK_H + BADGE_H + ROW_GAP);
        let compact = crate::view::card_with(&s, &crate::ui::settings::Settings { compact: true, ..o }, chrono::Utc::now());
        assert!(hero_height(&compact) < hero_height(&full));
        let mut row = full.rows[0].clone();
        row.word.clear();
        row.pace = None;
        let bare = row_h(&row);
        row.pill = Some(("Projected 147%".into(), 0xFF9F0A));
        assert_eq!(row_h(&row), bare + WORD_H);
        row.spark = vec![0.0, 1.0];
        let shared = row_h(&row);
        assert_eq!(shared, bare + SPARK_H, "the pill shares the line of the curve");
        row.word = "high".into();
        assert_eq!(row_h(&row), shared, "so does the word");
    }

    #[test]
    fn long_stat_values_shrink_to_fit() {
        assert_eq!(stat_size(100.0, 108.0, 4), 11.5);
        let size = stat_size(121.0, 108.0, 4);
        assert!((9.5..11.5).contains(&size), "{size}");
        assert!(121.0 * size / 11.5 + 4.0 <= 108.0);
        assert_eq!(stat_size(300.0, 86.0, 5), 9.5);
    }
}
