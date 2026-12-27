use super::*;
use crate::clipboard;
use crate::i18n::tf;
use crate::ui::App;
use crate::ui::draw::{HitAction, Painter, rect};

const DROP_ICON: &str = "M12,3 V15 M7,10 L12,15 L17,10 M4,17 V20 H20 V17";

pub(super) fn hovered(f: &App, h: &PageHit) -> bool {
    matches!(&f.hover, Some(HitAction::Pages(x)) if x == h)
}

fn card(p: &Painter, x: f32, y: f32, w: f32, h: f32, title: &str) -> (D2D_RECT_F, f32) {
    p.boxed(rect(x, y, w, h), 14.0, 0x0DFFFFFF, 0x1CFFFFFF);
    let inner = w - 24.0;
    p.text(&t(title), 14.0, SEMIBOLD, 0xF5F5F7, rect(x + 12.0, y + 10.0, inner / 2.0, 19.0), 0);
    (rect(x + 12.0, y + 10.0, inner, 19.0), inner)
}

pub(super) fn draw_shelf(p: &mut Painter, f: &App, x: f32, y: f32, w: f32) {
    let s = &f.settings;
    let col = shelf_col(s, w);
    let h = f.pages.shelf_height(p.g, s, w);
    draw_files(p, f, x, y, col, h);
    if s.clipboard_history {
        draw_clips(p, f, x + col + 10.0, y, col, h);
    }
}

fn draw_files(p: &mut Painter, f: &App, x: f32, y: f32, w: f32, h: f32) {
    let pg = &f.pages;
    let (head, inner) = card(p, x, y, w, h, "Files");
    let n = pg.shelf.files.len();
    if n > 0 {
        let label = t("Clear");
        let lw = p.measure(&label, 11.5, REGULAR);
        let br = rect(head.right - lw - 16.0, head.top + 0.5, lw + 16.0, 18.0);
        p.scaled(pg.press_scale(&PageHit::ShelfClear), (br.left + br.right) / 2.0, head.top + 9.5, |p| {
            p.fill(br, 7.0, 0x14FFFFFF);
            p.text(&label, 11.5, REGULAR, 0xC7C7CC, br, 2);
        });
        p.hit(br, HitAction::Pages(PageHit::ShelfClear));
        let count = tf("{0} files", &[&n]);
        let cw = p.measure(&count, 11.5, REGULAR);
        p.text(&count, 11.5, REGULAR, 0x8E8E93, rect(br.left - 9.0 - cw, head.top, cw + 1.0, 19.0), 1);
    }
    let (places, widths, area_h) = pg.chips(p.g, inner);
    let area = rect(head.left, y + CARD_HEAD, inner, area_h);
    let (back, edge, msg) = if pg.drop_hover {
        (0x220A84FF, 0xCC0A84FF, "Drop to add to the Shelf")
    } else {
        (0x08FFFFFF, 0x38FFFFFF, "Drag files here")
    };
    p.fill(area, 12.0, back);
    p.outline(area, 12.0, edge, 1.0, Some(&p.res.dash));
    if n == 0 {
        let (cx, cy) = (area.left + inner / 2.0, area.top + area_h / 2.0);
        p.line_icon(DROP_ICON, cx - 12.0, cy - 21.0, 16.0, 0x8E8E93, 1.7);
        p.text(&t(msg), 12.0, REGULAR, 0x8E8E93, rect(area.left + 4.0, cy + 9.0, inner - 8.0, 16.0), 2);
    }
    for (i, ((dx, dy), chip_w)) in places.into_iter().zip(widths).enumerate().filter(|(_, ((_, dy), _))| chip_fits(*dy, area_h)) {
        let path = &pg.shelf.files[i];
        let r = rect(area.left + dx, area.top + dy, chip_w, CHIP_H);
        let hit = PageHit::ShelfOpen(i);
        let icon = pg.icon(p.g, path);
        let hot = hovered(f, &hit) || hovered(f, &PageHit::ShelfRemove(i));
        p.scaled(pg.press_scale(&hit), (r.left + r.right) / 2.0, r.top + CHIP_H / 2.0, |p| {
            p.fill(r, 10.0, if hot { 0x26FFFFFF } else { 0x16FFFFFF });
            if let Some(b) = &icon {
                p.plain_image(b, rect(r.left + 8.0, r.top + 6.0, 20.0, 20.0));
            }
            let tx = r.left + 35.0;
            let name_w = (r.right - 16.0 - p.measure("×", 14.0, REGULAR) - tx).max(10.0);
            p.text(&shelf::display_name(path), 12.0, REGULAR, 0xE5E5EA, rect(tx, r.top, name_w, CHIP_H), 0);
            p.text("×", 14.0, REGULAR, 0x8E8E93, rect(r.right - 20.0, r.top - 2.0, 12.0, CHIP_H), 2);
        });
        p.hit(r, HitAction::Pages(hit));
        p.hit(rect(r.right - 24.0, r.top, 22.0, CHIP_H), HitAction::Pages(PageHit::ShelfRemove(i)));
    }
}

fn draw_clips(p: &mut Painter, f: &App, x: f32, y: f32, w: f32, h: f32) {
    let clips = &f.pages.clips;
    let (head, inner) = card(p, x, y, w, h, "Clipboard");
    let top = y + CARD_HEAD;
    if clips.items.is_empty() {
        p.text(&t("Copied text shows up here"), 12.0, REGULAR, 0x8E8E93, rect(head.left, top + 30.0, inner, 16.0), 2);
    }
    for (i, text) in clips.items.iter().enumerate() {
        let r = rect(head.left, top + i as f32 * (CLIP_ROW + 4.0), inner, CLIP_ROW);
        let hit = PageHit::ClipCopy(i);
        p.fill(r, 9.0, if hovered(f, &hit) { 0x22FFFFFF } else { 0x10FFFFFF });
        let copied = clips.is_copied(text, Instant::now());
        let (text, color) = if copied { (t("Copied ✓"), 0x30D158) } else { (clipboard::one_line(text), 0xE5E5EA) };
        p.text(&text, 12.0, REGULAR, color, rect(r.left + 10.0, r.top, inner - 20.0, CLIP_ROW), 0);
        p.hit(r, HitAction::Pages(hit));
    }
}
