use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use super::draw::rect;
use super::kit::{BOLD, Kit, Panel, PopupKind, R, REGULAR, SEMIBOLD, VK_ESC};
use super::menu::{self, Glyph, Id, Item, Kind, PageId, Section, TILES};
use super::motion::{Ease, ease};
use super::parts::*;
use super::system::{Cmd, Ctx};

pub const W: f32 = 298.0;
pub const H: f32 = 488.0;
const PAGE_TOP: f32 = 38.0;
const PAGE_BOTTOM: f32 = H - 3.0;
const ROW_X: f32 = 15.0;
const ROW_W: f32 = 268.0;
const ROW_H: f32 = 34.0;
const SEP: f32 = 0.6;

const ID_BACK: u32 = 2;
const ID_PREV: u32 = 3;
const ID_NEXT: u32 = 4;
const ID_PREV5: u32 = 5;
const ID_NEXT5: u32 = 6;
const ID_TILE: u32 = 10;
const ID_ROW: u32 = 10_000;
const ROWS: u32 = 10_000;
const VK_LEFT: u32 = 0x25;
const VK_RIGHT: u32 = 0x27;

const GAP: f32 = 14.0;
const HEADER_H: f32 = 19.0;
const ROOT_TOP: f32 = 4.0 + 92.0 + 12.0;
const PAGER_H: f32 = 36.0;
const MANY: usize = 8;

type Screen = Vec<(usize, Range<usize>)>;

fn block_h(s: &Section, n: usize) -> f32 {
    (if s.header.is_empty() { 0.0 } else { HEADER_H }) + n as f32 * ROW_H + n.saturating_sub(1) as f32 * SEP
}

fn screens(sections: &[Section], top: f32) -> Vec<Screen> {
    let room = PAGE_BOTTOM - PAGE_TOP - 4.0;
    let all: f32 = sections.iter().map(|s| block_h(s, s.items.len()) + GAP).sum::<f32>() - GAP;
    if top + all <= room {
        return vec![sections.iter().enumerate().map(|(i, s)| (i, 0..s.items.len())).collect()];
    }
    let room = room - PAGER_H;
    let mut out: Vec<Screen> = vec![Vec::new()];
    let mut used = top;
    for (i, s) in sections.iter().enumerate() {
        let mut from = 0;
        while from < s.items.len() {
            let left = s.items.len() - from;
            let fit = (1..=left).take_while(|n| used + block_h(s, *n) <= room).count();
            let fresh = out.last().is_none_or(|x| x.is_empty());
            if fit == left || fit > 0 && (fresh || block_h(s, left) > room && fit > 2) {
                if let Some(x) = out.last_mut() {
                    x.push((i, from..from + fit));
                }
                used += block_h(s, fit) + GAP;
                from += fit;
            }
            if from < s.items.len() {
                out.push(Vec::new());
                used = 0.0;
            }
        }
    }
    out
}

struct Nav {
    old: PageId,
    old_screen: usize,
    old_x: f32,
    dir: f32,
    start: Option<Instant>,
}

const SLIDE_MS: f32 = 420.0;
const QUICK_MS: f32 = 240.0;
const SLIDE: f32 = 300.0;
const KNOB_MS: f32 = 380.0;

impl Nav {
    fn ms(&self) -> f32 {
        self.start.as_ref().map_or(0.0, ms)
    }

    fn len(&self) -> f32 {
        if self.old_x == 0.0 { SLIDE_MS } else { QUICK_MS }
    }

    fn done(&self) -> bool {
        self.ms() >= self.len() + 10.0
    }

    fn at(&self) -> (f32, f32) {
        let e = ease(Ease::Spring, self.ms() / self.len());
        let from = (self.old_x + self.dir * SLIDE).clamp(-SLIDE, SLIDE);
        (from * (1.0 - e), self.old_x + (-self.dir * SLIDE * 0.3 - self.old_x) * e)
    }
}

