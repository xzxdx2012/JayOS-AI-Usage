pub mod input;
pub mod place;
pub mod rules;
pub mod window;

use std::time::Instant;

use super::draw::{self, Res};
use super::motion::{self, Ease, Engine, F, Spec};
use super::request::RequestCard;
use super::{App, CANVAS_H, TIMER_ANIM, TIMER_HOLD, TIMER_REMIND, ui_trace};
pub use rules::{Ev, State};
use window::FRAME_MS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Force {
    None,
    Edge,
    Notch,
    Expanded,
    Floating,
    Request,
}

impl Force {
    pub fn from_env() -> Force {
        match std::env::var("JAYOS_FORCE").unwrap_or_default().as_str() {
            "edge" | "collapsed" => Force::Edge,
            "notch" => Force::Notch,
            "expanded" => Force::Expanded,
            "floating" => Force::Floating,
            "request" => Force::Request,
            _ => Force::None,
        }
    }
}

type Timing = (f32, f32, Ease);

#[derive(Default)]
pub struct Shell {
    pub timers: rules::Timers,
    pub win: window::Win,
    pub press: input::PressKind,
    pub drag: Option<input::Drag>,
    pub revive_at: Option<Instant>,
    pub half_built: bool,
    pub calm_until: Option<Instant>,
}

const REVIVE_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
const CALM: std::time::Duration = std::time::Duration::from_secs(3);
const HOMEWARD: [Spec; 3] = [(F::WinX, 0.0, 0.0, 0.9, Ease::Spring), (F::WinY, 0.0, 0.0, 0.78, Ease::Spring), (F::Dock, 1.0, 0.5, 0.95, Ease::InOut)];

impl App {
    pub(super) fn preset(&self) -> (f32, f32, f32, f32) {
        match self.state {
            State::Edge | State::EdgeReturn => draw::EDGE,
            State::Notch | State::Collapsing | State::Hold => (self.notch_w, draw::NOTCH_H, draw::NOTCH_RB, draw::NOTCH_SH),
            State::Expanding | State::Expanded => (draw::panel_w(&self.view), draw::panel_height(&self.view).min(CANVAS_H - 20.0), draw::PANEL_RB, draw::PANEL_SH),
            State::Card => {
                let h = self.card.as_ref().map_or(120.0, |c| draw::request_height(&self.gfx, &c.ui));
                (draw::CARD_W, h.min(CANVAS_H - 20.0), draw::CARD_RB, draw::CARD_SH)
            }
        }
    }

    pub(super) fn change(&mut self, ev: Ev, cause: &str) {
        let from = self.state;
        let Some(to) = rules::transition(from, ev) else {
            if matches!(ev, Ev::Click | Ev::Open) {
                ui_trace(&format!("{from:?}: {ev:?} ignored ({cause})"));
            }
            return;
        };
        if !matches!(ev, Ev::MotionEnd { .. }) {
            ui_trace(&format!("{from:?} -> {to:?} on {ev:?}: {cause}"));
        }
        self.state = to;
        let t = &mut self.shell.timers;
        (t.dwell, t.leave) = (0.0, 0.0);
        match (to, ev) {
            (State::Notch, Ev::ShowNotch) => self.motion_notch(),
            (State::EdgeReturn, Ev::NotchLeave) => self.motion_edge(),
            (State::EdgeReturn, Ev::Fold | Ev::HoldEnd { .. }) => {
                t.armed = false;
                self.motion_edge();
            }
            (State::Expanding, _) => {
                t.grace = 0.0;
                self.disarm_timer(TIMER_HOLD);
                self.motion_expand();
            }
            (State::Collapsing, _) => self.motion_collapse(),
            (State::Hold, _) => self.arm_timer(TIMER_HOLD, rules::HOLD_MS),
            (State::Expanded, Ev::MotionEnd { .. }) => {
                t.seen = true;
                self.nv[F::NotchDy] = -3.0;
                if self.force == Force::Floating && self.nv[F::WinY] == 0.0 {
                    self.nv[F::WinY] = 80.0;
                    self.nv[F::Dock] = 0.0;
                }
                self.sync_spin();
                self.sync_relay();
            }
            (State::Expanded, Ev::DragEnd { docked: true }) => self.motion_redock(),
            _ => {}
        }
    }

    fn settled(&mut self) {
        let pinned = self.pinned();
        self.change(Ev::MotionEnd { pinned }, "motion ended");
    }

    pub(super) fn hold_ended(&mut self) {
        let stay = self.cursor_in_notch() || self.pinned();
        self.change(Ev::HoldEnd { stay }, "hold beat over");
    }

    pub(super) fn shell_retarget(&mut self) {
        if self.motion.is_none() { self.retarget() } else { self.frame() }
    }

