use std::collections::HashMap;
use std::time::Instant;

use jayos_core::model::ProviderId;

use super::draw::{RAIL_GAP, RAIL_W};
use super::motion::{Ease, ease, scaled_ms, spring};
use crate::view::View;

pub const TIMER_DECK: usize = 50;
const SWITCH_MS: f32 = 380.0;
const BAR_MS: f32 = 220.0;
const RAIL_CARD_GAP: f32 = 8.0;
const RAIL_CARD_MIN: f32 = 36.0;

pub type Rect = [f32; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Click,
    WheelDown,
    WheelUp,
}

#[derive(Clone, Debug)]
struct Switch {
    start: Instant,
    dur_ms: f32,
    before: HashMap<ProviderId, Rect>,
    hero: ProviderId,
}

#[derive(Clone, Copy, Debug)]
struct Bar {
    from: f32,
    to: f32,
    start: Instant,
}

impl Bar {
    fn value(&self, now: Instant) -> f32 {
        self.from + (self.to - self.from) * ease(Ease::Out, ms_since(self.start, now) / BAR_MS)
    }
}

#[derive(Default)]
pub struct Deck {
    order: Vec<ProviderId>,
    switch: Option<Switch>,
    bars: HashMap<(ProviderId, String), Bar>,
}

fn ms_since(start: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(start).as_secs_f32() * 1000.0
}

fn at(v: &View, id: ProviderId) -> Option<usize> {
    v.cards.iter().position(|c| c.id == id)
}

pub fn layout(v: &View, hero: usize, order: &[ProviderId], inner: f32, hero_h: f32) -> Vec<(usize, Rect, bool)> {
    let n = v.cards.len();
    if n == 0 {
        return Vec::new();
    }
    let hero = hero.min(n - 1);
    if n == 1 {
        return vec![(0, [0.0, 0.0, inner, hero_h], true)];
    }
    let hero_w = inner - RAIL_W - RAIL_GAP;
    let mut out = vec![(hero, [0.0, 0.0, hero_w, hero_h], true)];
    let rail: Vec<usize> = order.iter().filter_map(|id| at(v, *id)).filter(|i| *i != hero).collect();
    let k = rail.len() as f32;
    let ch = ((hero_h - RAIL_CARD_GAP * (k - 1.0)) / k).clamp(RAIL_CARD_MIN, 120.0);
    for (slot, i) in rail.into_iter().enumerate() {
        out.push((i, [hero_w + RAIL_GAP, slot as f32 * (ch + RAIL_CARD_GAP), RAIL_W, ch], false));
    }
    out
}

pub fn rail_height(cards: usize) -> f32 {
    (cards.saturating_sub(1) as f32 * (RAIL_CARD_MIN + RAIL_CARD_GAP) - RAIL_CARD_GAP).max(0.0)
}

pub fn hero_index(v: &View, wanted: [Option<ProviderId>; 2]) -> usize {
    wanted.iter().flatten().find_map(|id| at(v, *id)).unwrap_or(0)
}

impl Deck {
    pub fn order(&self) -> &[ProviderId] {
        &self.order
    }

    fn fix_order(&mut self, v: &View, hero: usize) {
        let hero_id = v.cards.get(hero).map(|c| c.id);
        self.order.retain(|id| Some(*id) != hero_id && at(v, *id).is_some());
        for c in &v.cards {
            if Some(c.id) != hero_id && !self.order.contains(&c.id) {
                self.order.push(c.id);
            }
        }
    }

    pub fn switching(&self) -> bool {
        self.switch.as_ref().is_some_and(|s| ms_since(s.start, Instant::now()) < s.dur_ms)
    }

    pub fn animating(&self, now: Instant) -> bool {
        self.switching() || self.bars.values().any(|b| b.from != b.to && ms_since(b.start, now) < BAR_MS)
    }

    pub fn sync(&mut self, v: &View, hero: usize, animate: bool) {
        self.fix_order(v, hero);
        let now = Instant::now();
        for c in &v.cards {
            for r in &c.rows {
                let Some(target) = r.bar else { continue };
                let key = (c.id, r.key.clone());
                let old = self.bars.get(&key);
                if old.is_some_and(|b| (b.to - target).abs() < 0.4) {
                    continue;
                }
                let from = old.filter(|_| animate).map_or(target, |b| b.value(now));
                self.bars.insert(key, Bar { from, to: target, start: now });
            }
        }
    }

    pub fn bar(&self, id: ProviderId, key: &str, target: f32, now: Instant) -> f32 {
        match self.bars.get(&(id, key.to_string())) {
            Some(b) if (b.to - target).abs() < 0.01 => b.value(now),
            _ => target,
        }
    }