pub struct Sheet {
    cx: Ctx,
    built: RefCell<Vec<(PageId, Rc<Built>)>>,
    stack: Vec<(PageId, usize)>,
    opened: Option<Instant>,
    nav: Option<Nav>,
    knobs: Vec<(Id, f32, f32, Instant)>,
    previewing: bool,
}

struct Built {
    sections: Vec<Section>,
    screens: Vec<Screen>,
}

fn page_name(p: PageId) -> String {
    match p {
        PageId::HotkeyFor(_) => "hotkey".into(),
        PageId::SoundFor(done) => if done { "sound-done" } else { "sound-ask" }.into(),
        _ => {
            let name = format!("{p:?}");
            let mut out = String::new();
            for c in name.chars().take_while(|c| *c != '(') {
                if c.is_ascii_uppercase() && !out.is_empty() {
                    out.push('-');
                }
                out.push(c.to_ascii_lowercase());
            }
            out
        }
    }
}

fn start_stack(name: Option<&str>, cx: &Ctx) -> Vec<(PageId, usize)> {
    let mut stack = vec![(PageId::Root, 0)];
    let Some(name) = name else { return stack };
    let all = menu::all_pages(cx);
    if let Some(p) = all.iter().copied().find(|p| page_name(*p) == name) {
        let holds = |q: &&PageId| menu::page(**q, cx).iter().any(|s| s.items.iter().any(|i| i.id == Id::Page(p)));
        if let Some(parent) = all.iter().find(holds)
            && *parent != PageId::Root
            && !matches!(p, PageId::Platform(_) | PageId::HotkeyFor(_))
        {
            stack.push((*parent, 0));
        }
        if p != PageId::Root {
            stack.push((p, first_screen(p, cx)));
        }
    }
    stack
}

fn built(p: PageId, cx: &Ctx) -> Built {
    let sections = menu::page(p, cx);
    let screens = screens(&sections, if p == PageId::Root { ROOT_TOP } else { 0.0 });
    Built { sections, screens }
}

fn first_screen(p: PageId, cx: &Ctx) -> usize {
    let Built { sections, screens } = built(p, cx);
    let chosen = |s: &Screen| s.iter().any(|(i, r)| sections[*i].items[r.clone()].iter().any(|it| it.kind == Kind::Check(true)));
    screens.iter().position(chosen).unwrap_or(0)
}

fn ms(since: &Instant) -> f32 {
    since.elapsed().as_secs_f32() * 1000.0
}

impl Sheet {
    pub fn new(cx: Ctx, page: Option<&str>) -> Self {
        let stack = start_stack(page, &cx);
        Sheet { cx, built: RefCell::default(), stack, opened: None, nav: None, knobs: Vec::new(), previewing: false }
    }

    fn page(&self, p: PageId) -> Rc<Built> {
        if let Some((_, b)) = self.built.borrow().iter().find(|b| b.0 == p) {
            return b.clone();
        }
        let b = Rc::new(built(p, &self.cx));
        self.built.borrow_mut().push((p, b.clone()));
        b
    }

    fn top(&self) -> (PageId, usize) {
        self.stack.last().copied().unwrap_or((PageId::Root, 0))
    }

    fn current(&self) -> PageId {
        self.top().0
    }

    fn slide(&mut self, old: PageId, old_screen: usize, dir: f32) {
        let old_x = self.nav.as_ref().map_or(0.0, |n| n.at().0);
        self.nav = Some(Nav { old, old_screen, old_x, dir, start: None });
    }

    fn push(&mut self, p: PageId) {
        let (old, old_screen) = self.top();
        self.stack.push((p, first_screen(p, &self.cx)));
        self.slide(old, old_screen, 1.0);
    }

    fn pop(&mut self) -> bool {
        if self.stack.len() <= 1 {
            return false;
        }
        let (old, old_screen) = self.top();
        self.stack.pop();
        self.slide(old, old_screen, -1.0);
        true
    }

