use std::ops::{Index, IndexMut};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ease {
    Spring,
    Bounce,
    Out,
    Fade,
    InOut,
}

const SPRING_K: f32 = 7.5;

pub fn damped(z: f32, w0: f32, p: f32) -> f32 {
    let wd = w0 * (1.0 - z * z).sqrt();
    let f = |t: f32| 1.0 - (-z * w0 * t).exp() * ((wd * t).cos() + (z * w0 / wd) * (wd * t).sin());
    f(p.clamp(0.0, 1.0)) / f(1.0)
}

pub fn spring(p: f32) -> f32 {
    damped(0.8, 7.5, p)
}

pub fn ease(kind: Ease, p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    match kind {
        Ease::Spring => {
            let norm = 1.0 - (1.0 + SPRING_K) * (-SPRING_K).exp();
            (1.0 - (1.0 + SPRING_K * p) * (-SPRING_K * p).exp()) / norm
        }
        Ease::Bounce => damped(0.838, 6.44, p),
        Ease::Out => {
            let q = 1.0 - p;
            1.0 - q * q * q
        }
        Ease::Fade => p * p * (3.0 - 2.0 * p),
        Ease::InOut => {
            if p < 0.5 {
                4.0 * p * p * p
            } else {
                let q = -2.0 * p + 2.0;
                1.0 - q * q * q / 2.0
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum F {
    W = 0,
    H,
    Rb,
    Sh,
    NotchA,
    NotchDy,
    HeadA,
    BodyA,
    BodyDy,
    Dock,
    WinX,
    WinY,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Nv([f32; 12]);

impl Index<F> for Nv {
    type Output = f32;
    fn index(&self, f: F) -> &f32 {
        &self.0[f as usize]
    }
}

impl IndexMut<F> for Nv {
    fn index_mut(&mut self, f: F) -> &mut f32 {
        &mut self.0[f as usize]
    }
}

pub type Spec = (F, f32, f32, f32, Ease);

pub const FAST_FACTOR: f32 = 1.35;

pub fn scaled_ms(ms: f32, fast: bool) -> f32 {
    if fast { (ms / FAST_FACTOR).round().max(1.0) } else { ms }
}

pub const JELLY_SECS: f32 = 0.7;

pub fn jelly(amp: f32, t: f32) -> f32 {
    if t <= 0.0 || t >= JELLY_SECS {
        return 0.0;
    }
    amp * (-9.0 * t).exp() * (20.47 * t).sin() / 0.551
}

pub fn squashed((w, h): (f32, f32), s: f32) -> (f32, f32) {
    (w * (1.0 + 0.035 * s), h * (1.0 - 0.06 * s))
}

pub const FLOAT_RADIUS: f32 = 22.0;

pub fn dock_shape(sh: f32, dock: f32) -> (f32, f32) {
    let shoulder = sh * ((dock - 0.5) * 2.0).clamp(0.0, 1.0);
    let top = FLOAT_RADIUS * ((0.5 - dock) * 2.0).clamp(0.0, 1.0);
    (shoulder, top)
}

const UNDOCK: f32 = 12.0;

pub fn dock_at(dock: f32, win_y: f32) -> f32 {
    dock.clamp(0.0, 1.0).min(1.0 - (win_y / UNDOCK).clamp(0.0, 1.0))
}

#[derive(Clone, Copy, Debug)]
struct ETrack {
    field: F,
    from: f32,
    to: f32,
    start: f32,
    dur: f32,
    ease: Ease,
}

#[derive(Clone, Debug)]
pub struct Engine {
    seen: Instant,
    clock: f32,
    late: u8,
    tracks: Vec<ETrack>,
    end: Option<f32>,
    squash: Option<(f32, f32)>,
    pub squash_s: f32,
}

pub const LATE_MS: f32 = 50.0;
const LATE_MAX: u8 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub cut: bool,
    pub ended: bool,
}

impl Engine {
    pub fn new(now: Instant) -> Self {
        Self { seen: now, clock: 0.0, late: 0, tracks: Vec::new(), end: None, squash: None, squash_s: 0.0 }
    }

    pub fn restamp(&mut self, now: Instant) {
        self.seen = now;
    }

    fn ms(&self, now: Instant) -> f32 {
        self.clock + self.gap(now).min(LATE_MS)
    }

    fn gap(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.seen).as_secs_f32() * 1000.0
    }

    pub fn start(&mut self, nv: &mut Nv, now: Instant, dur_ms: f32, specs: &[Spec], additive: bool) {
        let t = self.ms(now);
        let dur_ms = dur_ms.max(1.0);
        for &(field, to, t0, t1, ease) in specs {
            self.tracks.retain(|tr| tr.field != field);
            let from = nv[field];
            if (to - from).abs() < 0.0005 {
                nv[field] = to;
                continue;
            }
            self.tracks.push(ETrack { field, from, to, start: t + t0 * dur_ms, dur: ((t1 - t0) * dur_ms).max(1.0), ease });
        }
        if !additive {
            self.end = Some(t + dur_ms);
        }
    }

    pub fn kick(&mut self, now: Instant, amp: f32, delay_ms: f32) {
        self.squash = Some((self.ms(now) + delay_ms, amp));
    }

    pub fn target(&self, field: F) -> Option<f32> {
        self.tracks.iter().find(|t| t.field == field).map(|t| t.to)
    }

    pub fn step(&mut self, nv: &mut Nv, now: Instant) -> Step {
        let t = self.ms(now);
        self.late = if self.gap(now) > LATE_MS { self.late + 1 } else { 0 };
        (self.clock, self.seen) = (t, now);
        if self.late >= LATE_MAX {
            let ended = self.end.is_some();
            self.finish(nv);
            self.late = 0;
            return Step { cut: true, ended };
        }
        self.tracks.retain(|tr| {
            let p = (t - tr.start) / tr.dur;
            if p <= 0.0 {
                return true;
            }
            if p >= 1.0 {
                nv[tr.field] = tr.to;
                return false;
            }
            nv[tr.field] = tr.from + (tr.to - tr.from) * ease(tr.ease, p);
            true
        });
        if let Some((start, amp)) = self.squash {
            let s = (t - start) / 1000.0;
            if s >= JELLY_SECS {
                self.squash = None;
                self.squash_s = 0.0;
            } else {
                self.squash_s = jelly(amp, s);
            }
        }
        let ended = self.end.take_if(|e| t >= *e).is_some();
        Step { cut: false, ended }
    }

    pub fn alive(&self) -> bool {
        !self.tracks.is_empty() || self.end.is_some() || self.squash.is_some()
    }

    pub fn finish(&mut self, nv: &mut Nv) {
        for t in self.tracks.drain(..) {
            nv[t.field] = t.to;
        }
        self.end = None;
        self.squash = None;
        self.squash_s = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::time::Duration;

    fn at(e: &Engine, ms: u64) -> Instant {
        e.seen + Duration::from_secs_f32((ms as f32 - e.clock).max(0.0) / 1000.0)
    }

    fn started(ms: f32, specs: &[Spec]) -> (Engine, Nv) {
        let (mut e, mut nv) = (Engine::new(Instant::now()), Nv::default());
        e.start(&mut nv, e.seen, ms, specs, false);
        (e, nv)
    }

    fn widening(ms: f32) -> (Engine, Nv) {
        started(ms, &[(F::W, 300.0, 0.0, 1.0, Ease::Bounce)])
    }

    fn go(e: &mut Engine, nv: &mut Nv, ms: u64) -> Step {
        let mut all = Step::default();
        while e.clock + 0.5 < ms as f32 {
            let next = (e.clock.round() as u64 + 10).min(ms);
            let s = e.step(nv, at(e, next));
            all = Step { cut: all.cut || s.cut, ended: all.ended || s.ended };
        }
        all
    }

    #[test]
    fn no_shoulders_away_from_the_top() {
        let shape = |y: f32| dock_shape(10.0, dock_at(1.0, y));
        assert_eq!(shape(0.0), (10.0, 0.0));
        assert_eq!(shape(-20.0), (10.0, 0.0), "above the top is docked");
        assert_eq!(shape(UNDOCK / 2.0).0, 0.0, "a few pixels down they are gone");
        assert_eq!(shape(300.0), (0.0, FLOAT_RADIUS));
        assert_eq!(dock_at(0.3, 0.0), 0.3, "back at the top they grow with the motion");
    }

    #[test]
    fn a_late_frame_does_not_make_the_shape_jump() {
        let (mut e, mut nv) = widening(300.0);
        go(&mut e, &mut nv, 50);
        let before = nv[F::W];
        let s = e.step(&mut nv, e.seen + Duration::from_millis(200));
        assert!(!s.cut && e.alive());
        assert!((e.clock - 100.0).abs() < 1.0, "{}", e.clock);
        assert!(nv[F::W] > before && nv[F::W] < 300.0);
        let s = go(&mut e, &mut nv, 320);
        assert!(s.ended && !s.cut);
        assert_eq!(nv[F::W], 300.0);
    }

    #[test]
    fn a_machine_that_cannot_keep_up_gets_one_clean_change() {
        let (mut e, mut nv) = widening(300.0);
        e.kick(e.seen, 1.0, 100.0);
        for late in 1..LATE_MAX {
            assert!(!e.step(&mut nv, e.seen + Duration::from_millis(180)).cut, "late frame {late} is tolerated");
        }
        let s = e.step(&mut nv, e.seen + Duration::from_millis(180));
        assert!(s.cut && s.ended && !e.alive());
        assert_eq!((nv[F::W], e.squash_s), (300.0, 0.0), "at its end, no wobble left");
    }

    #[test]
    fn late_frames_only_count_in_a_row() {
        let (mut e, mut nv) = widening(2000.0);
        for _ in 0..3 {
            for _ in 1..LATE_MAX {
                assert!(!e.step(&mut nv, e.seen + Duration::from_millis(180)).cut);
            }
            assert!(!e.step(&mut nv, e.seen + Duration::from_millis(15)).cut);
        }
        assert!(nv[F::W] > 0.0 && nv[F::W] < 300.0);
    }

    #[test]
    fn the_first_frame_is_not_a_late_frame() {
        let (mut e, mut nv) = widening(300.0);
        e.restamp(e.seen + Duration::from_millis(120));
        e.step(&mut nv, e.seen + Duration::from_millis(15));
        assert_eq!(e.late, 0);
        assert!((e.clock - 15.0).abs() < 1.0, "the clock starts once the first frame is out: {}", e.clock);
    }

    #[test]
    fn fast_mode_divides_every_morph_by_1_35() {
        assert_eq!(scaled_ms(380.0, false), 380.0);
        assert_eq!(scaled_ms(380.0, true), 281.0);
        assert_eq!(scaled_ms(280.0, true), 207.0);
        assert_eq!(scaled_ms(330.0, true), 244.0);
        assert_eq!(scaled_ms(500.0, true), 370.0);
        assert_eq!(scaled_ms(220.0, true), 163.0);
        assert_eq!(scaled_ms(0.5, true), 1.0);
    }

    #[test]
    fn jelly_matches_the_original_formula() {
        assert_eq!(jelly(1.0, 0.0), 0.0);
        assert_eq!(jelly(1.0, 0.7), 0.0);
        let tp = (20.47f32 / 9.0).atan() / 20.47;
        assert!((jelly(1.0, tp) - 1.0).abs() < 0.01, "{}", jelly(1.0, tp));
        assert!((jelly(0.6, tp) - 0.6).abs() < 0.01);
        assert!((jelly(0.5, 0.1) - 0.5 * jelly(1.0, 0.1)).abs() < 1e-6);
        let t2 = tp + std::f32::consts::PI / 20.47;
        assert!(jelly(1.0, t2) < -0.1);
        assert!(jelly(1.0, 0.6).abs() < 0.01);
        let (w, h) = squashed((680.0, 300.0), 1.0);
        assert!((w - 703.8).abs() < 0.01 && (h - 282.0).abs() < 0.01);
    }

    #[test]
    fn dock_melts_shoulders_then_rounds_the_top() {
        assert_eq!(dock_shape(10.0, 1.0), (10.0, 0.0));
        assert_eq!(dock_shape(10.0, 0.75), (5.0, 0.0));
        assert_eq!(dock_shape(10.0, 0.5), (0.0, 0.0));
        assert_eq!(dock_shape(10.0, 0.25), (0.0, 11.0));
        assert_eq!(dock_shape(10.0, 0.0), (0.0, FLOAT_RADIUS));
    }

    #[test]
    fn engine_tracks_keep_their_own_windows() {
        let (mut e, mut nv) = started(100.0, &[(F::W, 10.0, 0.5, 1.0, Ease::Out), (F::H, 5.0, 0.0, 0.5, Ease::Fade)]);
        let s = go(&mut e, &mut nv, 40);
        assert_eq!(nv[F::W], 0.0);
        assert!(nv[F::H] > 0.0 && e.alive() && !s.ended);
        let s = go(&mut e, &mut nv, 100);
        assert!(s.ended && !e.alive());
        assert_eq!((nv[F::W], nv[F::H]), (10.0, 5.0));
    }

    #[test]
    fn additive_motion_keeps_the_transition_end() {
        let (mut e, mut nv) = started(100.0, &[(F::W, 10.0, 0.0, 1.0, Ease::Spring)]);
        nv[F::Dock] = 1.0;
        e.start(&mut nv, at(&e, 50), 220.0, &[(F::Dock, 0.0, 0.0, 1.0, Ease::InOut)], true);
        assert_eq!(e.target(F::Dock), Some(0.0));
        let s = go(&mut e, &mut nv, 100);
        assert!(s.ended && e.alive(), "transition over, dock still moving");
        assert!(nv[F::Dock] > 0.0 && nv[F::Dock] < 1.0);
        let s = go(&mut e, &mut nv, 270);
        assert!(!e.alive() && !s.ended);
        assert_eq!(nv[F::Dock], 0.0);
        let (mut e, mut nv) = started(100.0, &[(F::W, 20.0, 0.0, 1.0, Ease::Out), (F::H, 4.0, 0.0, 1.0, Ease::Out)]);
        e.start(&mut nv, e.seen, 100.0, &[(F::W, 0.0, 0.0, 1.0, Ease::Out)], false);
        assert!(e.target(F::H).is_some());
        assert_eq!(e.target(F::W), None, "already at 0: no track");
    }

    #[test]
    fn squash_runs_after_its_delay_for_0_7_s() {
        let mut nv = Nv::default();
        let mut e = Engine::new(Instant::now());
        e.kick(e.seen, 1.0, 190.0);
        go(&mut e, &mut nv, 150);
        assert_eq!(e.squash_s, 0.0);
        go(&mut e, &mut nv, 250);
        assert!(e.squash_s > 0.5);
        go(&mut e, &mut nv, 190 + 700);
        assert_eq!(e.squash_s, 0.0);
        assert!(!e.alive());
    }

    #[test]
    fn easings_start_at_0_and_land_on_1() {
        for k in [Ease::Spring, Ease::Bounce, Ease::Out, Ease::Fade, Ease::InOut] {
            assert!(ease(k, 0.0).abs() < 1e-4, "{k:?}");
            assert!((ease(k, 1.0) - 1.0).abs() < 1e-4, "{k:?}");
        }
        assert!((0..100).map(|i| ease(Ease::Bounce, i as f32 / 100.0)).fold(0.0f32, f32::max) > 1.0);
    }
}
