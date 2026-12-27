use jayos_core::model::ProviderId;

use crate::ui::gfx::Gfx;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Neutral,
    Danger,
    Option,
    Link,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub text: String,
    pub sub: String,
    pub kind: ButtonKind,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Mark { mark: String, color: u32, title: String },
    Text { text: String, size: f32, color: u32, bold: bool, max_h: f32, mono: bool },
    Detail { text: String, mono: bool, diff: bool, max_h: f32, scroll: usize },
    Scroll { blocks: Vec<Block>, max_h: f32, scroll: usize },
    Buttons(Vec<usize>),
    Options(Vec<usize>),
    Gap(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct RequestUi {
    pub agent: ProviderId,
    pub head: String,
    pub badge: String,
    pub blocks: Vec<Block>,
    pub buttons: Vec<Button>,
    pub scroll: Vec<f32>,
}

const SCROLL_GUTTER: f32 = 12.0;

pub fn request_height(g: &Gfx, req: &RequestUi) -> f32 {
    let w = CARD_W - 2.0 * CARD_PAD_X;
    let h = CARD_PAD_TOP + 18.0 + 8.0 + blocks_height(g, req, &req.blocks, w);
    (h + CARD_PAD_BOT).ceil()
}

const BIG_H: f32 = 34.0;
const BIG_GAP: f32 = 8.0;
const LINK_H: f32 = 24.0;

fn big_rects(n: usize, x: f32, y: f32, w: f32, stacked: bool) -> Vec<D2D_RECT_F> {
    let step = |i: usize| i as f32 * (BIG_H + BIG_GAP);
    let side = (w - BIG_GAP * n.saturating_sub(1) as f32) / n.max(1) as f32;
    (0..n).map(|i| if stacked { rect(x, y + step(i), w, BIG_H) } else { rect(x + i as f32 * (side + BIG_GAP), y, side, BIG_H) }).collect()
}

fn place_buttons(g: &Gfx, req: &RequestUi, ids: &[usize], x: f32, y: f32, w: f32) -> (Vec<(usize, D2D_RECT_F)>, f32) {
    let (links, big): (Vec<usize>, Vec<usize>) = ids.iter().partition(|&&i| req.buttons[i].kind == ButtonKind::Link);
    let row = big_rects(big.len(), x, y, w, false);
    let tight = |(i, r): (&usize, &D2D_RECT_F)| measure(g, Face::Notch, &req.buttons[*i].text, 13.0, SEMIBOLD) > r.right - r.left - 16.0;
    let stacked = big.len() >= 2 && big.iter().zip(&row).any(tight);
    let mut placed: Vec<_> = big.iter().copied().zip(big_rects(big.len(), x, y, w, stacked)).collect();
    let bottom = placed.last().map_or(y, |(_, r)| r.bottom + 4.0);
    let mut lx = x + 2.0;
    for &i in &links {
        let lw = measure(g, Face::Notch, &req.buttons[i].text, 12.0, REGULAR);
        placed.push((i, rect(lx, bottom, lw + 2.0, LINK_H)));
        lx += lw + 18.0;
    }
    (placed, bottom - y + if links.is_empty() { 0.0 } else { LINK_H + 2.0 })
}

fn option_height(g: &Gfx, b: &Button, w: f32) -> f32 {
    let th = text_h(g, &b.text, 12.5, REGULAR, w - 24.0);
    let sh = text_h(g, &b.sub, 11.0, REGULAR, w - 24.0);
    12.0 + th + if b.sub.is_empty() { 0.0 } else { sh + 2.0 } + 6.0
}

fn text_h(g: &Gfx, s: &str, size: f32, weight: i32, w: f32) -> f32 {
    wrapped_layout(g, Face::Notch, s, size, weight, w).1
}

fn face(mono: bool) -> Face {
    if mono { Face::Mono } else { Face::Notch }
}

fn weight(bold: bool) -> i32 {
    if bold { SEMIBOLD } else { REGULAR }
}

fn blocks_height(g: &Gfx, req: &RequestUi, blocks: &[Block], w: f32) -> f32 {
    blocks.iter().map(|b| block_height(g, req, b, w)).sum()
}

fn scroll_extent(g: &Gfx, req: &RequestUi, b: &Block, w: f32) -> Option<(f32, f32)> {
    match b {
        Block::Detail { text, mono, max_h, .. } => {
            let content = wrapped_layout(g, face(*mono), text, 12.0, REGULAR, w - 14.0 - SCROLL_GUTTER).1;
            Some((content, content.min(*max_h)))
        }
        Block::Scroll { blocks, max_h, .. } => {
            let content = blocks_height(g, req, blocks, w - SCROLL_GUTTER);
            Some((content, content.min(*max_h)))
        }
        _ => None,
    }
}

fn block_height(g: &Gfx, req: &RequestUi, b: &Block, w: f32) -> f32 {
    match b {
        Block::Mark { title, .. } => text_h(g, title, 15.0, SEMIBOLD, w - 28.0).max(20.0),
        Block::Text { text, size, bold, max_h, mono, .. } => wrapped_layout(g, face(*mono), text, *size, weight(*bold), w).1.min(*max_h),
        Block::Detail { .. } => 8.0 + scroll_extent(g, req, b, w).map_or(0.0, |e| e.1) + 16.0 + 10.0,
        Block::Scroll { .. } => scroll_extent(g, req, b, w).map_or(0.0, |e| e.1),
        Block::Buttons(ids) => place_buttons(g, req, ids, 0.0, 0.0, w).1,
        Block::Options(ids) => ids.iter().map(|&i| option_height(g, &req.buttons[i], w)).sum(),
        Block::Gap(h) => *h,
    }
}

pub fn request_scroll_max(g: &Gfx, req: &RequestUi, id: usize) -> f32 {
    let block = req.blocks.iter().find(|b| matches!(b, Block::Detail { scroll, .. } | Block::Scroll { scroll, .. } if *scroll == id));
    block.and_then(|b| scroll_extent(g, req, b, CARD_W - 2.0 * CARD_PAD_X)).map_or(0.0, |(content, shown)| (content - shown).max(0.0))
}

pub fn request_scroll_at(hits: &[Hit], x: f32, y: f32) -> Option<usize> {
    hits.iter().rev().find_map(|h| match h.action {
        HitAction::RequestScroll(id) if inside(&h.rect, x, y) => Some(id),
        _ => None,
    })
}

const DIFF_COLORS: [u32; 3] = [0x8E8E93, 0xFF6961, 0x30D158];

fn diff_color(line: &str) -> Option<u32> {
    let [meta, gone, new] = DIFF_COLORS;
    match line.as_bytes() {
        l if [b"---", b"+++", b"***"].iter().any(|m| l.starts_with(*m)) || l.starts_with(b"@@") => Some(meta),
        [b'-', ..] => Some(gone),
        [b'+', ..] => Some(new),
        _ => None,
    }
}

fn diff_runs(text: &str) -> Vec<(u32, u32, u32)> {
    let mut runs: Vec<(u32, u32, u32)> = Vec::new();
    let mut pos = 0u32;
    for line in text.split('\n') {
        let len = line.encode_utf16().count() as u32;
        match (diff_color(line), runs.last_mut()) {
            (Some(c), Some(last)) if last.0 == c && last.1 + last.2 + 1 == pos => last.2 += len + 1,
            (Some(c), _) => runs.push((c, pos, len)),
            (None, _) => {}
        }
        pos += len + 1;
    }
    runs
}

fn draw_detail_text(p: &Painter, text: &str, x: f32, y: f32, w: f32, mono: bool, diff: bool) {
    let (layout, _) = wrapped_layout(p.g, face(mono), text, 12.0, REGULAR, w);
    let Some(layout) = layout else { return };
    let runs = if diff { diff_runs(text) } else { Vec::new() };
    unsafe {
        for color in DIFF_COLORS {
            let Ok(brush) = p.dc().CreateSolidColorBrush(&rgb(crate::ui::look::theme::map(color, false), p.alpha), None) else { continue };
            for (_, start, len) in runs.iter().filter(|r| r.0 == color) {
                let _ = layout.SetDrawingEffect(&brush, DWRITE_TEXT_RANGE { startPosition: *start, length: *len });
            }
        }
        p.g.dc.DrawTextLayout(v2(x, y), &layout, p.color(rgb(0xE5E5EA, 1.0)), D2D1_DRAW_TEXT_OPTIONS_NONE);
    }
}

fn draw_scrollbar(p: &Painter, view: D2D_RECT_F, content: f32, offset: f32) {
    let vh = view.bottom - view.top;
    if content <= vh + 0.5 {
        return;
    }
    let thumb = (vh * vh / content).max(22.0).min(vh);
    let t = view.top + (vh - thumb) * (offset / (content - vh)).clamp(0.0, 1.0);
    p.fill(rect(view.right - 6.0, t + 1.0, 4.0, thumb - 2.0), 2.0, 0x38FFFFFF);
}

pub(super) fn draw_request(p: &mut Painter, req: &RequestUi, cx: f32, dy: f32, hover: Option<&HitAction>) {
    let x = cx - CARD_W / 2.0 + CARD_PAD_X;
    let w = CARD_W - 2.0 * CARD_PAD_X;
    let y = CARD_PAD_TOP + dy;

    p.provider_tile(req.agent, x, y, 18.0, 4.0);
    let bw = p.measure(&req.badge, 11.0, SEMIBOLD);
    p.text(&req.head, 12.0, SEMIBOLD, 0xA1A1A6, rect(x + 26.0, y, w - 30.0 - bw, 18.0), 0);
    p.text(&req.badge, 11.0, SEMIBOLD, 0x8E8E93, rect(x + w - bw - 1.0, y, bw + 1.0, 18.0), 1);
    draw_blocks(p, req, &req.blocks, x, y + 18.0 + 8.0, w, hover);
}

fn scrolled(p: &mut Painter, req: &RequestUi, id: usize, view: D2D_RECT_F, content: f32, draw: impl FnOnce(&mut Painter, f32)) {
    let off = req.scroll.get(id).copied().unwrap_or(0.0).clamp(0.0, (content - (view.bottom - view.top)).max(0.0));
    p.hit(view, HitAction::RequestScroll(id));
    p.hit_clip = Some(view);
    p.cropped(view, |p| draw(p, off));
    p.hit_clip = None;
    draw_scrollbar(p, view, content, off);
}

fn draw_blocks(p: &mut Painter, req: &RequestUi, blocks: &[Block], x: f32, mut y: f32, w: f32, hover: Option<&HitAction>) {
    for b in blocks {
        let bh = block_height(p.g, req, b, w);
        match b {
            Block::Mark { mark, color, title } => {
                p.ellipse(x + 10.0, y + 10.0, 10.0, rgb(*color, 1.0));
                p.text(mark, 12.0, BOLD, 0xFFFFFF, rect(x, y, 20.0, 20.0), 2);
                let th = text_h(p.g, title, 15.0, SEMIBOLD, w - 28.0);
                p.wrapped(Face::Notch, title, 15.0, SEMIBOLD, 0xF5F5F7, x + 28.0, y + (bh - th) / 2.0, w - 28.0, 200.0);
            }
            Block::Text { text, size, color, bold, max_h, mono } => {
                p.wrapped(face(*mono), text, *size, weight(*bold), *color, x, y, w, *max_h);
            }
            Block::Detail { text, mono, diff, scroll, .. } => {
                let (content, vh) = scroll_extent(p.g, req, b, w).unwrap_or((0.0, 0.0));
                p.fill(rect(x, y + 8.0, w, vh + 16.0), 8.0, 0x0DFFFFFF);
                let view = rect(x + 10.0, y + 16.0, w - 14.0, vh);
                scrolled(p, req, *scroll, view, content, |p, off| draw_detail_text(p, text, view.left, view.top - off, w - 14.0 - SCROLL_GUTTER, *mono, *diff));
            }
            Block::Scroll { blocks, scroll, .. } => {
                let (content, vh) = scroll_extent(p.g, req, b, w).unwrap_or((0.0, 0.0));
                let view = rect(x, y, w, vh);
                scrolled(p, req, *scroll, view, content, |p, off| draw_blocks(p, req, blocks, x, y - off, w - SCROLL_GUTTER, hover));
            }
            Block::Buttons(ids) => {
                for (i, r) in place_buttons(p.g, req, ids, x, y, w).0 {
                    let btn = &req.buttons[i];
                    let action = HitAction::Request(i);
                    let hot = hover == Some(&action);
                    let (bg, fg) = match btn.kind {
                        ButtonKind::Primary => (0xFF0A84FF, 0xFFFFFF),
                        ButtonKind::Danger => (0x38FF453A, 0xFF6961),
                        _ => (0x1FFFFFFF, 0xF5F5F7),
                    };
                    if btn.kind == ButtonKind::Link {
                        p.text(&btn.text, 12.0, REGULAR, if hot { 0xF5F5F7 } else { 0x98989D }, r, 0);
                    } else {
                        faded(p, if hot { 0.85 } else { 1.0 }, |p| {
                            p.fill(r, 10.0, bg);
                            p.text(&btn.text, 13.0, SEMIBOLD, fg, r, 2);
                        });
                    }
                    p.hit(r, action);
                }
            }
            Block::Options(ids) => {
                let mut oy = y;
                for &i in ids {
                    let btn = &req.buttons[i];
                    let oh = option_height(p.g, btn, w);
                    let r = rect(x, oy, w, oh - 6.0);
                    let (bg, border) = if btn.selected { (0x260A84FF, 0xFF0A84FF) } else { (0x14FFFFFF, 0x26FFFFFF) };
                    faded(p, if hover == Some(&HitAction::Request(i)) { 0.85 } else { 1.0 }, |p| {
                        p.boxed(r, 8.0, bg, border);
                        let th = p.wrapped(Face::Notch, &btn.text, 12.5, REGULAR, 0xF5F5F7, x + 12.0, oy + 6.0, w - 24.0, 200.0);
                        if !btn.sub.is_empty() {
                            p.wrapped(Face::Notch, &btn.sub, 11.0, REGULAR, 0x8E8E93, x + 12.0, oy + 8.0 + th, w - 24.0, 200.0);
                        }
                    });
                    p.hit(r, HitAction::Request(i));
                    oy += oh;
                }
            }
            Block::Gap(_) => {}
        }
        y += bh;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbouring_diff_lines_share_one_run() {
        assert_eq!(diff_runs("a.rs\n- x\n- 好\n+ y\n\n+ z"), [(0xFF6961, 5, 7), (0x30D158, 13, 3), (0x30D158, 18, 3)]);
        assert!(diff_runs("plain").is_empty());
    }

    #[test]
    fn stacked_buttons_take_one_row_each() {
        assert!(big_rects(0, 0.0, 0.0, 348.0, false).is_empty());
        let side = big_rects(3, 0.0, 5.0, 348.0, false);
        assert_eq!((side[2].top, side[2].bottom, side[0].right), (5.0, 5.0 + BIG_H, (348.0 - 16.0) / 3.0));
        assert_eq!(side[2].right, 348.0);
        let stack = big_rects(3, 0.0, 5.0, 348.0, true);
        assert_eq!((stack[2].bottom, stack[2].right), (5.0 + 3.0 * BIG_H + 2.0 * BIG_GAP, 348.0));
    }
}