    fn turn(&mut self, by: isize) {
        let last = self.page(self.current()).screens.len() - 1;
        let Some(top) = self.stack.last_mut() else { return };
        let (old, old_screen) = *top;
        top.1 = old_screen.saturating_add_signed(by).min(last);
        if top.1 != old_screen {
            self.slide(old, old_screen, by.signum() as f32);
        }
    }

    fn item_at(&self, id: u32) -> Option<Item> {
        let n = id.checked_sub(ID_ROW)?;
        self.page(self.current()).sections.get((n / ROWS) as usize)?.items.get((n % ROWS) as usize).cloned()
    }

    fn knob(&self, it: &Item, on: bool) -> f32 {
        match self.knobs.iter().find(|k| k.0 == it.id) {
            Some((_, from, to, start)) if ms(start) < KNOB_MS => from + (to - from) * ease(Ease::Spring, ms(start) / KNOB_MS),
            _ => if on { 1.0 } else { 0.0 },
        }
    }

    fn draw_row(&self, k: &mut Kit, it: &Item, r: R, hid: Option<u32>) {
        let hid = hid.filter(|_| it.kind != Kind::Disabled);
        if hid.is_some_and(|id| k.is_pressed(id)) {
            k.fill_rgb(r, 0.0, RAISED);
        }
        let cy = (r.top + r.bottom) / 2.0;
        let mut lx = r.left + 12.0;
        let tile = rect(r.left + 12.0, cy - 11.0, 22.0, 22.0);
        match &it.glyph {
            Glyph::None => {}
            Glyph::Group(icon, color) => {
                k.fill_rgb(tile, 5.5, *color);
                k.line_icon(icon.data(), tile.left + 4.5, tile.top + 4.5, 13.0, 0xFFFFFF, 1.5);
            }
            Glyph::Line(icon) => {
                k.fill_rgb(tile, 5.5, LIFTED);
                k.line_icon(icon.data(), tile.left + 4.5, tile.top + 4.5, 13.0, PALE, 1.4);
            }
            Glyph::Provider(id) => k.provider_tile(*id, tile.left, tile.top, 22.0, 5.5),
            Glyph::Swatch(c) => k.swatch(tile, 5.5, *c, 0x55FFFFFF),
        }
        if it.glyph != Glyph::None {
            lx = r.left + 44.0;
        }
        let right = r.right - 11.0;
        let mut acc_left = right;
        match &it.kind {
            Kind::Switch(on) => {
                let x = right - 38.0;
                k.switch(x, cy - 11.5, self.knob(it, *on));
                acc_left = x - 8.0;
            }
            Kind::Check(on) => {
                if *on {
                    k.glyph('\u{E73E}', 11.5, BLUE, rect(right - 16.0, cy - 8.0, 16.0, 16.0));
                }
                acc_left = right - 22.0;
            }
            Kind::Drill => {
                k.glyph('\u{E76C}', 9.0, 0x5A5A5F, rect(right - 10.0, cy - 6.0, 10.0, 12.0));
                acc_left = right - 16.0;
            }
            _ => {}
        }
        if !it.value.is_empty() {
            let room = (acc_left - lx - k.measure(&it.label, 12.5, REGULAR) - 12.0).max(36.0);
            let vw = k.measure(&it.value, 12.5, REGULAR).min(170.0).min(room);
            k.text(&it.value, 12.5, REGULAR, it.value_color, rect(acc_left - vw, r.top, vw + 1.0, ROW_H), 1);
            acc_left -= vw + 8.0;
        }
        let color = match it.kind {
            _ if it.danger => RED,
            Kind::Disabled => GREY,
            _ => WHITE,
        };
        k.text(&it.label, 12.5, REGULAR, color, rect(lx, r.top, (acc_left - lx).max(10.0), ROW_H), 0);
        if let Some(id) = hid {
            k.hit(r, id);
        }
    }