    pub(super) fn pinned(&self) -> bool {
        self.settings.pin_button && self.settings.pinned && !self.look_covered()
    }

    pub(super) fn show_if_pinned(&mut self, cause: &str) -> bool {
        let show = self.pinned() && matches!(self.state, State::Edge | State::EdgeReturn | State::Hold);
        if show {
            self.change(Ev::ShowNotch, cause);
        }
        show
    }

    pub fn set_pinned(&mut self, on: bool) {
        self.settings.pinned = on;
        self.settings.save();
        self.assert_topmost(true);
        self.shell.timers.leave = 0.0;
        if !self.show_if_pinned("pinned") {
            self.frame();
        }
    }

    pub fn set_pin_button(&mut self, on: bool) {
        self.settings.pin_button = on;
        self.settings.pinned &= on;
        self.settings.save();
        self.rebuild_view();
        self.shell_retarget();
    }

    fn still(&self, now: Instant) -> bool {
        self.reduce_motion || self.shell.calm_until.is_some_and(|t| now < t)
    }

    fn start_motion(&mut self, dur_ms: f32, specs: &[Spec], additive: bool) {
        let now = Instant::now();
        let still = self.still(now);
        let dur = motion::scaled_ms(dur_ms, self.settings.anim_fast);
        let fresh = self.motion.is_none();
        let e = self.motion.get_or_insert_with(|| Engine::new(now));
        e.start(&mut self.nv, now, dur, specs, additive);
        if still {
            e.finish(&mut self.nv);
            self.motion = None;
            if !additive {
                self.settled();
            }
            if self.motion.is_none() {
                self.catch_up();
            }
            return;
        }
        self.run_anim();
        self.frame();
        if fresh && let Some(e) = &mut self.motion {
            e.restamp(Instant::now());
        }
    }

    fn morph(&mut self, dur_ms: f32, [th, tw, trb, tsh]: [Timing; 4], rest: &[Spec]) {
        let (w, h, rb, sh) = self.preset();
        self.make_room(w, h, sh);
        let shape = [(F::H, h, th), (F::W, w, tw), (F::Rb, rb, trb), (F::Sh, sh, tsh)];
        let specs: Vec<Spec> = shape.into_iter().map(|(f, to, (t0, t1, ease))| (f, to, t0, t1, ease)).chain(rest.iter().copied()).collect();
        self.start_motion(dur_ms, &specs, false);
    }

    fn kick(&mut self, amp: f32, delay_ms: f32) {
        let amp = amp * self.settings.jelly.amount();
        let now = Instant::now();
        if self.still(now) || amp <= 0.001 {
            return;
        }
        self.motion.get_or_insert_with(|| Engine::new(now)).kick(now, amp, delay_ms);
        self.run_anim();
    }

    pub(super) fn run_anim(&self) {
        self.arm_timer(TIMER_ANIM, FRAME_MS);
    }

    fn motion_notch(&mut self) {
        self.morph(
            280.0,
            [(0.0, 0.78, Ease::Spring), (0.12, 1.0, Ease::Bounce), (0.05, 0.9, Ease::Spring), (0.0, 0.8, Ease::Spring)],
            &[
                (F::NotchA, 1.0, 0.52, 1.0, Ease::Fade),
                (F::NotchDy, 0.0, 0.48, 1.0, Ease::Out),
                (F::HeadA, 0.0, 0.0, 0.3, Ease::Fade),
                (F::BodyA, 0.0, 0.0, 0.3, Ease::Fade),
            ],
        );
        self.kick(0.6, 120.0);
    }

    fn motion_edge(&mut self) {
        self.morph(
            280.0,
            [(0.1, 0.86, Ease::Spring), (0.2, 1.0, Ease::Spring), (0.15, 1.0, Ease::Spring), (0.3, 1.0, Ease::Spring)],
            &[
                (F::NotchA, 0.0, 0.0, 0.36, Ease::Fade),
                (F::NotchDy, -3.0, 0.0, 0.4, Ease::Out),
                (F::HeadA, 0.0, 0.0, 0.2, Ease::Fade),
                (F::BodyA, 0.0, 0.0, 0.2, Ease::Fade),
            ],
        );
    }

    fn motion_expand(&mut self) {
        self.shell.press = input::PressKind::None;
        self.morph(
            380.0,
            [(0.0, 0.86, Ease::Bounce), (0.1, 1.0, Ease::Bounce), (0.0, 0.8, Ease::Spring), (0.0, 0.8, Ease::Spring)],
            &[
                (F::NotchA, 0.0, 0.0, 0.26, Ease::Fade),
                (F::NotchDy, 3.0, 0.0, 0.26, Ease::Out),
                (F::HeadA, 1.0, 0.28, 0.6, Ease::Fade),
                (F::BodyA, 1.0, 0.42, 0.9, Ease::Fade),
                (F::BodyDy, 0.0, 0.32, 1.0, Ease::Out),
            ],
        );
        self.kick(1.0, 190.0);
    }

