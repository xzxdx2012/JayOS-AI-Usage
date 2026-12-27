use std::time::Instant;

use windows::Win32::UI::Shell::ShellExecuteW;
use windows::core::{HSTRING, PCWSTR, w};

use crate::ui::draw::{self, HitAction};
use crate::ui::{App, State};
use crate::clipboard;
use crate::dragdrop::{self, DropEvent};
use crate::media::Cmd;
use super::*;

impl App {
    fn switch_page(&mut self, to: Page) {
        let from = self.pages.page;
        if to == from || !nav_keys(&self.settings).contains(&to) {
            return;
        }
        let dot = self.pages.dot_pos();
        self.show_page_now(to);
        if !self.reduce_motion {
            let speed = self.speed();
            let pg = &mut self.pages;
            pg.slide = Some(Slide { from, dir: if to as u8 > from as u8 { 1.0 } else { -1.0 }, anim: Anim::new(SLIDE_MS / speed) });
            pg.dot.0 = dot;
            pg.dot_anim = Some(Anim::new(DOT_MS / speed));
            pg.title = Some(Anim::new(TITLE_MS));
            self.kick_anim();
        }
        self.frame();
    }

    fn show_page_now(&mut self, to: Page) {
        let keys = nav_keys(&self.settings);
        if !keys.contains(&to) {
            return;
        }
        let pg = &mut self.pages;
        pg.page = to;
        pg.slide = None;
        pg.title = None;
        pg.seen = None;
        pg.drag = None;
        pg.rest_dot(index_of(&keys, to));
    }

    fn step_page(&mut self, dir: i32) {
        if self.pages.last_step.is_some_and(|t| t.elapsed() < STEP_DEBOUNCE) {
            return;
        }
        let keys = nav_keys(&self.settings);
        let next = index_of(&keys, self.pages.page).checked_add_signed(dir as isize).and_then(|i| keys.get(i));
        if let Some(page) = next {
            self.pages.last_step = Some(Instant::now());
            self.switch_page(*page);
        }
    }

    pub(in crate::ui) fn pages_wheel(&mut self, delta: i32) -> bool {
        if self.state != State::Expanded {
            return false;
        }
        let half = pager_w(nav_keys(&self.settings).len()) / 2.0;
        let bottom = draw::panel_height(&self.view);
        if self.cursor().is_some_and(|(x, y)| (x - crate::ui::CX).abs() <= half && (bottom - 37.0..=bottom - 7.0).contains(&y)) {
            self.step_page(if delta < 0 { 1 } else { -1 });
            return true;
        }
        if self.pages.page == Page::Shelf {
            let inner = draw::panel_w(&self.view) - 2.0 * draw::GUTTER;
            if self.pages.scroll_shelf(&self.gfx, &self.settings, inner, delta < 0) {
                self.frame();
                return true;
            }
        }
        if self.view.cards.len() <= 1 {
            if let Some(up) = full_notch(&mut self.pages.vacc, delta) {
                self.step_page(-up);
            }
            return true;
        }
        self.pages.page != Page::Ai
    }

    pub(in crate::ui) fn pages_hwheel(&mut self, delta: i32) {
        if self.state != State::Expanded {
            return;
        }
        if let Some(right) = full_notch(&mut self.pages.hacc, delta) {
            self.step_page(right);
        }
    }

    fn pop(&mut self, hit: PageHit, to: f32) {
        let from = self.pages.press_scale(&hit);
        self.pages.press = Some(Press { hit, from, to, anim: Anim::new(if to < 1.0 { 90.0 } else { 320.0 }) });
        self.kick_anim();
    }

    fn unpress(&mut self) {
        let held = self.pages.press.as_ref().filter(|p| p.to < 1.0).map(|p| p.hit.clone());
        if let Some(hit) = held {
            self.pop(hit, 1.0);
        }
    }

    pub(in crate::ui) fn pages_press(&mut self, x: i32, y: i32) -> bool {
        let (cx, cy) = self.to_canvas(x, y);
        let Some(HitAction::Pages(h)) = draw::action_at(&self.hits, cx, cy) else {
            return false;
        };
        self.pages.suppress_click = false;
        match h {
            PageHit::Step(d) => {
                self.pop(h.clone(), 0.86);
                self.pages.last_step = None;
                self.step_page(d);
                self.pages.press_turned = true;
                true
            }
            PageHit::Go(p) => {
                self.switch_page(p);
                self.pages.press_turned = true;
                true
            }
            PageHit::Media(_) | PageHit::ShelfClear => {
                self.pop(h, 0.9);
                false
            }
            PageHit::ShelfOpen(i) => {
                self.pages.drag = Some((i, x, y));
                self.pop(h, 0.95);
                false
            }
            _ => false,
        }
    }

