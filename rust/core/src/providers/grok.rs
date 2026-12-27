use std::path::PathBuf;

use chrono::Utc;
use serde_json::Value;

use super::Fetched;
use super::util::{self, first_num, first_text, num, text, time};
use crate::model::{Money, ProviderSnapshot, ProviderStatus};

const BILLING_URL: &str = "https://cli-chat-proxy.grok.com/v1/billing?format=credits";

fn auth_path() -> PathBuf {
    std::env::var_os("GROK_HOME").map(PathBuf::from).unwrap_or_else(|| crate::paths::home().join(".grok")).join("auth.json")
}

fn entry_token(e: &Value) -> Option<&str> {
    let live = time(e, "/expires_at").is_none_or(|t| t > Utc::now());
    first_text(e, &["/key", "/access_token", "/tokens/access_token"]).filter(|_| live)
}

fn pick_token(auth: &Value) -> Option<&str> {
    let (preferred, others): (Vec<_>, Vec<_>) = auth.as_object()?.iter().partition(|(k, _)| k.starts_with("https://auth.x.ai::"));
    preferred.iter().chain(&others).find_map(|(_, v)| entry_token(v)).or_else(|| entry_token(auth))
}

fn parse_billing(v: &Value, snap: &mut ProviderSnapshot) {
    snap.add_window("Credits", num(v, "/config/creditUsagePercent"), time(v, "/config/currentPeriod/end"));
    let prepaid = v.pointer("/config/prepaidBalance").or_else(|| v.get("prepaidBalance")).unwrap_or(&Value::Null);
    let currency = text(prepaid, "/currency").unwrap_or("USD").to_string();
    snap.balance = first_num(prepaid, &["", "/val", "/amount"]).filter(|x| *x > 0.0).map(|amount| Money { amount, currency });
    snap.plan = first_text(v, &["/product", "/config/product", "/config/plan", "/plan", "/planType"]).map(String::from);
}

pub fn read(snap: &mut ProviderSnapshot, _: Option<&ProviderSnapshot>) -> Fetched {
    let signed_out = || util::signed_out(util::which("grok").is_some());
    let path = auth_path();
    if !path.is_file() {
        snap.status = signed_out();
        return Ok(None);
    }
    let auth: Value = crate::files::read_json(&path).unwrap_or_default();
    let token = pick_token(&auth).ok_or_else(signed_out)?;
    let headers = [("x-xai-token-auth", "xai-grok-cli"), ("Accept", "application/json")];
    let json = util::fetch_json(BILLING_URL, token, &headers).map_err(|status| if status == ProviderStatus::SignedOut { signed_out() } else { status })?;
    json.get("config").ok_or_else(util::unrecognised)?;
    parse_billing(&json, snap);
    Ok(Some(Utc::now()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProviderId;
    use serde_json::json;

    #[test]
    fn token_preference_and_expiry() {
        let auth = json!({
            "other": {"key": "fallback"},
            "https://auth.x.ai::abc": {"key": "old", "expires_at": "2000-01-01T00:00:00Z"},
            "https://auth.x.ai::def": {"tokens": {"access_token": "good"}}
        });
        assert_eq!(pick_token(&auth), Some("good"));
    }

    #[test]
    fn billing() {
        let v = json!({"config": {"creditUsagePercent": 61.2, "currentPeriod": {"end": "2026-12-27T00:00:00Z"}, "product": "SuperGrok"}});
        let mut s = ProviderSnapshot::new(ProviderId::Grok, ProviderStatus::Ok);
        parse_billing(&v, &mut s);
        assert_eq!(s.windows[0].used_pct, 61.2);
        assert!(s.balance.is_none());
        assert_eq!(s.plan.as_deref(), Some("SuperGrok"));
        parse_billing(&json!({"config": {"prepaidBalance": {"val": "3.5"}}}), &mut s);
        assert_eq!(s.balance, Some(Money { amount: 3.5, currency: "USD".into() }));
    }
}
