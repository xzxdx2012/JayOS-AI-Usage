use crate::ui::CANVAS_W;
use crate::ui::draw::{EDGE, NOTCH_H};

pub const POLL_MS: u32 = 35;
pub const POLL_FAR_MS: u32 = 140;
pub const POLL_HIDDEN_MS: u32 = 2000;
pub const FAR: f32 = 220.0;
pub const DWELL_MS: f32 = 60.0;
pub const NOTCH_LEAVE_MS: f32 = 220.0;
pub const PANEL_LEAVE_MS: f32 = 100.0;
pub const HOLD_MS: u32 = 140;
pub const POPUP_GRACE_MS: f32 = 700.0;
pub const EDGE_ZONE_Y: f32 = 9.0;
pub const EDGE_ZONE_EXTRA_X: f32 = 56.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Edge,
    EdgeReturn,
    Notch,
    Expanding,
    Expanded,
    Collapsing,
    Hold,
    Card,
}

impl State {
    pub fn is_edge(self) -> bool {
        matches!(self, State::Edge | State::EdgeReturn)
    }
    pub fn is_open(self) -> bool {
        matches!(self, State::Expanding | State::Expanded)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ev {
    ShowNotch,
    Click,
    Open,
    NotchLeave,
    PanelLeave,
    Fold,
    MotionEnd { pinned: bool },
    HoldEnd { stay: bool },
    Request,
    RequestDone { notch: bool },
    DragStart,
    DragEnd { docked: bool },
}

pub fn transition(s: State, e: Ev) -> Option<State> {
    use Ev::*;
    use State::*;
    match (s, e) {
        (Edge | EdgeReturn | Hold, ShowNotch) => Some(Notch),
        (Edge | EdgeReturn | Notch | Hold, Click) => Some(Expanding),
        (Edge | EdgeReturn | Notch | Hold | Collapsing, Open) => Some(Expanding),
        (Notch, NotchLeave | Fold) => Some(EdgeReturn),
        (Expanding | Expanded, PanelLeave | Fold) => Some(Collapsing),
        (Expanding, MotionEnd { .. }) => Some(Expanded),
        (Expanded, DragStart | DragEnd { .. }) => Some(Expanded),
        (Collapsing, MotionEnd { pinned }) => Some(if pinned { Notch } else { Hold }),
        (EdgeReturn, MotionEnd { .. }) => Some(Edge),
        (Hold, HoldEnd { stay }) => Some(if stay { Notch } else { EdgeReturn }),
        (_, Request) => Some(Card),
        (Card, RequestDone { notch }) => Some(if notch { Notch } else { EdgeReturn }),
        _ => None,
    }
}

pub fn poll_interval(still: bool, dx: f32, y: f32) -> u32 {
    let near = dx.abs() <= CANVAS_W / 2.0 && (-FAR..=FAR).contains(&y);
    if still && !near { POLL_FAR_MS } else { POLL_MS }
}

pub const DRAG_START_PX: i32 = 4;
pub const DRAG_MARGIN: f32 = 60.0;

pub fn drag_started(dx_px: i32, dy_px: i32) -> bool {
    dx_px.abs() > DRAG_START_PX || dy_px.abs() > DRAG_START_PX
}

pub fn is_docked(win_y: f32, scale: f32) -> bool {
    (win_y * scale).round() <= 0.0
}

pub fn clamp_drag(x: f32, y: f32, work_w: f32, work_h: f32) -> (f32, f32) {
    let hx = (work_w / 2.0).max(0.0);
    (x.clamp(-hx, hx), y.clamp(-DRAG_MARGIN, (work_h - DRAG_MARGIN).max(0.0)))
}

pub fn in_edge(dx: f32, y: f32) -> bool {
    (-6.0..=EDGE_ZONE_Y).contains(&y) && dx.abs() <= EDGE.0 / 2.0 + EDGE_ZONE_EXTRA_X
}

pub fn in_notch(dx: f32, y: f32, notch_w: f32) -> bool {
    (-6.0..=NOTCH_H + 12.0).contains(&y) && dx.abs() <= notch_w / 2.0 + 14.0
}

pub fn panel_inside(dx: f32, y: f32, w: f32, h: f32) -> bool {
    (-8.0..=h + 12.0).contains(&y) && dx.abs() <= w / 2.0 + 10.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timers {
    pub armed: bool,
    pub dwell: f32,
    pub leave: f32,
    pub grace: f32,
    pub seen: bool,
}

impl Default for Timers {
    fn default() -> Self {
        Timers { armed: true, dwell: 0.0, leave: 0.0, grace: 0.0, seen: false }
    }
}

impl Timers {
    fn left(&mut self, stays: bool, limit: f32) -> bool {
        self.leave = if stays { 0.0 } else { self.leave + POLL_MS as f32 };
        self.leave >= limit
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Poll {
    pub state: State,
    pub dx: f32,
    pub y: f32,
    pub notch_w: f32,
    pub w: f32,
    pub h: f32,
    pub held: bool,
    pub popup_open: bool,
}

pub fn poll_step(t: &mut Timers, p: &Poll) -> Option<Ev> {
    if p.popup_open {
        if p.state == State::Expanded {
            t.grace = POPUP_GRACE_MS;
            t.leave = 0.0;
        }
        return None;
    }
    let edge = in_edge(p.dx, p.y);
    let notch = in_notch(p.dx, p.y, p.notch_w);
    match p.state {
        State::Edge => {
            t.dwell = if edge && t.armed { t.dwell + POLL_MS as f32 } else { 0.0 };
            t.armed |= !edge;
            (t.dwell >= DWELL_MS).then_some(Ev::ShowNotch)
        }
        State::Notch => t.left(notch || p.held, NOTCH_LEAVE_MS).then_some(Ev::NotchLeave),
        State::EdgeReturn => {
            let back = t.armed && (edge || (notch && p.y <= p.h + 4.0));
            t.armed |= !edge && !notch;
            back.then_some(Ev::ShowNotch)
        }
        State::Expanded => {
            let inside = panel_inside(p.dx, p.y, p.w, p.h);
            t.seen |= inside;
            let stays = p.held || inside || !t.seen;
            if !stays && t.grace > 0.0 {
                t.grace -= POLL_MS as f32;
                return None;
            }
            t.left(stays, PANEL_LEAVE_MS).then_some(Ev::PanelLeave)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::Ev::*;
    use super::State::*;
    use super::*;

    const ALL: [State; 8] = [Edge, EdgeReturn, Notch, Expanding, Expanded, Collapsing, Hold, Card];

    #[test]
    fn polling_slows_down_away_from_the_notch() {
        assert_eq!(poll_interval(true, 0.0, 5.0), POLL_MS);
        assert_eq!(poll_interval(true, 0.0, 400.0), POLL_FAR_MS);
        assert_eq!(poll_interval(true, 1120.0, 5.0), POLL_FAR_MS, "the same row, far to the side");
        assert_eq!(poll_interval(true, 0.0, -400.0), POLL_FAR_MS, "a display above");
        assert_eq!(poll_interval(false, 1120.0, 400.0), POLL_MS, "an open panel is always watched closely");
    }

    fn poll(state: State, y: f32) -> Poll {
        Poll { state, dx: 0.0, y, notch_w: 200.0, w: 680.0, h: 300.0, held: false, popup_open: false }
    }

    fn run(t: &mut Timers, p: &Poll, ms: u32) -> Option<Ev> {
        (0..ms.div_ceil(POLL_MS)).find_map(|_| poll_step(t, p))
    }

    #[test]
    fn the_table_is_the_old_state_machine() {
        let (yes, no) = (MotionEnd { pinned: true }, MotionEnd { pinned: false });
        for (from, ev, to) in [
            (Edge, ShowNotch, Some(Notch)),
            (EdgeReturn, ShowNotch, Some(Notch)),
            (Hold, ShowNotch, Some(Notch)),
            (Notch, ShowNotch, None),
            (Collapsing, Open, Some(Expanding)),
            (Expanded, Open, None),
            (Card, Open, None),
            (Notch, NotchLeave, Some(EdgeReturn)),
            (Expanded, NotchLeave, None),
            (Expanded, PanelLeave, Some(Collapsing)),
            (Notch, PanelLeave, None),
            (Expanding, Fold, Some(Collapsing)),
            (Expanded, Fold, Some(Collapsing)),
            (Edge, Fold, None),
            (Expanding, no, Some(Expanded)),
            (Collapsing, no, Some(Hold)),
            (Collapsing, yes, Some(Notch)),
            (EdgeReturn, no, Some(Edge)),
            (Hold, HoldEnd { stay: true }, Some(Notch)),
            (Hold, HoldEnd { stay: false }, Some(EdgeReturn)),
            (Notch, HoldEnd { stay: false }, None),
            (Card, RequestDone { notch: true }, Some(Notch)),
            (Card, RequestDone { notch: false }, Some(EdgeReturn)),
            (Notch, RequestDone { notch: true }, None),
        ] {
            assert_eq!(transition(from, ev), to, "{from:?} {ev:?}");
        }
        for s in ALL {
            let folded = matches!(s, Edge | EdgeReturn | Notch | Hold);
            assert_eq!(transition(s, Click), folded.then_some(Expanding), "a click only opens what is folded: {s:?}");
            assert_eq!(transition(s, Request), Some(Card), "{s:?}");
            for drag in [DragStart, DragEnd { docked: true }, DragEnd { docked: false }] {
                assert_eq!(transition(s, drag), (s == Expanded).then_some(Expanded), "{s:?} {drag:?}");
            }
        }
    }

    #[test]
    fn every_state_has_a_way_out() {
        let events = [ShowNotch, Click, Open, NotchLeave, PanelLeave, Fold, MotionEnd { pinned: false }, HoldEnd { stay: false }, Request, RequestDone { notch: false }];
        for s in ALL {
            assert!(events.iter().any(|e| transition(s, *e).is_some_and(|n| n != s)), "{s:?} is a dead end");
        }
    }

    #[test]
    fn zones_match_the_original() {
        let panel = |dx, y| panel_inside(dx, y, 680.0, 300.0);
        let notch = |dx, y| in_notch(dx, y, 200.0);
        for (zone, inside, outside) in [
            (&panel as &dyn Fn(f32, f32) -> bool, vec![(0.0, 0.0), (0.0, -8.0), (0.0, 312.0), (350.0, 100.0)], vec![(0.0, -8.5), (0.0, 312.5), (-350.5, 100.0)]),
            (&in_edge, vec![(0.0, -6.0), (0.0, 9.0), (122.0, 3.0)], vec![(0.0, -6.5), (0.0, 9.5), (122.5, 3.0)]),
            (&notch, vec![(0.0, 44.0), (114.0, 10.0)], vec![(0.0, 44.5), (114.5, 10.0)]),
        ] {
            assert!(inside.iter().all(|p| zone(p.0, p.1)), "{inside:?}");
            assert!(!outside.iter().any(|p| zone(p.0, p.1)), "{outside:?}");
        }
    }

    #[test]
    fn dwell_60ms_brings_the_notch_out() {
        let mut t = Timers::default();
        let p = poll(Edge, 2.0);
        assert_eq!(poll_step(&mut t, &p), None, "35 ms is not enough");
        assert_eq!(poll_step(&mut t, &p), Some(ShowNotch), "70 ms is");
        let mut t = Timers::default();
        assert_eq!(poll_step(&mut t, &p), None);
        assert_eq!(poll_step(&mut t, &poll(Edge, 200.0)), None);
        assert_eq!(poll_step(&mut t, &p), None, "the dwell restarted");
    }

    #[test]
    fn after_a_fold_the_pointer_must_leave_the_sliver_first() {
        let mut t = Timers { armed: false, ..Default::default() };
        let on = poll(Edge, 2.0);
        assert_eq!(run(&mut t, &on, 500), None, "disarmed: stays folded");
        assert_eq!(poll_step(&mut t, &poll(Edge, 100.0)), None);
        assert!(t.armed);
        assert_eq!(run(&mut t, &on, 200), Some(ShowNotch));
    }

    #[test]
    fn the_notch_folds_220ms_after_the_pointer_leaves() {
        let away = poll(Notch, 300.0);
        let mut t = Timers::default();
        assert_eq!(run(&mut t, &away, 210), None);
        assert_eq!(poll_step(&mut t, &away), Some(NotchLeave), "7 * 35 = 245 ms >= 220");
        for p in [poll(Notch, 10.0), Poll { held: true, ..away }, Poll { popup_open: true, ..away }] {
            let mut t = Timers::default();
            assert_eq!(run(&mut t, &p, 2000), None);
            assert_eq!(t.grace, 0.0);
        }
    }

    #[test]
    fn returning_to_the_sliver_can_be_interrupted() {
        let back = |armed, y, h| poll_step(&mut Timers { armed, ..Default::default() }, &Poll { h, ..poll(EdgeReturn, y) });
        assert_eq!(back(true, 2.0, 300.0), Some(ShowNotch));
        assert_eq!(back(true, 14.0, 20.0), Some(ShowNotch), "over the notch while it is still tall");
        assert_eq!(back(true, 14.0, 5.0), None, "already a sliver");
        assert_eq!(back(false, 2.0, 300.0), None);
    }

    #[test]
    fn the_panel_folds_100ms_after_the_pointer_leaves() {
        let (inside, away) = (poll(Expanded, 100.0), poll(Expanded, 600.0));
        let mut t = Timers::default();
        assert_eq!(run(&mut t, &inside, 1000), None);
        assert_eq!(run(&mut t, &away, 70), None);
        assert_eq!(poll_step(&mut t, &inside), None);
        assert_eq!(run(&mut t, &away, 70), None, "it starts over");
        assert_eq!(poll_step(&mut t, &away), Some(PanelLeave), "3 * 35 = 105 ms");
    }

    #[test]
    fn a_panel_that_shrank_away_from_the_pointer_waits_for_it() {
        let mut t = Timers::default();
        let away = poll(Expanded, 600.0);
        assert_eq!(run(&mut t, &away, 3000), None);
        assert_eq!(poll_step(&mut t, &poll(Expanded, 50.0)), None);
        assert_eq!(run(&mut t, &away, 300), Some(PanelLeave));
    }

    #[test]
    fn a_held_panel_stays() {
        let mut t = Timers { seen: true, ..Default::default() };
        assert_eq!(run(&mut t, &Poll { held: true, ..poll(Expanded, 600.0) }, 5000), None);
        assert_eq!(run(&mut t, &poll(Expanded, 600.0), 300), Some(PanelLeave));
    }

    #[test]
    fn a_popup_holds_the_panel_then_700ms_grace_then_the_normal_rule() {
        let away = poll(Expanded, 600.0);
        let mut t = Timers { seen: true, ..Default::default() };
        assert_eq!(run(&mut t, &Poll { popup_open: true, ..away }, 5000), None, "the panel stays while a popup is open");
        assert_eq!(t.grace, POPUP_GRACE_MS);
        assert_eq!(run(&mut t, &away, 770), None);
        assert_eq!(run(&mut t, &away, 105), Some(PanelLeave));
        let mut t = Timers { grace: POPUP_GRACE_MS, ..Default::default() };
        assert_eq!(run(&mut t, &poll(Expanded, 100.0), 2000), None);
    }

    #[test]
    fn a_drag_starts_only_past_4_px() {
        for (dx, dy, starts) in [(0, 0, false), (4, -4, false), (5, 0, true), (0, -5, true), (-6, 2, true)] {
            assert_eq!(drag_started(dx, dy), starts, "{dx} {dy}");
        }
    }

    #[test]
    fn the_panel_redocks_when_its_top_is_above_the_screen_top() {
        assert!(is_docked(0.0, 1.25));
        assert!(is_docked(-12.0, 1.25));
        assert!(is_docked(0.3, 1.0), "under half a pixel is still against the top");
        assert!(!is_docked(0.8, 1.0));
        assert!(!is_docked(80.0, 1.25));
        assert_eq!(clamp_drag(0.0, -500.0, 1500.0, 800.0), (0.0, -DRAG_MARGIN));
        assert!(is_docked(clamp_drag(0.0, -500.0, 1500.0, 800.0).1, 1.0));
        assert_eq!(clamp_drag(900.0, 900.0, 1500.0, 800.0), (750.0, 800.0 - DRAG_MARGIN));
        assert_eq!(clamp_drag(-20.0, 100.0, 1500.0, 800.0), (-20.0, 100.0));
    }
}
