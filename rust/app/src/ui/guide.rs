use jayos_core::model::ProviderId;

use super::draw::{argb, rect};
use super::kit::{Kit, R, REGULAR, SEMIBOLD};
use super::parts::*;
use crate::i18n::{t, tf};

const X0: f32 = 23.0;
const INNER: f32 = 334.0;
const ART_Y: f32 = 46.0;
pub const ART_H: f32 = 168.0;

pub const PAGES: [&str; 6] = [
    "Move the mouse to the top and click",
    "Your limits at a glance",
    "See what your agents are doing",
    "Approve from the notch",
    "AIs write to each other: say “ask Codex to…”",
    "Make it yours",
];

pub fn art(k: &mut Kit, page: usize, a: f32, (x, y, w): (f32, f32, f32), slide: f32) {
    let frame = rect(x, y, w, ART_H);
    k.fill_rgb(frame, 12.0, CARD);
    k.push_clip(frame, 12.0);
    k.set_offset(slide + x + (w - INNER) / 2.0 - X0, y - ART_Y);
    [art_notch, art_limits, art_rings, art_approve, art_mail, art_yours][page](k, a);
    k.set_offset(slide, 0.0);
    k.pop_clip();
}

pub const STILL: [f32; PAGES.len()] = [3.3, 1.9, 3.7, 2.2, 1.1, 2.6];

const CX: f32 = X0 + INNER / 2.0;