    pub(in crate::ui) fn pages_mouse_move(&mut self, x: i32, y: i32, left_down: bool) {
        if !left_down {
            self.pages.drag = None;
            self.unpress();
            return;
        }
        let Some((i, x0, y0)) = self.pages.drag else {
            return;
        };
        let moved = ((x - x0).abs() as f32).max((y - y0).abs() as f32) / self.scale;
        if moved < 5.0 {
            return;
        }
        self.pages.drag = None;
        self.pop(PageHit::ShelfOpen(i), 1.0);
        let Some(path) = self.shelf_file(i) else {
            return;
        };
        self.pages.suppress_click = true;
        self.pressed = None;
        self.pages.dragging_out = true;
        self.pages.drag_path = Some(path);
    }

    fn shelf_file(&mut self, i: usize) -> Option<PathBuf> {
        let path = self.pages.shelf.files.get(i)?.clone();
        if path.exists() {
            return Some(path);
        }
        self.pages.shelf.drop_gone(&path);
        self.frame();
        None
    }

    pub(in crate::ui) fn pages_release_cleanup(&mut self) {
        self.pages.press_turned = false;
        self.pages.drag = None;
    }

    pub(in crate::ui) fn on_pages_hit(&mut self, h: PageHit) {
        let turned = std::mem::take(&mut self.pages.press_turned);
        self.unpress();
        self.pages.drag = None;
        match h {
            PageHit::Go(p) if !turned => self.switch_page(p),
            PageHit::Step(d) if !turned => self.step_page(d),
            PageHit::Go(_) | PageHit::Step(_) => {}
            PageHit::Media(cmd) => {
                if cmd == Cmd::Toggle
                    && let Some(tr) = &self.pages.track
                {
                    self.pages.track = Some(tr.toggled());
                }
                if let Some(m) = &self.pages.media {
                    m.command(cmd);
                }
                self.frame();
            }
            PageHit::OpenMusic => self.switch_page(Page::Music),
            PageHit::ShelfOpen(i) => {
                if std::mem::take(&mut self.pages.suppress_click) {
                    return;
                }
                if let Some(path) = self.shelf_file(i) {
                    unsafe {
                        ShellExecuteW(Some(self.hwnd), w!("open"), &HSTRING::from(path.as_os_str()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
                    }
                }
            }
            PageHit::ShelfRemove(i) => {
                if let Some(path) = self.pages.shelf.files.get(i).cloned() {
                    self.pages.shelf.remove(&path);
                    self.pages.icons.borrow_mut().remove(&path);
                    self.frame();
                }
            }
            PageHit::ShelfClear => {
                self.pages.shelf.clear();
                self.pages.icons.borrow_mut().clear();
                self.frame();
            }
            PageHit::ClipCopy(i) => {
                if let Some(text) = self.pages.clips.items.get(i).cloned() {
                    if self.pages.demo || clipboard::copy(self.hwnd, &text) {
                        self.pages.clips.copied = Some((text, Instant::now()));
                    }
                    self.arm_timer(TIMER_COPIED, clipboard::COPIED_FOR.as_millis() as u32 + 50);
                    self.frame();
                }
            }
        }
    }

    pub(in crate::ui) fn pages_clipboard(&mut self) {
        if !self.pages.clip_listening {
            return;
        }
        if let Some(text) = clipboard::read_text(self.hwnd)
            && self.pages.clips.push(&text)
            && self.expanded()
            && self.pages.page == Page::Shelf
        {
            self.frame();
        }
    }

    pub(super) fn pages_drop(&mut self, ev: DropEvent) {
        if self.pages.dragging_out || !self.settings.page_shelf {
            return;
        }
        match ev {
            DropEvent::Enter => {
                self.pages.drop_hover = true;
                if self.expanded() {
                    self.switch_page(Page::Shelf);
                    self.frame();
                } else if self.state != State::Card {
                    self.show_page_now(Page::Shelf);
                    self.change(crate::ui::shell::Ev::Open, "drop on the Shelf");
                }
            }
            DropEvent::Leave => {
                self.pages.drop_hover = false;
                self.frame();
            }
            DropEvent::Drop(files) => {
                self.pages.drop_hover = false;
                self.pages.shelf.add(&files);
                self.frame();
            }
        }
    }
}

pub(in crate::ui) fn drag_pending(hwnd: HWND) {
    let Some(path) = crate::ui::with_app(|a| a.pages.drag_path.take()).flatten() else {
        return;
    };
    dragdrop::drag_out(hwnd, &path);
    crate::ui::with_app(|a| a.pages.dragging_out = false);
}

fn full_notch(sum: &mut i32, delta: i32) -> Option<i32> {
    *sum += delta;
    (sum.abs() >= 120).then(|| std::mem::take(sum).signum())
}
