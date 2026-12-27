use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use super::super::motion::{self, F};
use super::super::{App, CX, ui_trace};
use super::place::canvas_px;
use super::rules::{self, State};
use crate::ui::kit::{offscreen, window};
use crate::ui::look::hides_from_capture;

pub const FRAME_MS: u32 = 15;
const BACK_FOR: Duration = Duration::from_secs(8);

type Room = (f32, f32);

fn room(w: f32, h: f32, sh: f32) -> Room {
    (w / 2.0 + sh + 2.0, h + 2.0)
}

fn room_to_grow(w: f32, h: f32, sh: f32) -> Room {
    room(w * 1.12 + 8.0, h * 1.1 + 8.0, sh)
}

fn larger(a: Room, b: Room) -> Room {
    (a.0.max(b.0), a.1.max(b.1))
}

fn window_px((half, bottom): Room, scale: f32) -> (i32, i32, i32) {
    let (cw, ch) = canvas_px(scale);
    let left = ((CX * scale - half * scale).floor() as i32).clamp(0, cw - 1);
    let right = ((CX * scale + half * scale).ceil() as i32).clamp(1, cw);
    (left, right - left, ((bottom * scale).ceil() as i32).clamp(1, ch))
}

type Px = (i32, i32, i32, i32);

fn outline(at: Px) -> Option<HWND> {
    let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let h = window(w!("JayOSOutline"), Some(plain), ex, w!("JayOS"), WS_POPUP, at)?;
    unsafe {
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 1, LWA_ALPHA);
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
    }
    Some(h)
}