    fn draw_tiles(&self, k: &mut Kit, y: f32, interactive: bool) {
        for (i, (f, from, to, icon)) in TILES.iter().enumerate() {
            let on = menu::flag(&self.cx, *f);
            let (col, row) = ((i % 2) as f32, (i / 2) as f32);
            let r = rect(12.0 + col * 137.0 + 3.0, y + row * 46.0 + 3.0, 131.0, 40.0);
            let id = ID_TILE + i as u32;
            let pressed = interactive && k.is_pressed(id);
            k.fill_rgb(r, 12.0, if pressed { LIFTED } else if on { RAISED } else { CARD });
            let (ccx, ccy) = (r.left + 7.0 + 12.0, r.top + 20.0);
            let circle = rect(ccx - 12.0, ccy - 12.0, 24.0, 24.0);
            if on {
                k.fade(circle, 12.0, &[(0.0, 0xFF00_0000 | from), (1.0, 0xFF00_0000 | to)]);
            } else {
                k.fill_rgb(circle, 12.0, LIFTED);
            }
            k.fill_icon(icon, ccx - 6.5, ccy - 6.5, 13.0, 24.0, if on { 0xFFFFFF } else { GREY });
            let lx = r.left + 7.0 + 24.0 + 7.0;
            k.text(&menu::label_of(*f), 12.0, REGULAR, if on { WHITE } else { GREY }, rect(lx, r.top, r.right - lx - 6.0, 40.0), 0);
            if interactive {
                k.hit(r, id);
            }
        }
    }

    fn draw_page(&self, k: &mut Kit, p: PageId, screen: usize, interactive: bool) {
        k.fill_rgb(rect(0.0, PAGE_TOP - 2.0, W, PAGE_BOTTOM - PAGE_TOP + 4.0), 0.0, 0x141416);
        let built = self.page(p);
        let Built { sections, screens: all } = &*built;
        let mut y = PAGE_TOP;
        let screen = screen.min(all.len() - 1);
        if p == PageId::Root && screen == 0 {
            self.draw_tiles(k, y + 4.0, interactive);
            y += ROOT_TOP;
        }
        for (si, rows) in &all[screen] {
            let s = &sections[*si];
            if !s.header.is_empty() {
                k.text(&s.header.to_uppercase(), 10.5, REGULAR, GREY, rect(ROW_X + 12.0, y, ROW_W, 14.0), 0);
                y += 19.0;
            }
            let n = rows.len() as f32;
            let block = rect(ROW_X, y, ROW_W, n * ROW_H + (n - 1.0).max(0.0) * SEP);
            k.fill_rgb(block, 10.0, CARD);
            k.push_clip(block, 10.0);
            for (line, ii) in rows.clone().enumerate() {
                let ry = y + line as f32 * (ROW_H + SEP);
                if line > 0 {
                    k.fill_rgb(rect(ROW_X + 44.0, ry - SEP, ROW_W - 44.0, SEP), 0.0, 0x38383A);
                }
                let hid = interactive.then_some(ID_ROW + *si as u32 * ROWS + ii as u32);
                self.draw_row(k, &s.items[ii], rect(ROW_X, ry, ROW_W, ROW_H), hid);
            }
            k.pop_clip();
            y = block.bottom + GAP;
        }
        if all.len() > 1 {
            self.draw_pager(k, screen, all.len(), interactive);
        }
    }

    fn draw_pager(&self, k: &mut Kit, screen: usize, n: usize, interactive: bool) {
        let y = PAGE_BOTTOM - PAGER_H + 4.0;
        let mid = W / 2.0;
        k.text(&format!("{} / {n}", screen + 1), 12.0, REGULAR, GREY, rect(mid - 36.0, y, 72.0, 26.0), 2);
        let mut arrow = |x: f32, text: &str, on: bool, id: u32| {
            let r = rect(x, y, 40.0, 26.0);
            let hot = on && interactive;
            k.fill_rgb(r, 13.0, if hot && k.is_hover(id) { LIFTED } else { 0x232326 });
            k.text(text, 16.0, SEMIBOLD, if on { BLUE } else { 0x48484A }, rect(x, y - 2.0, 40.0, 26.0), 2);
            if hot {
                k.hit(r, id);
            }
        };
        arrow(mid - 80.0, "\u{2039}", screen > 0, ID_PREV);
        arrow(mid + 40.0, "\u{203A}", screen + 1 < n, ID_NEXT);
        if n > MANY {
            arrow(mid - 126.0, "\u{00AB}", screen > 0, ID_PREV5);
            arrow(mid + 86.0, "\u{00BB}", screen + 1 < n, ID_NEXT5);
        }
    }
}

