use super::*;
use crate::ui::draw::{HitAction, Painter, draw_cards, faded, rect, rgb, xform};
use crate::ui::look::theme::mix;
use crate::ui::{App, CX};

const CHEV_L: &str = "M9.5,3.5 L5,8 L9.5,12.5";
const CHEV_R: &str = "M6.5,3.5 L11,8 L6.5,12.5";

fn on_page(p: &mut Painter, alpha: f32, paint: impl FnOnce(&mut Painter)) {
    let face = std::mem::replace(&mut p.face, Face::Page);
    faded(p, alpha, paint);
    p.face = face;
}

pub fn header_title(p: &mut Painter, f: &App, x: f32, y: f32) -> Option<f32> {
    let q = progress(f.pages.title);
    let (shown, rise) = (ease(Ease::Out, q * TITLE_MS / TITLE_FADE_MS), 6.0 * (1.0 - spring(q)));
    if f.pages.page == Page::Ai {
        p.alpha *= shown;
        return Some(rise);
    }
    on_page(p, shown, |p| p.text(&f.pages.page.title(), 18.0, BOLD, 0xF5F5F7, rect(x, y + rise, 300.0, 29.0), 0));
    None
}

pub fn draw_pages(p: &mut Painter, f: &App, x: f32, y: f32, w: f32, hero_h: f32) {
    let pg = &f.pages;
    let body_h = shared_body(hero_h);
    let sliding = pg.sliding();
    let interactive = p.interactive;
    p.interactive &= !sliding;
    if sliding {
        unsafe { p.g.dc.PushAxisAlignedClip(&rect(x - 2.0, y - 4.0, w + 4.0, body_h + 8.0), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    }
    for page in [Page::Music, Page::Shelf, Page::Ai] {
        let Some((a, dx)) = pg.layer(page).filter(|l| l.0 >= 0.01) else { continue };
        let old = p.push_transform(xform(1.0, dx, 0.0));
        match page {
            Page::Ai => faded(p, a, |p| draw_cards(p, f, x, y, w, hero_h)),
            Page::Music => on_page(p, a, |p| draw_music(p, f, x, y, w, body_h)),
            Page::Shelf => on_page(p, a, |p| draw_shelf(p, f, x, y, w)),
        }
        p.set_transform(old);
    }
    if sliding {
        unsafe { p.g.dc.PopAxisAlignedClip() };
    }
    p.interactive = interactive;
}

fn draw_pager(p: &mut Painter, f: &App, keys: &[Page], ry: f32) {
    let pg = &f.pages;
    let n = keys.len();
    let total = pager_w(n);
    let x = CX - total / 2.0;
    let cy = ry + 13.0;
    let i = index_of(keys, pg.page);
    for (bx, dir, enabled, d) in [(x, -1, i > 0, CHEV_L), (x + total - 26.0, 1, i + 1 < n, CHEV_R)] {
        let hit = PageHit::Step(dir);
        let back = if enabled && hovered(f, &hit) { 0x2AFFFFFF } else { 0x14FFFFFF };
        faded(p, if enabled { 1.0 } else { 0.3 }, |p| {
            p.scaled(pg.press_scale(&hit), bx + 13.0, cy, |p| {
                p.circle(bx + 13.0, cy, 13.0, back);
                p.line_icon(d, bx + 5.0, cy - 8.0, 16.0, 0xE5E5EA, 1.8);
            });
        });
        p.hit(rect(bx, ry, 26.0, 26.0), HitAction::Pages(hit));
    }
    let left = x + 26.0 + 4.0;
    let slot = dots_row_w(n) / n as f32;
    let mut dx = left + 5.0;
    for (j, w) in dot_widths(n, pg.dot_pos()).into_iter().enumerate() {
        let near = ((w - 7.0) / 15.0).clamp(0.0, 1.0);
        let a = (0x4D as f32 + (0xFF - 0x4D) as f32 * near) / 255.0;
        p.fill_rr(rect(dx, cy - 3.5, w, 7.0), 3.5, rgb(mix(0xFFFFFF, 0xF5F5F7, near), a));
        dx += w + 10.0;
        p.hit(rect(left + slot * j as f32, cy - 12.5, slot, 25.0), HitAction::Pages(PageHit::Go(keys[j])));
    }
}

pub fn footer(p: &mut Painter, f: &App, brand_x: f32, ry: f32) -> bool {
    let pg = &f.pages;
    let keys = nav_keys(&f.settings);
    if keys.len() > 1 {
        draw_pager(p, f, &keys, ry);
    }
    let track = pg.track.as_ref().filter(|t| t.active() && pg.page != Page::Music && keys.contains(&Page::Music));
    if let Some(tr) = track {
        let text = format!("♪  {}", joined(" – ", [&tr.title, &tr.artist]));
        let room = CX - pager_w(keys.len()) / 2.0 - 8.0 - brand_x;
        on_page(p, 1.0, |p| {
            let w = p.measure(&text, 12.5, REGULAR).min(210.0).min(room.max(0.0));
            p.text(&text, 12.5, REGULAR, if tr.playing { 0xE5E5EA } else { 0x8E8E93 }, rect(brand_x, ry, w + 1.0, 26.0), 0);
            p.hit(rect(brand_x, ry, w, 26.0), HitAction::Pages(PageHit::OpenMusic));
        });
    }
    track.is_some()
}

pub(super) fn joined(sep: &str, parts: [&String; 2]) -> String {
    parts.into_iter().filter(|x| !x.is_empty()).map(String::as_str).collect::<Vec<_>>().join(sep)
}

pub fn draw_pill(p: &mut Painter, f: &App, x: f32, cy: f32) -> f32 {
    let pg = &f.pages;
    let pw = pg.pill_width(&f.settings);
    let Some(tr) = pg.track.as_ref().filter(|_| pw > 0.0) else { return x + pw };
    let art = pg.art(p.g);
    let tw = Pages::pill_title_w(&f.settings);
    let text = pg.pill_line.clone().unwrap_or_else(|| pg.notch_text(&f.settings));
    let q = progress(pg.pill);
    on_page(p, if tr.playing { 1.0 } else { 0.6 }, |p| {
        p.fill(rect(x + 3.0, cy - 10.5, pw - 6.0, 21.0), 10.0, 0x17FFFFFF);
        let cover = rect(x + 6.0, cy - 8.5, 17.0, 17.0);
        p.fill(cover, 5.0, 0x26FFFFFF);
        match &art {
            Some(b) => p.image(b, cover, 5.0),
            None => p.glyph('\u{E8D6}', 9.0, 0xC7C7CC, cover),
        }
        let tx = cover.right + 6.0;
        p.cropped(rect(tx, cy - 10.5, tw, 21.0), |p| {
            faded(p, 0.2 + 0.8 * q.clamp(0.0, 1.0), |p| p.text(&text, 11.5, SEMIBOLD, 0xF2F2F7, rect(tx, cy - 10.0 + 7.0 * (1.0 - spring(q)), tw, 20.0), 0));
        });
    });
    x + pw
}
