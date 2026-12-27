use chrono::{DateTime, Utc};
use jayos_core::model::{ProviderSnapshot, ProviderStatus};
use serde_json::Value;

use super::span;
use crate::alerts::{Alert, near, object};
use crate::i18n::tf;

pub fn check(snaps: &[ProviderSnapshot], hours: u32, left_min: u32, state: &mut Value, now: DateTime<Utc>) -> (Vec<Alert>, bool) {
    let mut out = Vec::new();
    let map = object(state);
    for s in snaps.iter().filter(|s| matches!(s.status, ProviderStatus::Ok) && !s.stale) {
        for w in s.windows.iter().filter(|w| jayos_core::pace::is_weekly(&w.label)) {
            let Some(reset) = w.resets_at else { continue };
            let secs = (reset - now).num_seconds();
            let left = (100.0 - w.used_pct).clamp(0.0, 100.0);
            let key = format!("unused|{}|{}", crate::ui::settings::key(s.id), w.label);
            if secs <= 0 || secs > hours as i64 * 3600 || left < left_min as f32 || map.get(&key).is_some_and(|told| near(told, reset, 3600)) {
                continue;
            }
            map.insert(key, reset.to_rfc3339().into());
            out.push(Alert {
                critical: false,
                title: tf("{0}: resets soon, mostly unused", &[&crate::view::provider_name(s.id)]),
                body: tf("{0} still has {1}% left and resets in {2}.", &[&crate::view::window_name(&w.label), &format!("{left:.0}"), &span(secs)]),
            });
        }
    }
    let before = map.len();
    let recent = |v: &Value| v.as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()).is_some_and(|r| (now - r.to_utc()).num_hours() < 24);
    map.retain(|k, v| !k.starts_with("unused|") || recent(v));
    let changed = !out.is_empty() || map.len() != before;
    (out, changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, set_test_lang};
    use jayos_core::model::ProviderId;

    fn snap(label: &str, used: f32, reset: DateTime<Utc>) -> ProviderSnapshot {
        crate::snap(ProviderId::Claude, label, used, reset)
    }

    #[test]
    fn once_per_period_and_persisted() {
        set_test_lang(Some(Lang::En));
        let now = Utc::now();
        let r = now + chrono::Duration::hours(20);
        let mut st = serde_json::json!({ "five_hour": { "Level": 80 } });
        assert!(check(&[snap("Week", 30.0, now + chrono::Duration::hours(30))], 24, 40, &mut st, now).0.is_empty());
        assert!(check(&[snap("Week", 70.0, r)], 24, 40, &mut st, now).0.is_empty());
        assert!(check(&[snap("5h", 0.0, now + chrono::Duration::hours(1))], 24, 40, &mut st, now).0.is_empty());
        let (a, changed) = check(&[snap("Week", 30.0, r)], 24, 40, &mut st, now);
        assert_eq!(a.len(), 1);
        assert!(changed);
        assert_eq!(a[0].title, "Claude: resets soon, mostly unused");
        assert_eq!(a[0].body, "Weekly Limit still has 70% left and resets in 20h 0m.");
        assert_eq!(st["five_hour"]["Level"], 80, "the threshold alerts' memory is kept");
        let mut reloaded: Value = serde_json::from_str(&st.to_string()).unwrap();
        let later = now + chrono::Duration::hours(5);
        assert!(check(&[snap("Week", 31.0, r + chrono::Duration::seconds(30))], 24, 40, &mut reloaded, later).0.is_empty());
        let r2 = r + chrono::Duration::days(7);
        let next = r2 - chrono::Duration::hours(3);
        let (a, _) = check(&[snap("Opus week", 0.0, r2)], 24, 40, &mut reloaded, next);
        assert_eq!(a[0].body, "Opus Weekly still has 100% left and resets in 3h 0m.");
        assert!(reloaded.get("unused|claude|Week").is_none());
        assert!(reloaded.get("unused|claude|Opus week").is_some());
        set_test_lang(None);
    }
}