impl Panel for Sheet {
    fn kind(&self) -> PopupKind {
        PopupKind::Sheet
    }

    fn size(&self) -> (f32, f32) {
        (W, H)
    }

    fn snap_name(&self) -> String {
        format!("sheet-{}", page_name(self.current()))
    }

    fn animating(&self) -> bool {
        self.opened.as_ref().is_some_and(|t| ms(t) < 230.0) || self.nav.as_ref().is_some_and(|n| !n.done()) || !self.knobs.is_empty()
    }

    fn paint(&mut self, k: &mut Kit) {
        if self.nav.as_ref().is_some_and(Nav::done) {
            self.nav = None;
        }
        self.knobs.retain(|k| ms(&k.3) < KNOB_MS + 10.0);
        let long_ago = || Instant::now() - std::time::Duration::from_secs(super::kit::offscreen() as u64);
        let open = ms(self.opened.get_or_insert_with(long_ago));
        k.alpha = ease(Ease::Out, open / 180.0);
        let s = 0.96 + 0.04 * ease(Ease::Out, open / 220.0);
        k.scale = s;
        let ox = W * (1.0 - s) / s;
        k.set_offset(ox, 0.0);

        k.sheet(W, H);

        let base_alpha = k.alpha;
        k.push_clip(rect(3.0, PAGE_TOP - 2.0, W - 6.0, PAGE_BOTTOM - PAGE_TOP + 2.0), 14.0);
        k.hit_clip = Some(rect((3.0 + ox) * s, PAGE_TOP * s, (W - 6.0) * s, (PAGE_BOTTOM - PAGE_TOP) * s));
        let (cur, screen) = self.top();
        match &self.nav {
            Some(n) => {
                let (new_x, old_x) = n.at();
                k.set_offset(ox + old_x, 0.0);
                k.alpha = base_alpha * (1.0 - ease(Ease::Out, n.ms() / 180.0));
                self.draw_page(k, n.old, n.old_screen, false);
                k.alpha = base_alpha;
                k.set_offset(ox + new_x, 0.0);
                self.draw_page(k, cur, screen, true);
            }
            None => self.draw_page(k, cur, screen, true),
        }
        k.alpha = base_alpha;
        k.hit_clip = None;
        k.set_offset(ox, 0.0);
        k.pop_clip();
        if let Some(n) = &mut self.nav {
            n.start.get_or_insert_with(Instant::now);
        }

        if self.stack.len() > 1 {
            let prev = self.stack[self.stack.len() - 2].0;
            let label = format!("\u{2039} {}", menu::title(prev));
            let w = k.measure(&label, 12.5, REGULAR).min(110.0);
            let r = rect(17.0, 12.0, w + 2.0, 22.0);
            let color = if k.is_hover(ID_BACK) { 0x409CFF } else { BLUE };
            k.text(&label, 12.5, REGULAR, color, r, 0);
            k.hit(r, ID_BACK);
            let (title, x) = (menu::title(cur), 23.0 + w);
            let room = if k.measure(&title, 12.5, SEMIBOLD) < W - 2.0 * x { W - 2.0 * x } else { W - x - 40.0 };
            k.text(&title, 12.5, SEMIBOLD, WHITE, rect(x, 12.0, room, 22.0), 2);
        } else {
            k.text(&menu::title(cur), 20.0, BOLD, WHITE, rect(ROW_X + 3.0, 9.0, ROW_W - 40.0, 28.0), 0);
        }
        k.close_button(W - 2.0 - 1.0 - 10.0 - 22.0, 12.0);
    }