    fn motion_collapse(&mut self) {
        self.spin = None;
        self.end_drag();
        let (dur, travel) = if self.away() { (500.0, &HOMEWARD[..]) } else { (330.0, &[][..]) };
        let fades = [
            (F::BodyA, 0.0, 0.0, 0.22, Ease::Fade),
            (F::HeadA, 0.0, 0.04, 0.28, Ease::Fade),
            (F::BodyDy, -8.0, 0.0, 0.32, Ease::Out),
            (F::NotchA, 1.0, 0.7, 1.0, Ease::Fade),
            (F::NotchDy, 0.0, 0.66, 1.0, Ease::Out),
        ];
        self.morph(
            dur,
            [(0.06, 1.0, Ease::Spring), (0.14, 1.0, Ease::Spring), (0.1, 0.9, Ease::Spring), (0.1, 0.9, Ease::Spring)],
            &[&fades, travel].concat(),
        );
        self.kick(0.7, 160.0);
    }

    fn motion_redock(&mut self) {
        self.start_motion(
            260.0,
            &[(F::WinX, 0.0, 0.0, 1.0, Ease::Spring), (F::WinY, 0.0, 0.0, 1.0, Ease::Out), (F::Dock, 1.0, 0.2, 1.0, Ease::InOut)],
            true,
        );
    }

    fn away(&self) -> bool {
        self.nv[F::WinX].abs() > 0.5 || self.nv[F::WinY].abs() > 0.5 || self.nv[F::Dock] < 1.0
    }

    pub(super) fn sync_dock(&mut self) {
        if self.state != State::Expanded || self.motion.as_ref().is_some_and(|e| e.target(F::WinX).or(e.target(F::WinY)).is_some()) {
            return;
        }
        let target = if self.docked() { 1.0 } else { 0.0 };
        let current = self.motion.as_ref().and_then(|e| e.target(F::Dock)).unwrap_or(self.nv[F::Dock]);
        if (current - target).abs() >= 0.01 {
            self.start_motion(220.0, &[(F::Dock, target, 0.0, 1.0, Ease::InOut)], true);
        }
    }

    pub(super) fn off_size(&self) -> bool {
        let (w, h, ..) = self.preset();
        (self.nv[F::W] - w).abs() >= 0.5 || (self.nv[F::H] - h).abs() >= 0.5
    }

    pub(super) fn retarget(&mut self) {
        if self.off_size() {
            self.morph(260.0, [(0.0, 1.0, Ease::Spring); 4], &[]);
        } else {
            self.frame();
        }
    }

    pub(super) fn open_card(&mut self) {
        let st = self.backend.state();
        let Some(front) = crate::desk::next(&st.requests) else { return };
        let queued = st.requests.len() - 1;
        if let Some(c) = &mut self.card
            && c.id == front.id
        {
            c.ui.badge = if queued > 0 { format!("+{queued}") } else { String::new() };
            self.frame();
            return;
        }
        let mut card = RequestCard::build(front, queued);
        if crate::demo::on() && std::env::var("JAYOS_DEMO_REQ").is_ok_and(|r| r == "auto") {
            let ask = card.presses.iter().position(|p| *p == crate::ui::request::Press::AutoAsk);
            ask.and_then(|i| card.press(i));
        }
        let (id, urgent) = (card.id, card.urgent);
        let remind = if card.waits { self.settings.request_remind_secs } else { 0 };
        self.disarm_timer(TIMER_REMIND);
        if remind > 0 {
            self.arm_timer(TIMER_REMIND, remind.saturating_mul(1000));
        }
        let was_card = self.card.replace(card).is_some();
        self.card_since = Instant::now();
        self.hover = None;
        self.end_press("request card");
        self.change(Ev::Request, "request arrived");
        self.end_drag();
        if self.away() {
            self.start_motion(500.0, &HOMEWARD, true);
        }
        if self.desk.first_chime(id) {
            self.notice_sound(urgent);
        }
        if was_card {
            self.nv[F::BodyA] = 0.0;
        }
        self.morph(
            560.0,
            [(0.0, 0.8, Ease::Bounce), (0.05, 0.9, Ease::Bounce), (0.0, 0.7, Ease::Spring), (0.0, 0.7, Ease::Spring)],
            &[(F::NotchA, 0.0, 0.0, 0.2, Ease::Fade), (F::HeadA, 0.0, 0.0, 0.2, Ease::Fade), (F::BodyA, 1.0, 0.45, 0.85, Ease::Fade)],
        );
        self.look_refresh_hidden();
    }