    pub fn wheel_target(&mut self, v: &View, hero: usize, mode: Mode) -> Option<usize> {
        self.fix_order(v, hero);
        let id = if mode == Mode::WheelDown { self.order.first() } else { self.order.last() }?;
        at(v, *id)
    }

    pub fn switch(&mut self, v: &View, from: usize, to: usize, mode: Mode, (inner, hero_h): (f32, f32), dur_ms: f32) -> bool {
        if to >= v.cards.len() || to == from {
            return false;
        }
        self.fix_order(v, from);
        let before = layout(v, from, &self.order, inner, hero_h).into_iter().map(|(i, r, _)| (v.cards[i].id, r)).collect();
        let (old, new) = (v.cards[from].id, v.cards[to].id);
        let rest = self.order.iter().copied().filter(|id| *id != new);
        self.order = match mode {
            Mode::WheelDown => rest.chain(std::iter::once(old)).collect(),
            Mode::WheelUp => std::iter::once(old).chain(rest).collect(),
            Mode::Click => self.order.iter().map(|id| if *id == new { old } else { *id }).collect(),
        };
        self.switch = (dur_ms > 0.0).then(|| Switch { start: Instant::now(), dur_ms, before, hero: new });
        true
    }

    pub fn motion(&self, id: ProviderId, after: Rect, now: Instant) -> Option<(f32, f32, f32, f32, f32)> {
        let s = self.switch.as_ref()?;
        let p = ms_since(s.start, now) / s.dur_ms;
        if p >= 1.0 {
            return None;
        }
        let b = s.before.get(&id)?;
        if (0..4).all(|i| (b[i] - after[i]).abs() <= 0.5) {
            return None;
        }
        let e = spring(p);
        let sx = b[2] / after[2].max(1.0);
        let sy = b[3] / after[3].max(1.0);
        let lerp = |a: f32, z: f32| a + (z - a) * e;
        let alpha = if id == s.hero { 0.5 + 0.5 * ease(Ease::Out, p) } else { 1.0 };
        Some((lerp(sx, 1.0), lerp(sy, 1.0), lerp(b[0] - after[0], 0.0), lerp(b[1] - after[1], 0.0), alpha))
    }
}

impl super::App {
    fn kick_deck(&mut self) {
        if self.deck.animating(Instant::now()) {
            self.arm_timer(TIMER_DECK, super::shell::window::FRAME_MS);
        }
    }

    pub(super) fn deck_sync(&mut self) {
        let shown = self.state == super::State::Expanded && !self.reduce_motion;
        self.deck.sync(&self.view, self.hero, shown);
        self.kick_deck();
    }

    fn switch_to(&mut self, i: usize, mode: Mode) {
        let dur = if self.reduce_motion { 0.0 } else { scaled_ms(SWITCH_MS, self.settings.anim_fast) };
        let size = (super::draw::panel_w(&self.view) - 2.0 * super::draw::GUTTER, super::draw::heroes_height(&self.view));
        if !self.deck.switch(&self.view, self.hero, i, mode, size, dur) {
            return;
        }
        self.hero = i;
        self.settings.last_card = Some(self.view.cards[i].id);
        self.kick_deck();
        self.frame();
        self.settings.save();
    }

    pub(super) fn deck_select(&mut self, i: usize) {
        if !self.deck.switching() {
            self.switch_to(i, Mode::Click);
        }
    }