    fn click(&mut self, id: u32) -> Vec<Cmd> {
        match id {
            ID_BACK => {
                self.pop();
                return self.hover(None);
            }
            ID_PREV => self.turn(-1),
            ID_NEXT => self.turn(1),
            ID_PREV5 => self.turn(-5),
            ID_NEXT5 => self.turn(5),
            _ => {}
        }
        if let Some(tile) = id.checked_sub(ID_TILE).and_then(|i| TILES.get(i as usize)) {
            return menu::activate(&Id::Flag(tile.0), &self.cx);
        }
        let Some(it) = self.item_at(id) else { return Vec::new() };
        if let Kind::Switch(on) = it.kind {
            let from = self.knob(&it, on);
            self.knobs.retain(|k| k.0 != it.id);
            self.knobs.push((it.id.clone(), from, if on { 0.0 } else { 1.0 }, Instant::now()));
        }
        let mut out = Vec::new();
        for c in menu::activate(&it.id, &self.cx) {
            match c {
                Cmd::Push(p) => self.push(p),
                Cmd::Quit | Cmd::Hidden(true) => out.extend([Cmd::Close(PopupKind::Sheet), c]),
                other => out.push(other),
            }
        }
        if matches!(it.id, Id::Bg(_)) {
            self.previewing = false;
        }
        out
    }

    fn hover(&mut self, id: Option<u32>) -> Vec<Cmd> {
        let bg = id.and_then(|i| self.item_at(i)).and_then(|it| if let Id::Bg(c) = it.id { Some(c) } else { None });
        match bg {
            Some(c) if self.current() == PageId::Background => {
                self.previewing = true;
                vec![Cmd::Preview(Some(c))]
            }
            _ if self.previewing => {
                self.previewing = false;
                vec![Cmd::Preview(None)]
            }
            _ => Vec::new(),
        }
    }

    fn key(&mut self, vk: u32) -> Vec<Cmd> {
        match vk {
            VK_LEFT => self.turn(-1),
            VK_RIGHT => self.turn(1),
            VK_ESC if self.pop() => return self.hover(None),
            VK_ESC => return self.close(),
            _ => {}
        }
        Vec::new()
    }

    fn sync(&mut self, cx: &Ctx) {
        self.cx = cx.clone();
        self.built.get_mut().clear();
        let last = self.page(self.current()).screens.len() - 1;
        if let Some(top) = self.stack.last_mut() {
            top.1 = top.1.min(last);
        }
    }

    fn close_on_deactivate(&self) -> bool {
        !self.takes_files()
    }

    fn takes_files(&self) -> bool {
        matches!(self.current(), PageId::Sounds | PageId::SoundFor(_))
    }