extern "system" fn plain(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

#[derive(Default)]
pub struct Win {
    outline: Option<(HWND, Px)>,
    pub shown: bool,
    pub fs_hidden: bool,
    pub user_hidden: bool,
    hold: Option<Room>,
    moved: bool,
}

impl Win {
    fn wanted(&self, card_out: bool) -> bool {
        !self.fs_hidden && (!self.user_hidden || card_out)
    }
}

impl App {
    pub(super) fn flush_window(&mut self) {
        if std::mem::take(&mut self.shell.win.moved) {
            self.set_window_pos(None, SWP_NOZORDER | SWP_NOCOPYBITS | SWP_NOREDRAW);
        }
    }

    pub(super) fn outline_open_panel(&mut self) {
        let open = matches!(self.state, State::Expanded | State::Card) && self.motion.is_none() && self.shell.win.shown && !hides_from_capture() && !offscreen();
        let at = open.then(|| {
            let ((w, h), (x, y), s) = (self.size(), self.canvas_origin(), self.scale);
            (x + ((CX - w / 2.0) * s).round() as i32, y, (w * s).round() as i32, (h * s).round() as i32)
        });
        let now = &mut self.shell.win.outline;
        if now.map(|o| o.1) == at {
            return;
        }
        *now = match (*now, at) {
            (Some((h, _)), Some(at)) => {
                let _ = unsafe { SetWindowPos(h, Some(HWND_TOPMOST), at.0, at.1, at.2, at.3, SWP_NOACTIVATE) };
                Some((h, at))
            }
            (old, at) => {
                if let Some((h, _)) = old {
                    let _ = unsafe { DestroyWindow(h) };
                }
                at.and_then(|at| Some((outline(at)?, at)))
            }
        };
    }

    fn set_window_pos(&self, after: Option<HWND>, flags: SET_WINDOW_POS_FLAGS) {
        let (x, y, w, h) = self.win_rect;
        unsafe {
            let _ = SetWindowPos(self.hwnd, after, x, y, w, h, SWP_NOACTIVATE | flags);
        }
    }

    pub(in crate::ui) fn look_refresh_hidden(&mut self) {
        let hidden = self.look_hidden();
        if self.shell.win.fs_hidden == hidden {
            return;
        }
        ui_trace(&format!("full-screen hide {hidden} state={:?}", self.state));
        self.shell.win.fs_hidden = hidden;
        if !hidden {
            self.back_in_view();
        }
        self.frame();
    }

    fn back_in_view(&mut self) {
        self.sync_requests();
        let now = Instant::now();
        let Some(id) = self.card.as_ref().filter(|c| !c.waits).map(|c| c.id) else { return };
        if self.backend.state().requests.iter().any(|r| r.id == id && crate::desk::stale(r, now)) {
            self.backend.act(crate::state::Action::Dismiss { id });
            self.close_card("missed in full screen");
        } else if let Some(c) = &mut self.card {
            c.close_at = c.close_at.map(|at| at.max(now + BACK_FOR));
        }
    }

    pub(in crate::ui) fn set_hidden(&mut self, hidden: bool) {
        if self.shell.win.user_hidden == hidden {
            return;
        }
        ui_trace(&format!("user hide {hidden}"));
        self.shell.win.user_hidden = hidden;
        self.frame();
    }

    pub(super) fn make_room(&mut self, w: f32, h: f32, sh: f32) {
        self.hold_room(room_to_grow(w, h, sh));
    }

    fn hold_room(&mut self, more: Room) -> Room {
        let room = larger(self.shell.win.hold.unwrap_or_default(), larger(self.room_now(), more));
        self.shell.win.hold = Some(room);
        room
    }

    pub(in crate::ui) fn size(&self) -> (f32, f32) {
        (self.nv[F::W].max(1.0), self.nv[F::H].max(1.0))
    }

    pub(in crate::ui) fn squash(&self) -> f32 {
        self.motion.as_ref().map_or(0.0, |e| e.squash_s)
    }

    fn room_now(&self) -> Room {
        let nv = &self.nv;
        let (w, h) = motion::squashed(self.size(), self.squash());
        let (sh, _) = motion::dock_shape(nv[F::Sh].max(0.0), nv[F::Dock].clamp(0.0, 1.0));
        room(w, h, sh)
    }

    pub(super) fn apply(&mut self) -> bool {
        let room = if self.motion.is_some() {
            self.hold_room(Room::default())
        } else {
            self.shell.win.hold = None;
            self.room_now()
        };
        let (left, w, h) = window_px(room, self.scale);
        let (x, y) = self.canvas_origin();
        let rect = (x + left, y, w, h);
        let want = self.shell.win.wanted(self.card.is_some());
        let turned = want != self.shell.win.shown;
        if rect == self.win_rect && !turned {
            return want;
        }
        self.win_rect = rect;
        self.shell.win.moved = !turned;
        let _ = self.gfx.set_offset(left as f32, 0.0);
        if turned {
            let win = &mut self.shell.win;
            win.shown = want;
            ui_trace(&format!("{} window state={:?} fs_hidden={} user_hidden={} card={}", if want { "show" } else { "hide" }, self.state, win.fs_hidden, win.user_hidden, self.card.is_some()));
            self.set_window_pos(Some(HWND_TOPMOST), if want { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW });
            if want {
                self.poll_every(rules::POLL_MS);
            }
        }
        want
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_symmetric_around_the_centre_line() {
        for scale in [0.9, 1.0, 1.125, 1.5] {
            for w in [132.0, 200.0, 347.0, 680.0] {
                let (left, width, _) = window_px(room(w, 40.0, 10.0), scale);
                let mid = CX * scale;
                assert!((mid - left as f32 - ((left + width) as f32 - mid)).abs() <= 2.0, "w={w} scale={scale}");
                assert!(left >= 0 && left + width <= canvas_px(scale).0);
                assert!(width as f32 >= (w + 2.0 * 10.0) * scale, "covers the silhouette and its shoulders");
            }
        }
    }

    #[test]
    fn a_motion_keeps_the_window_still_for_every_frame() {
        let scale = 1.125;
        let wide = room(680.0, 300.0, 10.0);
        let first = larger(wide, room_to_grow(200.0, 32.0, 7.0));
        assert_eq!(first, wide, "the narrow end never moves the window inwards");
        assert_eq!(larger(room(150.0, 32.0, 7.0), wide), wide, "in either order");
        for step in 0..30 {
            let k = step as f32 / 29.0;
            let need = room(680.0 + (200.0 - 680.0) * k, 300.0 + (32.0 - 300.0) * k, 10.0);
            assert_eq!(window_px(larger(first, need), scale), window_px(first, scale), "frame {step}");
        }
        assert!(window_px(room_to_grow(200.0, 32.0, 7.0), 1.0).1 as f32 > 200.0 * 1.12, "room for the bounce");
    }

    #[test]
    fn visibility_rules() {
        for (fs_hidden, user_hidden, card_out, shown) in [(false, false, false, true), (true, false, false, false), (false, true, false, false), (false, true, true, true), (true, true, true, false)] {
            assert_eq!(Win { fs_hidden, user_hidden, ..Default::default() }.wanted(card_out), shown, "{fs_hidden} {user_hidden} {card_out}");
        }
    }
}
