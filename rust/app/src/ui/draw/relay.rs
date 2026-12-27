use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use super::*;
use crate::view::Relay;

const LINE: f32 = 58.0;
const WAVE: Duration = Duration::from_millis(1500);
const GLIDE: Duration = Duration::from_millis(650);
const GAP: f32 = 8.0;
const REST: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RelayAt {
    pub ball: f32,
    pub tail: f32,
    pub wave: Option<f32>,
    pub behind: usize,
    pub close_up: f32,
    pub leaving: Option<f32>,
    pub gap: f32,
}

impl RelayAt {
    fn still(ball: f32, behind: usize) -> RelayAt {
        RelayAt { ball, tail: 0.0, wave: None, behind, close_up: 0.0, leaving: None, gap: 1.0 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct RelayMotion {
    route: (String, String),
    from: f32,
    to: f32,
    since: Option<Instant>,
    behind: usize,
    left: Option<Instant>,
    waves: Option<Instant>,
}

impl RelayMotion {
    pub fn follow(&mut self, rl: Option<&Relay>, open: bool, still: bool, now: Instant) -> bool {
        let (route, mut to) = rl.map_or_else(Default::default, |r| ((r.from.clone(), r.to.clone()), r.progress));
        let onward = route == self.route && self.to < 1.0;
        let behind = rl.map_or(0, |r| r.behind);
        let home = onward && to >= 1.0;
        if !onward {
            self.left = None;
        } else if behind < self.behind && !home {
            self.left = Some(now);
        }
        if !home {
            self.behind = behind;
        }
        if onward && to > 0.0 {
            to = to.max(self.to);
        }
        if (to - self.to).abs() > 0.001 || route != self.route {
            self.from = if onward { self.at(now).ball } else { 0.0 };
            self.route = route;
            self.to = to;
            self.since = Some(now);
        }
        let running = self.waves.is_some();
        if still || !open || to <= 0.0 || !self.lively(now) {
            return false;
        }
        self.waves.get_or_insert(now);
        !running
    }

    fn lively(&self, now: Instant) -> bool {
        let age = self.since.max(self.left).map_or(Duration::ZERO, |s| now.saturating_duration_since(s));
        age < if self.to >= 1.0 { GLIDE + WAVE } else { REST }
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.waves.is_some() && self.to > 0.0 && self.lively(now)
    }

    pub fn stop(&mut self) {
        self.waves = None;
    }

    pub fn at(&self, now: Instant) -> RelayAt {
        let home = self.to >= 1.0;
        let Some(start) = self.waves else { return RelayAt::still(self.to, if home { 0 } else { self.behind }) };
        let glide = |s: Option<Instant>| s.map_or(1.0, |s| (now.saturating_duration_since(s).as_secs_f32() / GLIDE.as_secs_f32()).min(1.0));
        let ease = |t: f32| 1.0 - (1.0 - t).powi(3);
        let (t, left) = (glide(self.since), glide(self.left));
        let ball = self.from + (self.to - self.from) * ease(t);
        let run = now.saturating_duration_since(start).as_secs_f32() / WAVE.as_secs_f32();
        RelayAt {
            ball,
            tail: 1.0 - t.min(left),
            wave: Some(run.fract()),
            behind: if home && t >= 1.0 { 0 } else { self.behind },
            close_up: 1.0 - ease(left),
            leaving: (left < 1.0).then_some(left),
            gap: if home { 1.0 - ease(t) } else { 1.0 },
        }
    }
}

pub(super) fn relay_width(p: &Painter, rl: &Relay) -> f32 {
    p.measure(&rl.from, 11.5, SEMIBOLD) + 8.0 + LINE + 10.0 + p.measure(&rl.to, 11.5, SEMIBOLD) + 10.0 + p.measure(&rl.word, 11.5, REGULAR) + 4.0
}

pub(super) fn draw_relay(p: &mut Painter, rl: &Relay, r: D2D_RECT_F, at: RelayAt) {
    let (size, h) = (11.5, r.bottom - r.top);
    let cy = r.top + h / 2.0;
    let mut x = r.left;
    x += p.label(&rl.from, size, SEMIBOLD, 0xF5F5F7, x, r.top, h) + 8.0;
    draw_track(p, x, cy, rl, at);
    x += LINE + 10.0;
    x += p.label(&rl.to, size, SEMIBOLD, 0xF5F5F7, x, r.top, h) + 10.0;
    p.text(&rl.word, size, REGULAR, rl.color, rect(x, r.top, (r.right - x).max(0.0), h), 0);
}

fn draw_track(p: &Painter, x: f32, cy: f32, rl: &Relay, at: RelayAt) {
    let color = rl.color;
    const H: f32 = 3.0;
    let bar = |from: f32, to: f32| rect(from, cy - H / 2.0, (to - from).max(0.0), H);
    p.fill_rgb(bar(x, x + LINE), H / 2.0, 0x3A3A3C);
    if at.ball <= 0.0 {
        return;
    }
    let ball = x + LINE * at.ball;
    p.fill_rr(bar(x, ball), H / 2.0, rgb(color, if at.wave.is_some() { 0.55 } else { 1.0 }));
    if at.tail > 0.0 {
        const TAIL: f32 = 24.0;
        let stops = [(0.0, 0.0), (0.6, 0.28), (1.0, 0.95)].map(|(to, a)| (to, rgb(0xFFFFFF, a * at.tail * p.alpha)));
        if let Some(b) = gradient(p.dc(), &stops, v2(ball - TAIL, cy), v2(ball, cy)) {
            unsafe { p.dc().FillRoundedRectangle(&rr(bar((ball - TAIL).max(x), ball), H / 2.0), &b) };
        }
    }
    if let Some(t) = at.leaving {
        let out = x + LINE * (at.ball + (1.0 - at.ball) * (1.0 - (1.0 - t).powi(3)));
        p.ellipse(out, cy, 4.0, rgb(color, 1.0 - t * t));
    }
    for n in (1..=at.behind).rev() {
        let spot = ball - GAP * at.gap * (n as f32 + at.close_up);
        if spot >= x + 2.6 {
            p.ellipse(spot, cy, 2.6, rgb(color, 1.0));
            p.ellipse(spot, cy, 1.0, rgb(0xFFFFFF, 0.8));
        }
    }
    let ball = ball - GAP * at.close_up;
    if rl.stuck {
        let glow = at.wave.map_or(1.0, |t| 0.55 + 0.45 * (1.0 - t));
        p.fill_rr(rect(ball + 8.0, cy - 5.5, 2.0, 11.0), 1.0, rgb(color, glow));
    }
    if let Some(t) = at.wave {
        p.ellipse(ball, cy, 4.0 + 6.5 * (1.0 - (1.0 - t).powi(3)), rgb(color, 0.6 * (1.0 - t)));
    }
    let push = at.wave.map_or(0.0, |w| (1.0 - w / 0.2).max(0.0));
    p.ellipse(ball, cy, 4.0 + 0.9 * push, rgb(color, 1.0));
    p.ellipse(ball, cy, 1.5 + 0.5 * push, rgb(0xFFFFFF, 0.95));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn letter(to: &str, progress: f32) -> Relay {
        Relay { from: "Claude".into(), to: to.into(), progress, word: String::new(), color: 0, behind: 0, stuck: false }
    }

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn the_ball_glides_on_and_the_line_comes_to_rest() {
        let t0 = Instant::now();
        let mut m = RelayMotion::default();
        assert!(!m.follow(None, true, false, t0), "no letter: nothing moves");
        let first = letter("ChatGPT", 1.0 / 3.0);
        assert!(m.follow(Some(&first), true, false, t0), "starts the timer");
        assert!(!m.follow(Some(&first), true, false, t0 + MS(16)), "once");
        assert!(m.at(t0).ball < 0.01 && (m.at(t0 + GLIDE).ball - 1.0 / 3.0).abs() < 0.01);
        let mid = m.at(t0 + MS(200));
        assert!(mid.ball > 0.05 && mid.ball < 0.33 && mid.tail > 0.0 && m.at(t0 + GLIDE).tail == 0.0);
        let t1 = t0 + MS(3000);
        m.follow(Some(&letter("ChatGPT", 1.0)), true, false, t1);
        assert!((m.at(t1).ball - 1.0 / 3.0).abs() < 0.01, "from where it was");
        assert!(m.moving(t1 + GLIDE) && !m.moving(t1 + GLIDE + WAVE));
        m.stop();
        let t2 = t1 + MS(9000);
        assert!(m.follow(Some(&first), true, false, t2), "the next letter");
        assert!(m.at(t2).ball < 0.01);
        assert!(m.moving(t2 + MS(60_000)) && !m.moving(t2 + REST), "a letter that waits long stops moving");
    }

    #[test]
    fn a_letter_on_its_way_never_rolls_back() {
        let t0 = Instant::now();
        let mut m = RelayMotion::default();
        let mut last = 0.0;
        for (n, progress) in [1.0, 2.0, 1.0, 2.0, 3.0].into_iter().enumerate() {
            let t = t0 + MS(400 * n as u64);
            m.follow(Some(&letter("ChatGPT", progress / 3.0)), true, false, t);
            for ms in (0..400).step_by(16) {
                let ball = m.at(t + MS(ms)).ball;
                assert!(ball >= last - 0.001, "{last} -> {ball}");
                last = ball;
            }
        }
        let t = t0 + MS(5000);
        m.follow(Some(&letter("DeepSeek", 1.0 / 3.0)), true, false, t);
        assert!(m.at(t).ball < 0.01, "another route starts at its beginning");
        m.follow(None, true, false, t + GLIDE);
        assert_eq!(m.at(t + GLIDE + GLIDE).ball, 0.0);
    }

    #[test]
    fn a_jam_moves_up_one_place_when_the_first_letter_arrives() {
        let t0 = Instant::now();
        let mut m = RelayMotion::default();
        let jam = |behind: usize, progress: f32| Relay { behind, ..letter("ChatGPT", progress) };
        m.follow(Some(&jam(3, 2.0 / 3.0)), true, false, t0);
        assert_eq!((m.at(t0 + GLIDE).behind, m.at(t0 + GLIDE).leaving), (3, None));
        let t1 = t0 + MS(3000);
        m.follow(Some(&jam(2, 2.0 / 3.0)), true, false, t1);
        let start = m.at(t1);
        assert!(start.behind == 2 && start.close_up == 1.0 && start.leaving == Some(0.0), "everyone still stands where they stood");
        let mut last = start.close_up;
        for ms in (0..=650).step_by(16) {
            let up = m.at(t1 + MS(ms)).close_up;
            assert!(up <= last);
            last = up;
        }
        let rest = m.at(t1 + GLIDE);
        assert!(rest.close_up == 0.0 && rest.leaving.is_none());
        let t2 = t1 + MS(3000);
        m.follow(Some(&jam(0, 1.0)), true, false, t2);
        assert!(m.at(t2).behind == 2 && m.at(t2).gap == 1.0, "the rest goes along");
        assert_eq!(m.at(t2 + GLIDE).behind, 0);
        assert!(m.follow(Some(&jam(1, 1.0 / 3.0)), true, false, t2 + GLIDE) || m.at(t2 + GLIDE).behind == 1);
    }

    #[test]
    fn a_closed_panel_or_reduced_motion_runs_no_timer() {
        let t = Instant::now();
        let mut m = RelayMotion::default();
        let half = letter("ChatGPT", 0.5);
        assert!(!m.follow(Some(&half), false, false, t));
        assert_eq!(m.at(t), RelayAt::still(0.5, 0));
        assert!(!m.follow(Some(&half), true, true, t));
        assert_eq!(m.at(t).wave, None);
    }
}