fn ramp(x: f32, from: f32, to: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

fn lap(a: f32, secs: f32) -> f32 {
    (a % secs) / secs
}

fn tour(a: f32, n: usize, secs: f32) -> (usize, f32) {
    let x = a / secs;
    let f = x.fract();
    (x as usize % n, ramp(f, 0.0, 0.2) * (1.0 - ramp(f, 0.8, 1.0)))
}

fn spot(k: &mut Kit, r: R, label: &str, strength: f32) {
    faded(k, strength.clamp(0.0, 1.0), |k| {
        k.stroke(rect(r.left - 3.0, r.top - 3.0, r.right - r.left + 6.0, r.bottom - r.top + 6.0), 8.0, opaque(BLUE), 2.0);
        let text = t(label);
        let w = k.measure(&text, 11.5, SEMIBOLD) + 16.0;
        let chip = rect(CX - w / 2.0, ART_Y + ART_H - 25.0, w, 20.0);
        k.fill_rgb(chip, 10.0, BLUE);
        k.text(&text, 11.5, SEMIBOLD, 0xFFFFFF, chip, 2);
    });
}

fn notch(k: &Kit, y: f32, w: f32, h: f32) {
    k.fill_rgb(rect(CX - w / 2.0, y - 10.0, w, h + 10.0), 10.0, 0x000000);
}

fn screen(k: &Kit) -> R {
    let r = rect(X0 + 20.0, ART_Y + 22.0, INNER - 40.0, ART_H - 40.0);
    k.fill_rgb(r, 8.0, RAISED);
    r
}

fn pointer(k: &Kit, x: f32, y: f32) {
    for i in 0..16 {
        let dy = i as f32;
        let (left, w) = if i < 12 { (x, dy * 0.75 + 1.0) } else { (x + 3.5, 3.5) };
        k.fill_rgb(rect(left, y + dy, w, 1.2), 0.0, 0xFFFFFF);
    }
}

fn click(k: &Kit, x: f32, y: f32, f: f32) {
    if f > 0.0 && f < 1.0 {
        k.ring(x, y, 5.0 + 12.0 * f, argb((((1.0 - f) * 220.0) as u32) << 24 | BLUE), 2.0);
    }
}

fn track(k: &Kit, r: R, part: f32, color: u32) {
    let half = (r.bottom - r.top) / 2.0;
    k.fill_rgb(r, half, LIFTED);
    k.fill_rgb(R { right: r.left + (r.right - r.left) * part, ..r }, half, color);
}

fn bar(k: &Kit, x: f32, y: f32, w: f32, part: f32, color: u32) {
    track(k, rect(x, y, w, 8.0), part, color);
}

fn art_notch(k: &mut Kit, a: f32) {
    let u = lap(a, 4.4);
    let gone = 1.0 - ramp(u, 0.90, 0.98);
    let peek = ramp(u, 0.28, 0.38) * gone;
    let open = ramp(u, 0.56, 0.68) * gone;
    let s = screen(k);
    k.push_clip(s, 8.0);
    notch(k, s.top, 120.0 + 18.0 * peek, 24.0 + 5.0 * peek);
    for (x, id, text, color) in [(CX - 52.0, ProviderId::Claude, "42%", GREEN), (CX + 6.0, ProviderId::Codex, "18%", GREEN)] {
        k.provider_tile(id, x, s.top + 5.0, 14.0, 4.0);
        k.text(text, 11.0, SEMIBOLD, color, rect(x + 18.0, s.top + 4.0, 32.0, 16.0), 0);
    }
    k.pop_clip();
    faded(k, open, |k| {
        let top = s.top + 36.0 + 12.0 * open;
        k.fill_rgb(rect(CX - 100.0, top, 200.0, 72.0), 12.0, 0x000000);
        k.provider_tile(ProviderId::Claude, CX - 88.0, top + 9.0, 16.0, 4.0);
        k.text("Claude", 11.5, SEMIBOLD, WHITE, rect(CX - 66.0, top + 8.0, 90.0, 18.0), 0);
        for (y, label, part) in [(top + 32.0, "5h".to_string(), 0.42), (top + 49.0, t("week"), 0.18)] {
            k.text(&label, 10.0, REGULAR, GREY, rect(CX - 88.0, y - 4.0, 40.0, 16.0), 0);
            bar(k, CX - 48.0, y, 102.0, part * open, GREEN);
            k.text(&format!("{:.0}%", part * 100.0), 10.0, SEMIBOLD, WHITE, rect(CX + 58.0, y - 4.0, 30.0, 16.0), 1);
        }
    });
    let py = s.top + 100.0 - 82.0 * ramp(u, 0.04, 0.28);
    click(k, CX + 14.0, py, (u - 0.46) / 0.12);
    pointer(k, CX + 14.0, py);
}

fn art_limits(k: &mut Kit, a: f32) {
    let card = rect(X0 + 14.0, ART_Y + 16.0, 222.0, ART_H - 32.0);
    k.fill_rgb(card, 10.0, RAISED);
    let x = card.left + 12.0;
    let w = card.right - card.left - 24.0;
    k.provider_tile(ProviderId::Claude, x, card.top + 10.0, 20.0, 5.0);
    k.text("Claude", 12.5, SEMIBOLD, WHITE, rect(x + 28.0, card.top + 10.0, 90.0, 20.0), 0);
    let ring = rect(card.right - 34.0, card.top + 8.0, 24.0, 24.0);
    k.fill_rgb(ring, 8.0, LIFTED);
    k.glyph('\u{E72C}', 12.0, WHITE, ring);
    let grow = ramp(a, 0.1, 0.9);
    let mut y = card.top + 44.0;
    for (left, when, color) in [(0.72, "2h 26m", GREEN), (0.24, "3d 4h", ORANGE)] {
        k.text(&format!("{:.0}%", left * 100.0 * grow), 13.0, SEMIBOLD, WHITE, rect(x, y, 50.0, 18.0), 0);
        k.text(when, 11.0, REGULAR, GREY, rect(x + w - 70.0, y, 70.0, 18.0), 1);
        bar(k, x, y + 22.0, w, left * grow, color);
        y += 40.0;
    }
    let tag = tf("Projected {0}%", &[&132]);
    let tw = k.measure(&tag, 11.0, SEMIBOLD).ceil() + 14.0;
    let pill = rect(x + 44.0, card.top + 84.0, tw, 18.0);
    k.fill_rgb(pill, 9.0, 0x4A3A22);
    k.text(&tag, 11.0, SEMIBOLD, 0xFFB340, pill, 2);
    let side = |i: usize| rect(card.right + 10.0, card.top + i as f32 * 72.0, X0 + INNER - 14.0 - card.right - 10.0, 64.0);
    for (i, id) in [ProviderId::Codex, ProviderId::DeepSeek].into_iter().enumerate() {
        let r = side(i);
        k.fill_rgb(r, 10.0, RAISED);
        k.provider_tile(id, (r.left + r.right) / 2.0 - 11.0, r.top + 14.0, 22.0, 6.0);
        bar(k, r.left + 12.0, r.top + 46.0, r.right - r.left - 24.0, 0.6 * grow, BLUE);
    }
    if a > 1.0 {
        let (i, s) = tour(a - 1.0, 5, 1.8);
        let (r, label) = match i {
            0 => (rect(x, card.top + 44.0, w, 32.0), "What is left"),
            1 => (rect(x + w - 56.0, card.top + 44.0, 56.0, 18.0), "Time until it resets"),
            2 => (pill, "You will run out early"),
            3 => (ring, "Refresh now"),
            _ => (side(0), "Switch AI"),
        };
        spot(k, r, label, s);
    }
}

fn art_rings(k: &mut Kit, a: f32) {
    let panel = rect(CX - 152.0, ART_Y, 304.0, 126.0);
    k.fill_rgb(rect(panel.left, panel.top - 14.0, 304.0, 140.0), 14.0, 0x000000);
    let items = [
        (ProviderId::Claude, BLUE, "Working", "Leave it, it is still working"),
        (ProviderId::Codex, YELLOW, "Waiting for you", "Click: approve or answer there"),
        (ProviderId::DeepSeek, GREEN, "Finished", "Click: see the result"),
    ];
    const TILE: f32 = 40.0;
    let at = |i: usize| (CX - TILE / 2.0 + (i as f32 - 1.0) * 98.0, ART_Y + 26.0);
    for (i, (id, color, label, _)) in items.into_iter().enumerate() {
        let (x, y) = at(i);
        k.provider_tile(id, x, y, TILE, 10.0);
        if color == GREEN {
            k.circle(x + TILE - 2.0, y + TILE - 2.0, 9.0, opaque(GREEN));
            k.glyph('\u{E73E}', 10.0, 0xFFFFFF, rect(x + TILE - 13.0, y + TILE - 13.0, 22.0, 22.0));
        } else {
            k.stroke(rect(x - 4.0, y - 4.0, TILE + 8.0, TILE + 8.0), 14.0, opaque(color), 2.5);
        }
        k.text(&t(label), 12.0, SEMIBOLD, color, rect(x - 29.0, y + TILE + 16.0, 98.0, 18.0), 2);
    }
    const SECS: f32 = 2.6;
    let (i, s) = tour(a, items.len(), SECS);
    let (_, color, _, hint) = items[i];
    faded(k, s, |k| k.text(&t(hint), 12.0, SEMIBOLD, color, rect(X0 + 8.0, ART_Y + ART_H - 32.0, INNER - 16.0, 22.0), 2));
    let (from, to) = (at((i + items.len() - 1) % items.len()), at(i));
    let go = if a < SECS { 1.0 } else { ramp(lap(a, SECS), 0.0, 0.25) };
    let (px, py) = (from.0 + (to.0 - from.0) * go + TILE * 0.6, to.1 + TILE * 0.62);
    if color != BLUE {
        click(k, px, py, (lap(a, SECS) - 0.35) / 0.2);
    }
    pointer(k, px, py);
}

fn art_approve(k: &mut Kit, a: f32) {
    const SECS: f32 = 4.6;
    let u = lap(a, SECS);
    let here = ((a / SECS) as usize).is_multiple_of(2);
    let drop = ramp(u, 0.04, 0.2);
    let shown = drop * (1.0 - ramp(u, 0.86, 0.96));
    notch(k, ART_Y + 12.0, 110.0, 20.0);
    let card = rect(CX - 130.0, ART_Y + 38.0 - 16.0 * (1.0 - drop), 260.0, 118.0);
    faded(k, shown, |k| {
        k.fill_rgb(card, 16.0, 0x000000);
        let (x, w) = (card.left + 16.0, 228.0);
        k.provider_tile(ProviderId::Claude, x, card.top + 12.0, 20.0, 5.0);
        k.text(&t(if here { "Run a command" } else { "Use your screen" }), 13.0, SEMIBOLD, WHITE, rect(x + 28.0, card.top + 11.0, w - 28.0, 22.0), 0);
        k.fill_rgb(rect(x, card.top + 42.0, w, 26.0), 6.0, CARD);
        k.text(if here { "npm install" } else { "Photoshop" }, 11.5, REGULAR, LIGHT, rect(x + 10.0, card.top + 42.0, w - 20.0, 26.0), 0);
        let blue = if u > 0.62 && u < 0.72 { 0x409CFF } else { BLUE };
        let (main, mw) = if here { ("Allow", 110.0) } else { ("Confirm in its window", 150.0) };
        for (left, bw, color, ink, label) in [(x, mw, blue, 0xFFFFFF, main), (x + mw + 8.0, w - mw - 8.0, 0x3A1D1D, 0xFF6961, "Deny")] {
            let b = rect(left, card.top + 78.0, bw, 28.0);
            k.fill_rgb(b, 8.0, color);
            k.text(&t(label), 12.0, SEMIBOLD, ink, b, 2);
        }
        let go = ramp(u, 0.28, 0.56);
        let (px, py) = (card.right - 12.0 - (card.right - 12.0 - x - mw * 0.7) * go, card.bottom + 4.0 - 24.0 * go);
        click(k, px, py, (u - 0.6) / 0.12);
        pointer(k, px, py);
    });
}

fn art_mail(k: &mut Kit, a: f32) {
    const SECS: f32 = 2.4;
    let u = lap(a, SECS);
    let go = ramp(u, 0.1, 0.8);
    let y = ART_Y + 42.0;
    let ids = [ProviderId::Claude, ProviderId::Codex, ProviderId::DeepSeek];
    let at = |i: usize| CX - 20.0 + (i as f32 - 1.0) * 118.0;
    for (i, id) in ids.into_iter().enumerate() {
        k.provider_tile(id, at(i), y, 40.0, 10.0);
    }
    let leg = (a / SECS) as usize % 3;
    let (from, to) = (at(leg), at((leg + 1) % 3));
    faded(k, ramp(u, 0.05, 0.15) * (1.0 - ramp(u, 0.82, 0.92)), |k| {
        let lift = (go * std::f32::consts::PI).sin();
        let e = rect(from + (to - from) * go - 2.0, y - 8.0 - 22.0 * lift, 44.0, 30.0);
        k.fill_rgb(e, 5.0, CARD);
        k.stroke(e, 5.0, opaque(WHITE), 2.0);
        for i in 0..18 {
            let dx = i as f32;
            for x in [e.left + 4.0 + dx, e.right - 6.0 - dx] {
                k.fill_rgb(rect(x, e.top + 4.0 + dx * 0.65, 2.0, 2.0), 1.0, WHITE);
            }
        }
    });
    let panel = rect(X0 + 24.0, ART_Y + 100.0, INNER - 48.0, 36.0);
    k.fill_rgb(panel, 10.0, 0x000000);
    k.text("JayOS", 11.5, REGULAR, GREY, rect(panel.left + 12.0, panel.top, 60.0, 36.0), 0);
    let x = panel.right - 142.0;
    let color = if go >= 1.0 { GREEN } else { BLUE };
    track(k, rect(x, panel.top + 17.0, 90.0, 2.0), go, color);
    k.circle(x + 90.0 * go, panel.top + 18.0, 4.0, opaque(color));
    k.glyph('\u{E9E9}', 13.0, WHITE, rect(panel.right - 36.0, panel.top + 8.0, 20.0, 20.0));
    if a > SECS * 3.0 {
        let (_, s) = tour(a, 1, SECS * 1.5);
        spot(k, rect(x - 4.0, panel.top + 8.0, 98.0, 20.0), "Click to open the mailbox", s * 0.9);
    }
}

fn art_yours(k: &mut Kit, a: f32) {
    let drag = ramp(lap(a, 6.0), 0.06, 0.28);
    let s = screen(k);
    k.push_clip(s, 8.0);
    notch(k, s.top, 130.0, 26.0);
    k.pop_clip();
    let pin = rect(CX + 36.0, s.top + 3.0, 20.0, 20.0);
    k.glyph('\u{E718}', 13.0, BLUE, pin);
    let p = rect(CX - 82.0, s.top + 34.0 + 30.0 * drag, 164.0, 56.0);
    k.fill_rgb(p, 10.0, 0x000000);
    bar(k, p.left + 14.0, p.top + 13.0, 136.0, 0.7, BLUE);
    let sliders = rect(p.right - 30.0, p.bottom - 26.0, 20.0, 20.0);
    k.glyph('\u{E9E9}', 13.0, WHITE, sliders);
    if drag < 1.0 {
        pointer(k, CX - 20.0, p.top + 4.0);
    }
    let (i, st) = tour(a, 3, 2.0);
    let (at, label) = [(p, "Drag it down to float"), (pin, "Keep the notch showing"), (sliders, "Settings")][i];
    spot(k, at, label, st);
}