    pub(super) fn close_card(&mut self, cause: &str) {
        self.card = None;
        self.sync_requests();
        self.nv[F::BodyA] = 0.0;
        self.nv[F::HeadA] = 0.0;
        self.nv[F::BodyDy] = -8.0;
        self.hover = None;
        self.disarm_timer(TIMER_REMIND);
        if !self.backend.state().requests.is_empty() {
            self.open_card();
            return;
        }
        let notch = self.pinned() || self.force == Force::Notch || self.cursor_in_notch();
        self.change(Ev::RequestDone { notch }, cause);
        self.morph(
            380.0,
            [(0.1, 1.0, Ease::Spring), (0.15, 1.0, Ease::Spring), (0.1, 1.0, Ease::Spring), (0.1, 1.0, Ease::Spring)],
            &[(F::NotchA, if notch { 1.0 } else { 0.0 }, 0.7, 1.0, Ease::Fade), (F::NotchDy, 0.0, 0.66, 1.0, Ease::Out)],
        );
        self.look_refresh_hidden();
    }

    fn catch_up(&mut self) {
        if matches!(self.state, State::Notch | State::Expanded | State::Card) && self.off_size() {
            self.retarget();
        } else {
            self.idle();
        }
    }

    pub(super) fn idle(&mut self) {
        self.snap_pending = self.snapshot.is_some();
        self.frame();
        if !super::memory::tight() {
            self.gfx.trim();
        }
    }

    pub(super) fn redraw(&mut self) {
        if self.motion.is_none() && self.spin.is_none() {
            self.frame();
        }
    }

    pub(super) fn tick_anim(&mut self) {
        let now = Instant::now();
        let step = self.motion.as_mut().map(|e| e.step(&mut self.nv, now));
        let motion::Step { cut, ended } = step.unwrap_or_default();
        if cut {
            ui_trace("frames are late: motion cut short");
            self.shell.calm_until = Some(now + CALM);
        }
        self.frame();
        if ended {
            self.settled();
        }
        if self.motion.as_ref().is_some_and(|e| !e.alive()) {
            self.motion = None;
        }
        if step.is_some() && self.motion.is_none() {
            self.catch_up();
        }
        if self.motion.is_none() && self.spin.is_none() {
            self.disarm_timer(TIMER_ANIM);
        }
    }

    pub(super) fn frame(&mut self) {
        self.pages_before_frame();
        self.look_follow_cover();
        if self.spin_angle().is_none() {
            self.spin = None;
        }
        let shown = self.apply();
        self.outline_open_panel();
        if !shown {
            return;
        }
        let mut hits = std::mem::take(&mut self.hits);
        #[cfg(feature = "perf")]
        if self.state == State::Expanded {
            super::perf::frames(self.snapshot.as_deref(), "panel", || drop(draw::render(self, &mut Vec::new())));
        }
        let mut drawn = draw::render(self, &mut hits).is_ok();
        if drawn {
            if std::mem::take(&mut self.snap_pending)
                && let Some(dir) = &self.snapshot
            {
                let _ = self.gfx.save_bmp(&dir.join(format!("{}.bmp", self.snap_label())));
            }
            drawn = self.gfx.present().is_ok();
            self.flush_window();
        }
        self.hits = hits;
        if !drawn && self.needs_device() {
            self.device_lost();
        }
    }

    pub(super) fn needs_device(&self) -> bool {
        self.shell.half_built || self.gfx.lost()
    }

    fn device_lost(&mut self) {
        let now = Instant::now();
        if self.shell.revive_at.is_some_and(|t| now < t) {
            return;
        }
        self.shell.revive_at = Some(now + REVIVE_EVERY);
        ui_trace("graphics device lost: building a new one");
        self.shell.half_built = true;
        let (w, h) = place::canvas_px(self.scale);
        if self.gfx.rebuild(self.hwnd, w as u32, h as u32, self.scale * 96.0).is_err() {
            return;
        }
        let Ok(res) = Res::new(&self.gfx, self.res.panel_bg) else { return };
        self.res = res;
        self.sys_load_brand();
        self.pages.forget_device();
        self.shell.half_built = false;
        self.win_rect = (0, 0, 0, 0);
        self.frame();
    }

    fn snap_label(&self) -> &'static str {
        match self.state {
            State::Edge | State::EdgeReturn => "edge",
            State::Notch | State::Hold | State::Collapsing => "notch",
            State::Expanded | State::Expanding if !self.docked() => "floating",
            State::Expanded | State::Expanding => "expanded",
            State::Card => "request",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_groups() {
        assert!(State::Edge.is_edge() && State::EdgeReturn.is_edge() && !State::Notch.is_edge());
        assert!(State::Expanding.is_open() && State::Expanded.is_open() && !State::Collapsing.is_open());
    }
}
