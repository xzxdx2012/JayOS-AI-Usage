use std::time::{Duration, Instant};

use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::super::draw::{self, HitAction};
use super::super::look::cover;
use super::super::motion::F;
use super::super::parts::{SPIN_MS, spin_angle_at};
use super::super::status::Chrome;
use super::super::{App, CX, TIMER_POLL, TIMER_RELAY, ui_trace};
use super::place::cursor_px;
use super::rules::{self, Ev, Poll, State};

const CARD_SETTLES: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PressKind {
    #[default]
    None,
    Notch,
    Strip,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct Drag {
    pub start: (i32, i32),
    pub off: (f32, f32),
    pub moved: bool,
}

fn buttons_down() -> bool {
    unsafe { [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|k| GetAsyncKeyState(k.0 as i32) as u16 & 0x8000 != 0) }
}

impl App {
    fn canvas_at(&self, (x, y): (i32, i32)) -> (f32, f32) {
        let (left, top) = self.canvas_origin();
        ((x - left) as f32 / self.scale, (y - top) as f32 / self.scale)
    }

    pub(in crate::ui) fn cursor(&self) -> Option<(f32, f32)> {
        cursor_px().map(|p| self.canvas_at(p))
    }

    pub(in crate::ui) fn to_canvas(&self, x: i32, y: i32) -> (f32, f32) {
        self.canvas_at((x + self.win_rect.0, y + self.win_rect.1))
    }

    fn screen_px(&self, x: i32, y: i32) -> (i32, i32) {
        cursor_px().unwrap_or((x + self.win_rect.0, y + self.win_rect.1))
    }

    fn pointer(&self, x: i32, y: i32) -> (f32, f32) {
        self.canvas_at(self.screen_px(x, y))
    }

    fn in_notch(&self, (x, y): (f32, f32)) -> bool {
        rules::in_notch(x - CX, y, self.notch_w)
    }

    pub(in crate::ui) fn cursor_in_notch(&self) -> bool {
        self.cursor().is_some_and(|p| self.in_notch(p))
    }

    fn on_header(&self, y: f32) -> bool {
        self.state == State::Expanded && self.docked() && draw::chrome::on_header_strip(y)
    }

    fn hover_at(&mut self, x: f32, y: f32) {
        let h = draw::action_at(&self.hits, x, y);
        if h != self.hover {
            self.hover = h;
            self.redraw();
        }
    }

    pub(super) fn poll_every(&mut self, ms: u32) {
        if self.poll_ms != ms {
            self.poll_ms = ms;
            self.arm_timer(TIMER_POLL, ms);
        }
    }

    pub(in crate::ui) fn poll(&mut self) {
        self.assert_topmost(false);
        if cover::pending() || self.look.capturing {
            self.look_cover_changed();
        }
        if self.force != super::Force::None {
            return;
        }
        if !self.shell.win.shown {
            return self.poll_every(if self.look.capturing { rules::POLL_FAR_MS } else { rules::POLL_HIDDEN_MS });
        }
        let Some((x, y)) = self.cursor() else { return };
        let still = self.state == State::Edge || (self.state == State::Notch && self.pinned());
        self.poll_every(rules::poll_interval(still, x - CX, y));
        if self.shell.press == PressKind::None && self.pressed.is_none() {
            self.hover_at(x, y);
        }
        self.follow_active_monitor();
        let held = match self.state {
            State::Card => return self.poll_card(x, y),
            State::Notch => self.pinned() || self.shell.press == PressKind::Notch || self.look.peeking() || self.insights_holding() || cover::capture_tool_in_front(),
            State::Expanded => !self.docked() || buttons_down() || cover::capture_tool_in_front(),
            _ => false,
        };
        let p = Poll { state: self.state, dx: x - CX, y, notch_w: self.notch_w, w: self.nv[F::W], h: self.nv[F::H], held, popup_open: self.popup_open() };
        if let Some(ev) = rules::poll_step(&mut self.shell.timers, &p) {
            self.change(ev, "pointer");
        }
    }

    fn poll_card(&mut self, x: f32, y: f32) {
        let (w, h, ..) = self.preset();
        let hovered = (x - CX).abs() <= w / 2.0 && (0.0..=h).contains(&y);
        let now = Instant::now();
        let Some(c) = &mut self.card else { return };
        let Some(at) = c.close_at else { return };
        if hovered {
            c.close_at = Some(at.max(now + crate::desk::HOVER_GRACE));
        } else if now >= at {
            let id = c.id;
            self.backend.act(crate::state::Action::Dismiss { id });
            self.close_card("card timed out");
        }
    }

    pub(in crate::ui) fn on_press(&mut self, x: i32, y: i32) {
        let (cx, cy) = self.pointer(x, y);
        unsafe {
            SetCapture(self.hwnd);
        }
        let hit = draw::action_at(&self.hits, cx, cy).filter(|h| !matches!(h, HitAction::Request(_)) || self.card_since.elapsed() >= CARD_SETTLES);
        ui_trace(&format!("press state={:?} at=({cx:.0},{cy:.0}) hit={hit:?}", self.state));
        if let Some(h) = hit {
            if let HitAction::SelectCard(i) = h {
                self.deck_select(i);
                return;
            }
            self.pressed = Some(h);
            self.frame();
            return;
        }
        self.shell.press = match self.state {
            State::Edge | State::EdgeReturn | State::Notch | State::Hold => PressKind::Notch,
            State::Expanded if self.on_header(cy) => PressKind::Strip,
            _ => PressKind::Other,
        };
        if self.state == State::Expanded {
            self.shell.drag = Some(Drag { start: self.screen_px(x, y), off: (self.nv[F::WinX], self.nv[F::WinY]), moved: false });
        }
        self.shell.timers.leave = 0.0;
    }

    pub(in crate::ui) fn on_release(&mut self, x: i32, y: i32) {
        unsafe {
            let _ = ReleaseCapture();
        }
        let (cx, cy) = self.pointer(x, y);
        let pressed = self.pressed.take();
        let kind = std::mem::take(&mut self.shell.press);
        let drag = self.shell.drag.take();
        if let Some(p) = pressed {
            let same = draw::action_at(&self.hits, cx, cy) == Some(p.clone());
            ui_trace(&format!("release on {p:?} same={same} state={:?}", self.state));
            if same {
                self.on_hit(p);
            } else {
                self.pages_release_cleanup();
                self.frame();
            }
            return;
        }
        ui_trace(&format!("release kind={kind:?} state={:?} at=({cx:.0},{cy:.0})", self.state));
        if drag.is_some_and(|d| d.moved) {
            self.drop_panel("drag released");
            return;
        }
        let on_notch = self.in_notch((cx, cy)) || rules::in_edge(cx - CX, cy);
        match kind {
            PressKind::Strip if self.on_header(cy) => self.change(Ev::Fold, "click on the header strip"),
            PressKind::Notch if on_notch => self.change(Ev::Click, "click on the notch"),
            PressKind::None if on_notch && matches!(self.state, State::Notch | State::Edge | State::EdgeReturn | State::Hold) => self.change(Ev::Click, "release on the notch"),
            _ => {}
        }
    }

    pub(in crate::ui) fn end_press(&mut self, why: &str) {
        if self.pressed.is_some() || self.shell.press != PressKind::None || self.shell.drag.is_some() {
            ui_trace(&format!("press dropped ({why})"));
            self.pressed = None;
            self.shell.press = PressKind::None;
            self.shell.drag = None;
            self.pages_release_cleanup();
            self.redraw();
        }
    }

    pub(in crate::ui) fn on_capture_lost(&mut self) {
        let dragged = self.shell.drag.is_some_and(|d| d.moved);
        self.end_press("capture lost");
        if dragged && self.state == State::Expanded {
            self.drop_panel("capture lost mid-drag");
        }
    }

    pub(in crate::ui) fn end_drag(&mut self) {
        if self.shell.drag.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
    }

    fn drag_to(&mut self, x: i32, y: i32) {
        let Some(mut d) = self.shell.drag else { return };
        let (sx, sy) = self.screen_px(x, y);
        let (dx, dy) = (sx - d.start.0, sy - d.start.1);
        if !d.moved {
            if !rules::drag_started(dx, dy) {
                return;
            }
            d.moved = true;
            self.shell.drag = Some(d);
            self.change(Ev::DragStart, "pointer moved more than 4 px");
        }
        let (nx, ny) = self.in_reach(d.off.0 + dx as f32 / self.scale, d.off.1 + dy as f32 / self.scale);
        (self.nv[F::WinX], self.nv[F::WinY]) = (nx, ny);
        self.sync_dock();
        if self.motion.is_some() { self.tick_anim() } else { self.frame() }
    }

    fn drop_panel(&mut self, cause: &str) {
        let docked = self.docked();
        self.change(Ev::DragEnd { docked }, cause);
        if !docked {
            self.sync_dock();
        }
        self.frame();
    }

    pub(in crate::ui) fn on_move(&mut self, x: i32, y: i32) {
        if self.shell.drag.is_some() {
            self.drag_to(x, y);
            return;
        }
        if self.pressed.is_some() {
            return;
        }
        let (cx, cy) = self.pointer(x, y);
        self.hover_at(cx, cy);
    }

    pub(in crate::ui) fn set_cursor(&self) {
        let over = |(x, y)| draw::hit_at(&self.hits, x, y).is_some() || self.on_header(y);
        let hand = match self.state {
            State::Expanded | State::Expanding | State::Card => !self.shell.drag.is_some_and(|d| d.moved) && self.cursor().is_some_and(over),
            _ => true,
        };
        unsafe {
            if let Ok(c) = LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW }) {
                SetCursor(Some(c));
            }
        }
    }

    fn syncing(&self) -> bool {
        self.view.syncing || self.header.chrome == Chrome::Syncing
    }

    pub(in crate::ui) fn start_spin(&mut self) {
        if self.reduce_motion || !self.state.is_open() || self.spin.is_some() {
            return;
        }
        self.spin = Some(Instant::now());
        self.run_anim();
    }

    pub(in crate::ui) fn sync_spin(&mut self) {
        if self.syncing() && self.state == State::Expanded {
            self.start_spin();
        }
    }

    pub(in crate::ui) fn sync_relay(&mut self) {
        let open = self.state == State::Expanded;
        if self.relay.follow(self.view.relay.as_ref(), open, self.reduce_motion || self.snapshot.is_some(), Instant::now()) {
            self.arm_timer(TIMER_RELAY, 16);
        }
    }

    pub(in crate::ui) fn tick_relay(&mut self) {
        let moving = self.state == State::Expanded && self.relay.moving(Instant::now());
        if !moving {
            self.relay.stop();
        }
        self.tick(TIMER_RELAY, moving);
    }

    pub(in crate::ui) fn spin_angle(&self) -> Option<f32> {
        let ms = self.spin?.elapsed().as_secs_f32() * 1000.0;
        (self.state.is_open() && (ms < SPIN_MS || self.syncing())).then(|| spin_angle_at(ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spin_turns_once_per_750_ms() {
        assert_eq!(spin_angle_at(0.0), 0.0);
        assert!((spin_angle_at(375.0) - 180.0).abs() < 0.01);
        assert!(spin_angle_at(100.0) < 30.0, "eases in");
        assert!((spin_angle_at(750.0)).abs() < 0.01);
        assert!((spin_angle_at(1125.0) - 180.0).abs() < 0.01);
    }
}
