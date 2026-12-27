use std::collections::HashMap;

use chrono::{DateTime, Utc};
use jayos_core::model::{ProviderId, ProviderSnapshot};
use serde_json::{Map, Value, json};

use crate::i18n::{t, tf};
use crate::view::{CRIT_PCT, WARN_PCT};

const CLAUDE_KEYS: [(&str, &str); 4] = [("five_hour", "5h"), ("seven_day", "Week"), ("seven_day_fable", "Fable week"), ("seven_day_opus", "Opus week")];

fn key_of(id: ProviderId, label: &str) -> String {
    let old = CLAUDE_KEYS.iter().find(|(_, l)| id == ProviderId::Claude && *l == label);
    old.map_or_else(|| format!("{}:{label}", crate::ui::settings::key(id)), |(k, _)| (*k).to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub critical: bool,
    pub title: String,
    pub body: String,
}

type Sample = (i64, f32);

#[derive(Default)]
pub struct Alerts {
    samples: HashMap<String, Vec<Sample>>,
}

fn level(pct: f32) -> i64 {
    let passed = [CRIT_PCT, WARN_PCT].into_iter().find(|l| pct >= *l);
    passed.unwrap_or(0.0) as i64
}

pub fn near(stored: &Value, reset: DateTime<Utc>, secs: i64) -> bool {
    let at = stored.as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok());
    at.is_some_and(|a| (a.timestamp() - reset.timestamp()).abs() <= secs)
}

pub fn object(state: &mut Value) -> &mut Map<String, Value> {
    if !state.is_object() {
        *state = json!({});
    }
    state.as_object_mut().expect("object")
}

fn told(e: &Value) -> i64 {
    e["Level"].as_i64().unwrap_or(0)
}

fn same_period(e: &Value, reset: Option<DateTime<Utc>>) -> bool {
    reset.is_none_or(|r| !e["Reset"].is_string() || near(&e["Reset"], r, 120))
}

fn stored_level(state: &Value, key: &str, reset: Option<DateTime<Utc>>) -> i64 {
    let e = &state[key];
    if same_period(e, reset) { told(e) } else { 0 }
}

fn store(state: &mut Value, key: &str, level: i64, reset: Option<DateTime<Utc>>) -> bool {
    let e = &state[key];
    if told(e) == level && (level == 0 || e["Reset"].is_string() == reset.is_some() && same_period(e, reset)) {
        return false;
    }
    let new = json!({ "Level": level, "Reset": reset.map(|r| r.to_rfc3339()) });
    object(state).insert(key.to_string(), new.clone()) != Some(new)
}

fn eta_minutes(samples: &[Sample]) -> Option<i64> {
    if samples.len() < 3 {
        return None;
    }
    let rate = jayos_core::pace::slope(samples)? * 60.0;
    let eta = (100.0 - samples.last()?.1 as f64).max(0.0) / rate;
    (rate > 0.0 && eta <= 1440.0).then(|| eta.ceil() as i64)
}

impl Alerts {
    fn record(&mut self, key: &str, pct: f32, now: i64) -> &[Sample] {
        let q = self.samples.entry(key.to_string()).or_default();
        if q.last().is_none_or(|(t, p)| (*p - pct).abs() > 0.001 || now - *t >= 3 * 60) {
            q.push((now, pct));
        }
        q.retain(|(t, _)| now - *t <= 3600);
        q
    }

    pub fn check(&mut self, snap: &ProviderSnapshot, enabled: bool, state: &mut Value, now: DateTime<Utc>) -> (Vec<Alert>, bool) {
        let mut out = Vec::new();
        let mut changed = false;
        for w in snap.windows.iter().filter(|_| !snap.stale) {
            let key = &key_of(snap.id, &w.label);
            let samples = self.record(key, w.used_pct, now.timestamp());
            if !enabled {
                continue;
            }
            let (level, last) = (level(w.used_pct), stored_level(state, key, w.resets_at));
            if level > last {
                let critical = w.used_pct >= CRIT_PCT;
                let (ai, name, used) = (crate::view::provider_name(snap.id), crate::view::window_name(&w.label), w.used_pct as i64);
                out.push(Alert {
                    critical,
                    title: tf(if critical { "{0} usage is almost used up" } else { "{0} usage is getting high" }, &[&ai]),
                    body: match eta_minutes(samples).filter(|_| critical) {
                        Some(m) => tf("{0} at {1}% (~{2} min to limit)", &[&name, &used, &m]),
                        None => tf("{0} at {1}%", &[&name, &used]),
                    },
                });
            }
            changed |= store(state, key, if level == 0 { 0 } else { level.max(last) }, w.resets_at);
        }
        (out, changed)
    }
}