    pub(super) fn deck_wheel(&mut self, delta: i32) {
        if self.state != super::State::Expanded || self.view.cards.len() < 2 || self.deck.switching() || delta == 0 {
            return;
        }
        let mode = if delta < 0 { Mode::WheelDown } else { Mode::WheelUp };
        if let Some(i) = self.deck.wheel_target(&self.view, self.hero, mode) {
            self.switch_to(i, mode);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HERO_W: f32 = 510.0;
    use crate::view::{View, card};
    use jayos_core::model::{ProviderSnapshot, ProviderStatus};

    fn view(ids: &[ProviderId]) -> View {
        let cards = ids.iter().map(|id| card(&ProviderSnapshot::new(*id, ProviderStatus::Ok), chrono::Utc::now())).collect();
        View { cards, syncing: false, relay: None }
    }

    #[test]
    fn wheel_rotates_the_stack() {
        use ProviderId::*;
        let v = view(&[Claude, Codex, Cursor, DeepSeek]);
        let mut d = Deck::default();
        d.sync(&v, 0, false);
        assert_eq!(d.order(), [Codex, Cursor, DeepSeek]);
        let to = d.wheel_target(&v, 0, Mode::WheelDown).unwrap();
        assert_eq!(to, 1);
        assert!(d.switch(&v, 0, to, Mode::WheelDown, (652.0, 200.0), 380.0));
        assert_eq!(d.order(), [Cursor, DeepSeek, Claude]);
        let back = d.wheel_target(&v, 1, Mode::WheelUp).unwrap();
        assert_eq!(back, 0);
        d.switch(&v, 1, back, Mode::WheelUp, (652.0, 200.0), 380.0);
        assert_eq!(d.order(), [Codex, Cursor, DeepSeek]);
        d.switch(&v, 0, 2, Mode::Click, (652.0, 200.0), 380.0);
        assert_eq!(d.order(), [Codex, Claude, DeepSeek]);
    }

    #[test]
    fn layout_keeps_every_card() {
        use ProviderId::*;
        let v = view(&[Claude, Codex, Cursor]);
        let mut d = Deck::default();
        d.sync(&v, 2, false);
        let l = layout(&v, 2, d.order(), 652.0, 200.0);
        let mut idx: Vec<usize> = l.iter().map(|(i, _, _)| *i).collect();
        idx.sort();
        assert_eq!(idx, [0, 1, 2]);
    }

    #[test]
    fn a_full_rail_stays_inside_a_short_hero() {
        use ProviderId::*;
        let v = view(&[Claude, Codex, Cursor, DeepSeek, Grok, Antigravity]);
        let mut d = Deck::default();
        d.sync(&v, 0, false);
        let h = rail_height(v.cards.len()).max(120.0);
        let bottom = layout(&v, 0, d.order(), 652.0, h).iter().map(|(_, r, _)| r[1] + r[3]).fold(0.0, f32::max);
        assert!(bottom <= h, "{bottom} > {h}");
        assert_eq!(rail_height(0), 0.0);
    }

    #[test]
    fn the_hero_is_a_provider_not_a_place() {
        use ProviderId::*;
        let v = view(&[Claude, DeepSeek]);
        assert_eq!(hero_index(&v, [Some(DeepSeek), Some(Claude)]), 1, "Codex was hidden: DeepSeek stays in front");
        assert_eq!(hero_index(&v, [Some(Codex), Some(DeepSeek)]), 1, "the hero left: the card chosen last");
        assert_eq!(hero_index(&v, [Some(Codex), None]), 0);
        assert_eq!(hero_index(&view(&[]), [None, Some(Claude)]), 0);
    }

    #[test]
    fn switch_motion_starts_at_the_old_box() {
        use ProviderId::*;
        let v = view(&[Claude, Codex]);
        let mut d = Deck::default();
        d.sync(&v, 0, false);
        d.switch(&v, 0, 1, Mode::Click, (652.0, 200.0), 380.0);
        let after = layout(&v, 1, d.order(), 652.0, 200.0);
        let (_, hero_box, _) = after.iter().find(|(i, _, h)| *i == 1 && *h).copied().unwrap();
        let start = d.switch.as_ref().unwrap().start;
        let (sx, _, dx, _, a) = d.motion(Codex, hero_box, start).unwrap();
        assert!((sx - RAIL_W / HERO_W).abs() < 1e-3);
        assert!((dx - (HERO_W + RAIL_GAP)).abs() < 1e-3);
        assert!((a - 0.5).abs() < 1e-3);
        assert!(d.motion(Codex, hero_box, start + std::time::Duration::from_millis(400)).is_none());
        assert!((spring(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn bars_ease_only_when_asked() {
        use ProviderId::*;
        let mut s = ProviderSnapshot::new(Claude, ProviderStatus::Ok);
        s.windows = vec![crate::view::window("5h", 20.0, 2)];
        let o = crate::ui::settings::Settings { show_remaining: false, ..Default::default() };
        let v1 = View { cards: vec![crate::view::card_with(&s, &o, chrono::Utc::now())], syncing: false, relay: None };
        s.windows[0].used_pct = 60.0;
        let v2 = View { cards: vec![crate::view::card_with(&s, &o, chrono::Utc::now())], syncing: false, relay: None };
        let mut d = Deck::default();
        d.sync(&v1, 0, true);
        assert!(!d.animating(Instant::now()));
        d.sync(&v2, 0, true);
        let now = Instant::now();
        assert!(d.animating(now));
        let mid = d.bar(Claude, "5h", 60.0, now + std::time::Duration::from_millis(110));
        assert!(mid > 20.0 && mid < 60.0, "{mid}");
        assert_eq!(d.bar(Claude, "5h", 60.0, now + std::time::Duration::from_millis(300)), 60.0);
        let mut d = Deck::default();
        d.sync(&v1, 0, false);
        d.sync(&v2, 0, false);
        assert!(!d.animating(Instant::now()));
    }
}