    fn closing(&mut self) -> Vec<Cmd> {
        if self.previewing { vec![Cmd::Preview(None)] } else { Vec::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::settings::Settings;

    #[test]
    fn opens_on_a_named_page_with_its_parent() {
        let cx = Ctx::for_tests(Settings::default());
        let s = Sheet::new(cx.clone(), Some("jelly"));
        assert_eq!(s.stack.iter().map(|x| x.0).collect::<Vec<_>>(), vec![PageId::Root, PageId::Island, PageId::Jelly]);
        for (page, name) in [
            (PageId::Root, "root"),
            (PageId::MailMembers, "mail-members"),
            (PageId::Platform(jayos_core::model::ProviderId::Claude), "platform"),
            (PageId::HotkeyFor(true), "hotkey"),
            (PageId::SoundFor(true), "sound-done"),
            (PageId::Look, "look"),
            (PageId::LookFullscreen, "look-fullscreen"),
        ] {
            assert_eq!(page_name(page), name);
        }
        let s = Sheet::new(cx, Some("nonsense"));
        assert_eq!(s.stack.len(), 1);
    }

    #[test]
    fn every_screen_fits_and_shows_every_row_once() {
        let mut cx = Ctx::for_tests(Settings::default());
        cx.sounds.user = (0..70).map(|i| format!("s{i}.wav")).collect();
        for p in menu::all_pages(&cx) {
            let sections = menu::page(p, &cx);
            let all = built(p, &cx).screens;
            let mut seen = Vec::new();
            for (i, scr) in all.iter().enumerate() {
                let top = if p == PageId::Root && i == 0 { ROOT_TOP } else { 0.0 };
                let h: f32 = top + scr.iter().map(|(s, r)| block_h(&sections[*s], r.len()) + GAP).sum::<f32>() - GAP;
                let room = PAGE_BOTTOM - PAGE_TOP - if all.len() > 1 { PAGER_H } else { 0.0 };
                assert!(h <= room && !scr.is_empty(), "{p:?} screen {i}: {h}");
                seen.extend(scr.iter().flat_map(|(s, r)| r.clone().map(|n| (*s, n))));
            }
            let rows: Vec<_> = sections.iter().enumerate().flat_map(|(s, x)| (0..x.items.len()).map(move |n| (s, n))).collect();
            assert_eq!(seen, rows, "{p:?}");
        }
        assert_eq!(built(PageId::Root, &cx).screens.len(), 1, "the first page is one screen");
    }

    #[test]
    fn a_quick_turn_goes_on_from_where_the_page_is() {
        let mut s = Sheet::new(Ctx::for_tests(Settings::default()), None);
        s.push(PageId::Account);
        assert_eq!(s.nav.as_ref().unwrap().at(), (300.0, 0.0), "waits for its first frame");
        for dir in [1.0, -1.0] {
            s.nav.as_mut().unwrap().start = Some(Instant::now() - std::time::Duration::from_millis(90));
            let x = s.nav.as_ref().unwrap().at().0;
            assert!(x.abs() > 20.0, "still moving: {x}");
            s.slide(PageId::Account, 0, dir);
            let (new, old) = s.nav.as_ref().unwrap().at();
            assert!((old - x).abs() < 3.0, "{x} -> {old}");
            assert!(new.abs() <= SLIDE && (new - old) * dir > 0.0, "in reach, on the right side: {old}, {new}");
        }
    }

    #[test]
    fn leaving_the_background_page_ends_the_preview() {
        for back in [|s: &mut Sheet| s.key(VK_ESC), |s: &mut Sheet| s.click(ID_BACK)] {
            let mut s = Sheet::new(Ctx::for_tests(Settings::default()), Some("background"));
            let swatch = (ID_ROW..ID_ROW + 9).find(|id| matches!(s.item_at(*id), Some(Item { id: Id::Bg(_), .. })));
            assert!(matches!(s.hover(swatch)[..], [Cmd::Preview(Some(_))]));
            assert!(matches!(back(&mut s)[..], [Cmd::Preview(None)]), "the mouse does not move, so no other hover comes");
            assert!(s.closing().is_empty());
        }
    }

    #[test]
    fn long_lists_turn_like_pages_and_open_at_the_choice() {
        let mut cx = Ctx::for_tests(Settings::default());
        cx.sounds.user = (0..70).map(|i| format!("s{i}.wav")).collect();
        let p = PageId::SoundFor(true);
        let n = built(p, &cx).screens.len();
        assert!(n > 3);
        let mut s = Sheet::new(cx.clone(), Some("sound-done"));
        assert_eq!(s.stack.last(), Some(&(p, 0)));
        s.wheel(-120);
        s.key(VK_LEFT);
        assert_eq!(s.stack.last(), Some(&(p, 0)), "the wheel does nothing");
        s.key(VK_RIGHT);
        assert_eq!(s.stack.last(), Some(&(p, 1)));
        s.click(ID_NEXT5);
        s.click(ID_NEXT5);
        assert_eq!(s.stack.last(), Some(&(p, n - 1)));
        cx.settings.sound_done = "user:s69.wav".into();
        assert!(first_screen(p, &cx) >= n - 2);
        cx.sounds.user.truncate(20);
        s.sync(&cx);
        assert_eq!(s.stack.last(), Some(&(p, built(p, &cx).screens.len() - 1)));
    }
}