pub fn dismiss(snaps: &[ProviderSnapshot], state: &mut Value) -> bool {
    let mut changed = false;
    for (s, w) in snaps.iter().flat_map(|s| s.windows.iter().map(move |w| (s, w))).filter(|(_, w)| w.used_pct >= WARN_PCT) {
        changed |= store(state, &key_of(s.id, &w.label), level(w.used_pct), w.resets_at);
    }
    changed
}

pub fn test_alert() -> Alert {
    Alert { critical: false, title: t("JayOS reminder test"), body: t("Threshold alerts are working.") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use crate::snap;
    use ProviderId::{Claude, Codex};

    #[test]
    fn fires_once_per_level_and_rearms_on_reset() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let now = Utc::now();
        let r1 = now + Duration::hours(2);
        let r2 = r1 + Duration::hours(5);
        let mut a = Alerts::default();
        let mut st = json!({});
        for (used, reset, alerts) in [(50.0, r1, 0), (82.0, r1, 1), (85.0, r1, 0), (96.0, r1, 1), (97.0, r1, 0), (83.0, r2, 1)] {
            let (al, ch) = a.check(&snap(Claude, "5h", used, reset), true, &mut st, now);
            assert_eq!(al.len(), alerts, "{used}");
            assert!(ch || alerts == 0);
            assert!(al.iter().all(|x| x.critical == (used == 96.0)));
            if used == 82.0 {
                assert_eq!(al[0].body, "5-Hour Session at 82%");
                assert_eq!(st["five_hour"]["Level"], 80);
            }
        }
        let (al, ch) = a.check(&snap(Claude, "5h", 99.0, r2), false, &mut json!({}), now);
        assert!(al.is_empty() && !ch);
    }

    #[test]
    fn a_reset_time_that_jitters_is_not_saved_again() {
        let now = Utc::now();
        let mut st = json!({});
        let mut a = Alerts::default();
        for (used, millis, saves) in [(20.0, 0, false), (20.0, 300, false), (85.0, 100, true), (85.0, 700, false), (20.0, 200, true), (20.0, 900, false)] {
            let reset = now + Duration::hours(2) + Duration::milliseconds(millis);
            assert_eq!(a.check(&snap(Claude, "5h", used, reset), true, &mut st, now).1, saves, "{used} {millis}");
        }
    }

    #[test]
    fn every_ai_is_watched_on_its_own() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let now = Utc::now();
        let r = now + Duration::days(2);
        let mut a = Alerts::default();
        let mut st = json!({});
        let (al, _) = a.check(&snap(Codex, "Week", 81.0, r), true, &mut st, now);
        assert_eq!((al[0].title.as_str(), al[0].body.as_str()), ("Codex usage is getting high", "Weekly Limit at 81%"));
        assert_eq!(st["codex:Week"]["Level"], 80);
        assert!(st.get("seven_day").is_none(), "not mixed up with Claude's week");
        assert_eq!(a.check(&snap(Claude, "Week", 96.0, r), true, &mut st, now).0[0].title, "Claude usage is almost used up");
        assert!(a.check(&snap(Codex, "Week", 82.0, r), true, &mut st, now).0.is_empty());
        assert!(dismiss(&[snap(Codex, "Week", 97.0, r)], &mut st));
        assert!(a.check(&snap(Codex, "Week", 98.0, r), true, &mut st, now).0.is_empty());
    }

    #[test]
    fn remembers_what_was_told_and_dismisses() {
        let now = Utc::now();
        let r = now + Duration::hours(1);
        let mut st = json!({ "five_hour": { "Level": 95, "Reset": r.to_rfc3339() } });
        let mut a = Alerts::default();
        assert!(a.check(&snap(Claude, "5h", 97.0, r), true, &mut st, now).0.is_empty());
        let mut st = json!({});
        assert!(dismiss(&[snap(Claude, "5h", 90.0, r)], &mut st));
        assert_eq!(st["five_hour"]["Level"], 80);
        assert!(a.check(&snap(Claude, "5h", 91.0, r), true, &mut st, now).0.is_empty());
    }

    #[test]
    fn eta_from_a_rising_trend() {
        let now = Utc::now().timestamp();
        let rise = |step: f32| (0..4).map(|i| (now + i * 600, 80.0 + i as f32 * step)).collect::<Vec<_>>();
        assert_eq!(eta_minutes(&rise(5.0)), Some(10));
        assert_eq!(eta_minutes(&rise(0.0)), None);
        assert_eq!(eta_minutes(&rise(-5.0)), None);
        assert_eq!(eta_minutes(&rise(5.0)[..2]), None);
        assert_eq!(eta_minutes(&[(now, 90.0); 3]), None);
    }
}
