use super::*;
use crate::ui::App;
use crate::ui::draw::{HitAction, Painter, faded, rect};

const NOTE: &str = "M9,19.5 A3,3 0 1 1 9,19.45 M12,19.5 V5 L21,3.4 V7.3 L12,8.9";
const PREV: &str = "M3.5,3 H5.5 V13 H3.5 Z M13,3 L6.5,8 L13,13 Z";
const NEXT: &str = "M10.5,3 H12.5 V13 H10.5 Z M3,3 L9.5,8 L3,13 Z";
const PLAY: &str = "M4.5,2.5 L13.5,8 L4.5,13.5 Z";
const PAUSE: &str = "M4,3 H7 V13 H4 Z M9,3 H12 V13 H9 Z";

pub(super) fn draw_music(p: &mut Painter, f: &App, x: f32, y: f32, w: f32, h: f32) {
    let pg = &f.pages;
    let active = pg.track.as_ref().filter(|t| t.active());
    let has_lyrics = active.is_some() && !pg.lines.is_empty();
    let top = y + ((h - music_height(active.is_some(), has_lyrics)) / 2.0).max(0.0);
    let Some(tr) = active else {
        let (top, cx) = (top + 26.0, x + w / 2.0);
        p.fill(rect(cx - 27.0, top, 54.0, 54.0), 16.0, 0x14FFFFFF);
        p.line_icon(NOTE, cx - 13.0, top + 15.0, 16.0, 0x8E8E93, 1.8);
        p.text(&t("Nothing playing"), 14.0, SEMIBOLD, 0xE5E5EA, rect(x, top + 66.0, w, 19.0), 2);
        return;
    };
    let (top, x, w) = (top + 2.0, x + 4.0, w - 8.0);
    let cover = rect(x, top, 88.0, 88.0);
    p.fill(cover, 18.0, 0x1FFFFFFF);
    match pg.art(p.g) {
        Some(b) => p.image(&b, cover, 18.0),
        None => p.line_icon(NOTE, x + 31.0, top + 32.0, 16.0, 0x8E8E93, 1.8),
    }

    let can = tr.controls;
    let mut right = x + w;
    if can.any() {
        right -= 150.0;
        let toggle = if tr.playing { PAUSE } else { PLAY };
        for (dx, size, cmd, d) in [(16.0, 38.0, Cmd::Prev, PREV), (60.0, 46.0, Cmd::Toggle, toggle), (112.0, 38.0, Cmd::Next, NEXT)] {
            draw_button(p, f, rect(right + dx, top + 44.0 - size / 2.0, size, size), cmd, d, can.allows(cmd));
        }
    }

    let tx = x + 88.0 + 16.0;
    let tw = (right - tx).max(40.0);
    let hint = (!can.any() && tr.app.eq_ignore_ascii_case("cloudmusic.exe")).then_some("To control it here, tick “开启SMTC” in NetEase: Settings, System.");
    let ty = top + if hint.is_some() { 0.0 } else { 9.0 };
    p.text(&tr.title, 18.0, SEMIBOLD, 0xF5F5F7, rect(tx, ty, tw, 24.0), 0);
    p.text(&joined(" · ", [&tr.artist, &tr.album]), 12.5, REGULAR, 0xA1A1A6, rect(tx, ty + 26.0, tw, 17.0), 0);
    let py = ty + 43.0 + if hint.is_some() { 7.0 } else { 12.0 };
    if let Some(h) = hint {
        p.text(&t(h), 11.5, REGULAR, 0xFF9F0A, rect(tx, py + 20.0, tw, 16.0), 0);
    }
    let pos = pg.position();
    let known = tr.duration > 0.0;
    let pos_text = format!("{}{}", if tr.estimated { "≈" } else { "" }, media::format_time(pos));
    let dur_text = if known { media::format_time(tr.duration) } else { "--:--".into() };
    p.text(&pos_text, 11.0, REGULAR, 0x8E8E93, rect(tx, py, 40.0, 15.0), 0);
    p.text(&dur_text, 11.0, REGULAR, 0x8E8E93, rect(tx + tw - 34.0, py, 34.0, 15.0), 1);
    let done = if known { (pos / tr.duration) as f32 } else { 0.0 };
    p.progress(rect(tx + 46.0, py + 5.5, (tw - 86.0).max(10.0), 4.0), done, 0x26FFFFFF, 0xF5F5F7);

    if has_lyrics {
        draw_lyrics(p, pg, rect(x, top + 104.0, w, 72.0));
    }
}

fn draw_button(p: &mut Painter, f: &App, r: D2D_RECT_F, cmd: Cmd, d: &'static str, on: bool) {
    let hit = PageHit::Media(cmd);
    let hot = on && hovered(f, &hit);
    let radius = (r.right - r.left) / 2.0;
    let (cx, cy) = (r.left + radius, r.top + radius);
    let play = cmd == Cmd::Toggle;
    faded(p, if on { 1.0 } else { 0.3 }, |p| {
        p.scaled(f.pages.press_scale(&hit), cx, cy, |p| {
            if play {
                p.circle(cx, cy, radius, 0xFFF5F5F7);
            }
            if hot {
                p.circle(cx, cy, radius, if play { 0x33FFFFFF } else { 0x1FFFFFFF });
            }
            p.fill_icon(d, cx - 8.0, cy - 8.0, 16.0, 16.0, if play { 0x111113 } else { 0xE5E5EA });
        });
    });
    if on {
        p.hit(r, HitAction::Pages(hit));
    }
}

fn draw_lyrics(p: &mut Painter, pg: &Pages, r: D2D_RECT_F) {
    let now = pg.lyric_index();
    let line = |i: i32| pg.lines.get(i as usize).map_or("", |l| l.text.as_str());
    let current = if line(now).is_empty() { "♪" } else { line(now) };
    let q = progress(pg.lyric);
    let fade = 0.25 + 0.75 * (q * LYRIC_MS / 300.0).clamp(0.0, 1.0);
    let y = r.top + 2.5 + 22.0 * pg.lyric_dir * (1.0 - spring(q));
    let w = r.right - r.left;
    p.cropped(r, |p| {
        p.text(line(now - 1), 12.5, REGULAR, 0x5E5E63, rect(r.left, y, w, 17.0), 2);
        faded(p, fade, |p| p.text(current, 17.0, SEMIBOLD, 0xF5F5F7, rect(r.left, y + 22.0, w, 23.0), 2));
        p.text(line(now + 1), 12.5, REGULAR, 0x8E8E93, rect(r.left, y + 50.0, w, 17.0), 2);
    });
}
