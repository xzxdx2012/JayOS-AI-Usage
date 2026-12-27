use std::collections::HashMap;

use chrono::{DateTime, Utc};
use jayos_core::model::{ProviderId, ProviderSnapshot, ProviderStatus};

use crate::view::WARN_PCT;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Low,
    Out,
    Reset,
    Fail,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Low, Kind::Out, Kind::Reset, Kind::Fail];

    pub fn key(self) -> &'static str {
        match self {
            Kind::Low => "low",
            Kind::Out => "out",
            Kind::Reset => "reset",
            Kind::Fail => "fail",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub kind: Kind,
    pub provider: ProviderId,
    pub window: String,
    pub pct: f32,
    pub resets_at: Option<DateTime<Utc>>,
}

type Reading = (f32, Option<DateTime<Utc>>);

#[derive(Default)]
pub struct Tracker {
    prev: HashMap<(ProviderId, String), Reading>,
    ok: HashMap<ProviderId, bool>,
}

fn did_reset(prev: Reading, now: Reading) -> bool {
    match (prev.1, now.1) {
        (Some(a), Some(b)) => b - a > chrono::Duration::minutes(30) && now.0 < prev.0,
        _ => prev.0 >= 10.0 && now.0 <= 2.0,
    }
}

impl Tracker {
    pub fn feed(&mut self, snaps: &[ProviderSnapshot]) -> Vec<Event> {
        let mut out = Vec::new();
        for s in snaps {
            let fresh = matches!(s.status, ProviderStatus::Ok) && !s.stale;
            let failing = matches!(s.status, ProviderStatus::Error(_));
            let was_ok = self.ok.get(&s.id).copied();
            if failing && was_ok == Some(true) {
                out.push(Event { kind: Kind::Fail, provider: s.id, window: String::new(), pct: 0.0, resets_at: None });
            }
            if fresh || failing {
                self.ok.insert(s.id, fresh);
            }
            if !fresh {
                continue;
            }
            for w in &s.windows {
                let now = (w.used_pct, w.resets_at);
                let key = (s.id, w.label.clone());
                let Some(prev) = self.prev.insert(key, now) else { continue };
                let ev = |kind| Event { kind, provider: s.id, window: w.label.clone(), pct: w.used_pct, resets_at: w.resets_at };
                if did_reset(prev, now) {
                    out.push(ev(Kind::Reset));
                } else if prev.0 < 100.0 && now.0 >= 100.0 {
                    out.push(ev(Kind::Out));
                } else if prev.0 < WARN_PCT && (WARN_PCT..100.0).contains(&now.0) {
                    out.push(ev(Kind::Low));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snap;

    #[test]
    fn low_out_reset_and_fail() {
        let r = Utc::now() + chrono::Duration::days(2);
        let r2 = r + chrono::Duration::days(7);
        let mut t = Tracker::default();
        for (used, reset, kind) in [
            (85.0, r, None),
            (90.0, r, None),
            (100.0, r, Some(Kind::Out)),
            (0.0, r2, Some(Kind::Reset)),
            (81.0, r2, Some(Kind::Low)),
            (83.0, r2, None),
            (60.0, r2 + chrono::Duration::seconds(20), None),
        ] {
            let told = t.feed(&[snap(ProviderId::Claude, "Week", used, reset)]);
            let event = kind.map(|kind| Event { kind, provider: ProviderId::Claude, window: "Week".into(), pct: used, resets_at: Some(reset) });
            assert_eq!(told, Vec::from_iter(event), "{used}");
            assert!(told.iter().all(|e| jayos_core::pace::is_weekly(&e.window)));
        }
        let mut bad = snap(ProviderId::Claude, "Week", 60.0, r2);
        bad.status = ProviderStatus::Error("timeout".into());
        bad.stale = true;
        let e = t.feed(std::slice::from_ref(&bad));
        assert_eq!((e[0].kind, e[0].provider), (Kind::Fail, ProviderId::Claude));
        assert!(t.feed(&[bad]).is_empty());
        let mut never = ProviderSnapshot::new(ProviderId::Codex, ProviderStatus::Error("x".into()));
        never.stale = false;
        assert!(t.feed(&[never]).is_empty());
    }

    #[test]
    fn reset_without_a_reset_time() {
        assert!(did_reset((40.0, None), (1.0, None)));
        assert!(!did_reset((5.0, None), (0.0, None)));
        let a = Utc::now();
        assert!(!did_reset((40.0, Some(a)), (50.0, Some(a + chrono::Duration::hours(5)))), "usage went up: not a reset");
    }
}
