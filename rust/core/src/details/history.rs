use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::model::{ProviderId, ProviderSnapshot, ProviderStatus};
use crate::providers::util::Saved;

const MAX_SAMPLES: usize = 480;
const MIN_GAP_SECS: i64 = 170;
const LONG_GAP_SECS: i64 = 1800;
const LONG_SAMPLES: usize = 400;

#[derive(Default, Serialize, Deserialize)]
struct History {
    series: HashMap<String, VecDeque<(i64, f32)>>,
    last: HashMap<String, i64>,
    #[serde(default)]
    long: HashMap<String, VecDeque<(i64, f32)>>,
}

fn key(id: ProviderId, label: &str) -> String {
    let p = match id {
        ProviderId::Claude => "",
        ProviderId::Codex => "codex_",
        ProviderId::Cursor => return "cursor_requests".into(),
        ProviderId::Grok => "grok_",
        ProviderId::DeepSeek => "deepseek_",
        ProviderId::Antigravity => "antigravity_",
    };
    let l = match label {
        "5h" => "five_hour".to_string(),
        "Week" => "seven_day".to_string(),
        l if l.ends_with(" week") => format!("seven_day_{}", l[..l.len() - 5].to_ascii_lowercase()),
        l => l.to_ascii_lowercase().replace(' ', "_"),
    };
    format!("{p}{l}")
}

impl History {
    fn record(&mut self, snap: &ProviderSnapshot, now: i64) -> bool {
        if !matches!(snap.status, ProviderStatus::Ok) || snap.stale {
            return false;
        }
        let budget = snap.details.deepseek.iter().filter(|b| !b.stale).map(|b| ("budget", b.used_pct as f32));
        let extra = snap.details.overage.iter().map(|x| ("extra", x.used as f32));
        let points: Vec<_> = snap.windows.iter().map(|w| (w.label.as_str(), w.used_pct)).chain(budget).chain(extra).collect();
        if points.is_empty() {
            return false;
        }
        let pk = format!("{:?}", snap.id);
        if self.last.get(&pk).is_some_and(|t| now - *t < MIN_GAP_SECS && now >= *t) {
            return false;
        }
        self.last.insert(pk, now);
        for (label, v) in points {
            let k = key(snap.id, label);
            let l = self.long.entry(k.clone()).or_default();
            if l.back().is_none_or(|(t, _)| now - *t >= LONG_GAP_SECS || now < *t) {
                push_capped(l, (now, v), LONG_SAMPLES);
            }
            push_capped(self.series.entry(k).or_default(), (now, v), MAX_SAMPLES);
        }
        true
    }

    fn long_series(&self, key: &str) -> Vec<(i64, f32)> {
        let fine = self.series(key);
        let first_fine = fine.first().map_or(i64::MAX, |p| p.0);
        self.long.get(key).into_iter().flatten().copied().filter(|p| p.0 < first_fine).chain(fine).collect()
    }

    fn series(&self, key: &str) -> Vec<(i64, f32)> {
        self.series.get(key).into_iter().flatten().copied().collect()
    }

    fn attach(&self, snap: &mut ProviderSnapshot) {
        let budget = snap.details.deepseek.is_some().then_some("budget");
        let extra = snap.details.overage.is_some().then_some("extra");
        snap.details.history = snap
            .windows
            .iter()
            .map(|w| w.label.as_str())
            .chain(budget)
            .chain(extra)
            .map(|label| (label.to_string(), self.series(&key(snap.id, label))))
            .filter(|(_, s)| s.len() >= 2)
            .collect();
    }
}

fn push_capped(samples: &mut VecDeque<(i64, f32)>, sample: (i64, f32), cap: usize) {
    samples.push_back(sample);
    while samples.len() > cap {
        samples.pop_front();
    }
}

static HISTORY: Saved<History> = Saved::new("history.json");

pub fn burn_series(id: ProviderId, label: &str) -> Vec<(i64, f32)> {
    HISTORY.with(|h| (false, h.long_series(&key(id, label))))
}

pub fn record_and_attach(snap: &mut ProviderSnapshot) {
    HISTORY.with(|h| {
        let recorded = h.record(snap, chrono::Utc::now().timestamp());
        (recorded, h.attach(snap))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(pct: f64) -> ProviderSnapshot {
        let mut s = ProviderSnapshot::new(ProviderId::Claude, ProviderStatus::Ok);
        s.add_window("5h", Some(pct), None);
        s.add_window("Opus week", Some(10.0), None);
        s
    }

    #[test]
    fn keys_match_the_old_app() {
        assert_eq!(key(ProviderId::Claude, "5h"), "five_hour");
        assert_eq!(key(ProviderId::Claude, "Opus week"), "seven_day_opus");
        assert_eq!(key(ProviderId::Codex, "Week"), "codex_seven_day");
        assert_eq!(key(ProviderId::Cursor, "Plan"), "cursor_requests");
    }

    #[test]
    fn spaced_bounded_and_fresh_only() {
        let mut h = History::default();
        assert!(h.record(&snap(10.0), 1000));
        assert!(!h.record(&snap(11.0), 1100), "too soon");
        assert!(h.record(&snap(12.0), 1180));
        let mut stale = snap(50.0);
        stale.stale = true;
        assert!(!h.record(&stale, 5000));
        assert_eq!(h.series("five_hour"), vec![(1000, 10.0), (1180, 12.0)]);
        for i in 0..600 {
            h.record(&snap(i as f64 % 100.0), 2000 + i * 200);
        }
        assert_eq!(h.series("five_hour").len(), MAX_SAMPLES);
        let mut s = snap(1.0);
        h.attach(&mut s);
        assert_eq!(s.details.series("5h").len(), MAX_SAMPLES);
        assert_eq!(s.details.series("Week").len(), 0);
    }

    #[test]
    fn extra_usage_is_kept_as_money() {
        let mut h = History::default();
        let mut s = snap(10.0);
        for (at, used) in [(1000, 3.5), (1200, 4.25)] {
            let state = crate::details::OverageState::On;
            s.details.overage = Some(crate::details::Overage { used, limit: None, left: None, currency: "USD".into(), state });
            assert!(h.record(&s, at));
        }
        h.attach(&mut s);
        assert_eq!(s.details.series("extra"), [(1000, 3.5), (1200, 4.25)]);
    }

    #[test]
    fn long_series_is_coarse_then_fine() {
        let mut h = History::default();
        let t0 = 1_000_000;
        for i in 0..(3 * 480) {
            h.record(&snap((i % 100) as f64), t0 + i * 180);
        }
        let fine = h.series("five_hour");
        assert_eq!(fine.len(), MAX_SAMPLES);
        let long = h.long_series("five_hour");
        assert!(long.len() > fine.len() && long.len() < fine.len() + 3 * 48 + 2, "{}", long.len());
        assert!(long.windows(2).all(|w| w[0].0 < w[1].0), "sorted, no duplicates");
        assert_eq!(long.first().map(|p| p.0), Some(t0));
        for i in 0..(LONG_SAMPLES as i64 + 50) {
            h.record(&snap(1.0), t0 + 1_000_000 + i * LONG_GAP_SECS);
        }
        assert_eq!(h.long.get("five_hour").map(|l| l.len()), Some(LONG_SAMPLES));
    }
}
