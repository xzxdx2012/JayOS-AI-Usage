use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use chrono::{NaiveTime, Utc};
use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use super::Fetched;
use super::util::{self, count, items, num, text, time};
use crate::details::{CursorAnalytics, CursorPlan};
use crate::model::{ProviderSnapshot, ProviderStatus};

const SUMMARY_URL: &str = "https://cursor.com/api/usage-summary";
const ANALYTICS_URL: &str = "https://cursor.com/api/dashboard/get-user-analytics";
const SAFE_PREFIX: &str = "cursor-safe-storage:v1:";

fn cursor_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Cursor"))
}

fn read_state(db: &std::path::Path) -> Option<(String, Option<String>)> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    let _ = conn.busy_timeout(Duration::from_secs(2));
    let get = |k: &str| {
        let value = match conn.query_row("SELECT value FROM ItemTable WHERE key = ?1", [k], |r| r.get(0)).ok()? {
            Sql::Text(s) => s,
            Sql::Blob(b) => String::from_utf8(b).ok()?,
            _ => return None,
        };
        Some(value.trim_matches('"').to_string()).filter(|s| !s.is_empty())
    };
    Some((get("cursorAuth/accessToken")?, get("cursorAuth/cachedEmail")))
}

fn unprotect_safe_storage(value: &str) -> Option<String> {
    let Some(b64) = value.strip_prefix(SAFE_PREFIX) else {
        return Some(value.to_string());
    };
    use aes_gcm::aead::{Aead, KeyInit};
    use base64::Engine;
    let b64e = base64::engine::general_purpose::STANDARD;
    let state: Value = crate::files::read_json(&cursor_dir()?.join("Local State"))?;
    let wrapped = b64e.decode(text(&state, "/os_crypt/encrypted_key")?).ok()?;
    let master = crate::secret::unprotect(wrapped.strip_prefix(b"DPAPI")?)?;
    let blob = b64e.decode(b64).ok()?;
    let rest = blob.strip_prefix(b"v10")?;
    if rest.len() < 12 + 16 {
        return None;
    }
    let (nonce, cipher) = rest.split_at(12);
    let aes = aes_gcm::Aes256Gcm::new_from_slice(&master).ok()?;
    let nonce = aes_gcm::Nonce::try_from(nonce).ok()?;
    let plain = aes.decrypt(&nonce, cipher).ok()?;
    String::from_utf8(plain).ok()
}

fn display_percent(msg: &str) -> Option<f64> {
    let lower = msg.to_ascii_lowercase();
    let i = lower.find("used ")?;
    let rest = &lower[i + 5..];
    let end = rest.find('%')?;
    rest[..end].trim().parse().ok()
}

fn parse_summary(s: &Value, snap: &mut ProviderSnapshot) -> CursorPlan {
    let percent = |message: &str, number: &str| text(s, message).and_then(display_percent).or_else(|| num(s, number));
    let plan = CursorPlan {
        used: num(s, "/individualUsage/plan/used"),
        limit: num(s, "/individualUsage/plan/limit"),
        percent: percent("/autoModelSelectedDisplayMessage", "/individualUsage/plan/autoPercentUsed"),
        api_percent: percent("/namedModelSelectedDisplayMessage", "/individualUsage/plan/apiPercentUsed"),
        on_demand_enabled: s.pointer("/individualUsage/onDemand/enabled").and_then(Value::as_bool),
        on_demand_used: num(s, "/individualUsage/onDemand/used").map(|c| c / 100.0),
        analytics: None,
    };
    snap.add_window("Plan", plan.bar_percent(), time(s, "/billingCycleEnd"));
    snap.plan = text(s, "/membershipType").map(util::capitalize);
    plan
}

