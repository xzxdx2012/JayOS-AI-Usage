use serde_json::Value;

use super::Fetched;
use super::util::{self, count, flag, num, text, time};
use crate::details::Credits;
use crate::model::{Money, ProviderSnapshot};

const USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";

fn plan_name(s: &str) -> String {
    match s.to_ascii_lowercase().as_str() {
        "prolite" => "Pro Lite".into(),
        other => other.split(['_', '-', ' ']).filter(|w| !w.is_empty()).map(util::capitalize).collect::<Vec<_>>().join(" "),
    }
}

fn signed_plan(auth: &Value) -> Option<String> {
    let claims = util::jwt_payload(text(auth, "/tokens/id_token")?)?;
    text(&claims, "/https:~1~1api.openai.com~1auth/chatgpt_plan_type").map(plan_name)
}

fn parse_usage(v: &Value, snap: &mut ProviderSnapshot) {
    for (secs, label) in [(18000.0, "5h"), (604800.0, "Week")] {
        let windows = ["/rate_limit/primary_window", "/rate_limit/secondary_window"].iter().filter_map(|p| v.pointer(p));
        if let Some(w) = windows.into_iter().find(|w| num(w, "/limit_window_seconds") == Some(secs)) {
            snap.add_window(label, num(w, "/used_percent"), time(w, "/reset_at"));
        }
    }
    if let Some(plan) = text(v, "/plan_type") {
        snap.plan = Some(plan_name(plan));
    }
    let resets = "/rate_limit_reset_credits/available_count";
    snap.details.resets_available = num(v, resets).map(|_| count(v, resets) as u32);
    let (has, unlimited) = (flag(v, "/credits/has_credits"), flag(v, "/credits/unlimited"));
    let balance = num(v, "/credits/balance");
    snap.balance = balance.filter(|_| has).map(|amount| Money { amount, currency: "credits".into() });
    let balance = balance.unwrap_or(0.0);
    snap.details.credits = (unlimited || has || balance > 0.0).then_some(Credits { balance, unlimited, reference: None });
}

pub fn read(snap: &mut ProviderSnapshot, _: Option<&ProviderSnapshot>) -> Fetched {
    let dir = crate::paths::codex_dir();
    snap.local = crate::stats::codex();
    let auth: Value = crate::files::read_json(&dir.join("auth.json")).unwrap_or_default();
    let Some(token) = util::first_text(&auth, &["/tokens/access_token", "/access_token"]) else {
        return Err(util::signed_out(dir.is_dir() || util::which("codex").is_some()).into());
    };
    snap.plan = signed_plan(&auth);
    let mut headers = vec![("originator", "codex_cli_rs"), ("Accept", "application/json")];
    headers.extend(util::first_text(&auth, &["/account_id", "/tokens/account_id"]).map(|a| ("chatgpt-account-id", a)));
    let json = util::fetch_json(USAGE_URL, token, &headers)?;
    json.get("rate_limit").ok_or_else(util::unrecognised)?;
    parse_usage(&json, snap);
    Ok(Some(chrono::Utc::now()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ProviderId, ProviderStatus};
    use serde_json::json;

    fn parsed(v: Value) -> ProviderSnapshot {
        let mut snap = ProviderSnapshot::new(ProviderId::Codex, ProviderStatus::Ok);
        parse_usage(&v, &mut snap);
        snap
    }

    #[test]
    fn parses_usage() {
        let s = parsed(json!({
            "plan_type": "plus",
            "rate_limit": {
                "primary_window": {"used_percent": 12, "limit_window_seconds": 604800, "reset_at": 1797760800},
                "secondary_window": {"used_percent": 55.5, "limit_window_seconds": 18000, "reset_at": 1797700000}
            },
            "credits": {"has_credits": true, "unlimited": false, "balance": "1234.5"}
        }));
        let windows: Vec<_> = s.windows.iter().map(|w| (w.label.as_str(), w.used_pct)).collect();
        assert_eq!(windows, [("5h", 55.5), ("Week", 12.0)]);
        assert_eq!((s.balance.unwrap().amount, s.plan.as_deref()), (1234.5, Some("Plus")));
        assert_eq!(s.details.resets_available, None);
        assert_eq!(s.details.credits, Some(Credits { balance: 1234.5, unlimited: false, reference: None }));
        let s = parsed(json!({"rate_limit_reset_credits": {"available_count": 2}, "credits": {"has_credits": true, "unlimited": true}}));
        assert_eq!(s.details.resets_available, Some(2));
        assert!(s.details.credits.unwrap().unlimited);
    }

    #[test]
    fn plan_in_the_sign_in() {
        use base64::Engine;
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(br#"{"https://api.openai.com/auth":{"chatgpt_plan_type":"pro"}}"#);
        let v = json!({"tokens": {"access_token": "t", "account_id": "acc", "id_token": format!("h.{payload}.s")}});
        assert_eq!(signed_plan(&v).as_deref(), Some("Pro"));
    }
}