fn parse_analytics(a: &Value, today_ms: i64) -> Option<CursorAnalytics> {
    a.get("dailyMetrics")?.as_array()?;
    let days = || items(a, "/dailyMetrics");
    let sum = |path: &str| days().map(|d| num(d, path).map(|_| count(d, path))).sum::<Option<u64>>();
    let today = days().filter(|d| num(d, "/date").map(|x| x as i64) == Some(today_ms));
    let mut models: BTreeMap<&str, u64> = BTreeMap::new();
    for m in days().flat_map(|d| items(d, "/modelUsage")) {
        if let Some(name) = text(m, "/name") {
            *models.entry(name).or_default() += count(m, "/count");
        }
    }
    let total: u64 = models.values().sum();
    let top = models.into_iter().max_by_key(|(_, c)| *c);
    Some(CursorAnalytics {
        edits_30d: sum("/totalApplies"),
        edits_today: today.filter_map(|d| num(d, "/totalApplies").map(|_| count(d, "/totalApplies"))).last(),
        top_pct: top.map_or(0, |(_, c)| (c as f64 * 100.0 / total.max(1) as f64).round() as u32),
        top_model: top.map(|(name, _)| name.to_string()),
        lines: sum("/acceptedLinesAdded"),
    })
}

pub fn read(snap: &mut ProviderSnapshot, previous: Option<&ProviderSnapshot>) -> Fetched {
    let db = cursor_dir().map(|d| d.join(r"User\globalStorage\state.vscdb")).filter(|d| d.is_file()).ok_or(ProviderStatus::NotInstalled)?;
    let (stored, email) = read_state(&db).ok_or(ProviderStatus::SignedOut)?;
    snap.account = email;
    let token = unprotect_safe_storage(&stored).ok_or_else(|| ProviderStatus::Error("cannot read Cursor sign-in".into()))?;
    let claims = util::jwt_payload(&token).unwrap_or_default();
    let user = text(&claims, "/sub").ok_or(ProviderStatus::SignedOut)?;
    let cookie = format!("WorkosCursorSessionToken={}", super::http::url_encode(&format!("{user}::{token}")));
    let headers = [("Cookie", cookie.as_str()), ("Origin", "https://cursor.com")];
    let json = util::fetch_json(SUMMARY_URL, &token, &headers)?;
    json.get("individualUsage").ok_or_else(util::unrecognised)?;
    let mut plan = parse_summary(&json, snap);
    let now = Utc::now();
    let today_ms = now.date_naive().and_time(NaiveTime::MIN).and_utc().timestamp_millis();
    plan.analytics = util::fetch_json(ANALYTICS_URL, &token, &headers)
        .ok()
        .and_then(|a| parse_analytics(&a, today_ms))
        .or_else(|| previous?.details.cursor.as_ref()?.analytics.clone());
    snap.details.cursor = Some(plan);
    Ok(Some(now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn summary() {
        let s = json!({
            "membershipType": "pro",
            "billingCycleEnd": "2027-01-01T00:00:00Z",
            "autoModelSelectedDisplayMessage": "You've used 37% of your included usage",
            "individualUsage": {"plan": {"used": 500, "limit": 2000, "apiPercentUsed": 12.5},
                                "onDemand": {"enabled": true, "used": 250}}
        });
        let mut snap = ProviderSnapshot::new(crate::model::ProviderId::Cursor, ProviderStatus::Ok);
        let d = parse_summary(&s, &mut snap);
        let w = snap.windows;
        assert_eq!(w.len(), 1);
        assert_eq!((w[0].label.as_str(), w[0].used_pct), ("Plan", 37.0));
        assert_eq!(d.api_percent, Some(12.5));
        assert_eq!((d.on_demand_enabled, d.on_demand_used), (Some(true), Some(2.5)));
        assert_eq!((d.used, d.limit), (Some(500.0), Some(2000.0)));
        assert_eq!(snap.plan.as_deref(), Some("Pro"));
    }

    #[test]
    fn analytics() {
        let a = json!({"dailyMetrics": [
            {"date": 1000, "totalApplies": 4, "acceptedLinesAdded": 30, "modelUsage": [{"name": "claude-4-sonnet", "count": 3}, {"name": "gpt-5", "count": 1}]},
            {"date": 2000, "totalApplies": 6, "acceptedLinesAdded": 70, "modelUsage": [{"name": "claude-4-sonnet", "count": 3}]}
        ]});
        let x = parse_analytics(&a, 2000).unwrap();
        assert_eq!((x.edits_30d, x.edits_today, x.lines), (Some(10), Some(6), Some(100)));
        assert_eq!((x.top_model.as_deref(), x.top_pct), (Some("claude-4-sonnet"), 86));
    }

    #[test]
    fn plain_token_passes_through() {
        assert_eq!(unprotect_safe_storage("abc").as_deref(), Some("abc"));
    }
}
