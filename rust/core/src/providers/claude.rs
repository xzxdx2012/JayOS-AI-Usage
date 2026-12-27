use std::path::Path;
use std::time::{Duration, Instant};

use chrono::Utc;
use serde_json::Value;

use super::util::{self, first_num, first_text, flag, num, text, time};
use super::{Failure, Fetched, Provider, http};
use crate::details::{CloudCredit, Overage, OverageState};
use crate::model::{ProviderId, ProviderSnapshot, ProviderStatus, UsageWindow};

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const PROFILE_URL: &str = "https://api.anthropic.com/api/oauth/profile";
const BETA: (&str, &str) = ("anthropic-beta", "oauth-2025-04-20");

#[derive(Default)]
pub struct Claude {
    unchanged: u32,
    backoff: Option<(Instant, Failure)>,
    failures: u32,
    token: Option<u64>,
    profile: Option<(u64, Option<String>)>,
    renewed: Option<Instant>,
}

const EXPIRED: &str = "Sign-in expired — open Claude Code to renew it";
const RENEW_AGAIN: Duration = Duration::from_secs(20 * 60);
const RENEW_LIMIT: Duration = Duration::from_secs(90);

fn run_renewal() -> bool {
    if cfg!(test) {
        return false;
    }
    let Some(exe) = util::which("claude") else { return false };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["-p", "/usage", "--output-format", "json", "--setting-sources=", "--strict-mcp-config", "--no-session-persistence"])
        .current_dir(std::env::temp_dir())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    matches!(util::run_hidden(&mut cmd, RENEW_LIMIT), Some((Ok(Some(s)), ..)) if s.success())
}

struct Credential {
    token: String,
    expires_ms: i64,
    plan: Option<String>,
}

impl Credential {
    fn read(path: &Path) -> Option<Credential> {
        let j: Value = crate::files::read_json(path)?;
        Some(Credential {
            token: text(&j, "/claudeAiOauth/accessToken")?.to_string(),
            expires_ms: num(&j, "/claudeAiOauth/expiresAt").unwrap_or(0.0) as i64,
            plan: text(&j, "/claudeAiOauth/subscriptionType").map(|s| util::capitalize(&s.to_ascii_lowercase())),
        })
    }

    fn valid(&self, now_ms: i64) -> bool {
        self.expires_ms == 0 || self.expires_ms > now_ms
    }
}

const WEEKLY_SPECS: &[(&str, &str, &[&str])] = &[
    ("seven_day_opus", "Opus week", &["opus"]),
    ("seven_day_sonnet", "Sonnet week", &["sonnet"]),
    ("seven_day_fable", "Fable week", &["fable"]),
    ("seven_day_oauth_apps", "Apps week", &["oauthapps", "oauth"]),
    ("seven_day_cowork", "Cowork week", &["cowork"]),
];

fn key(s: &str) -> String {
    s.to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

const LIMIT_NAMES: [&str; 10] = [
    "/display_name",
    "/name",
    "/limit_name",
    "/limit_id",
    "/scope/display_name",
    "/scope/name",
    "/scope/type",
    "/scope/model/display_name",
    "/scope/model/name",
    "/scope/application/name",
];

fn parse_usage(resp: &Value, snap: &mut ProviderSnapshot) {
    let percent = |o: &Value| first_num(o, &["/utilization", "/percent", "/used_percent"]);
    for (field, label) in [("five_hour", "5h"), ("seven_day", "Week")] {
        if let Some(o) = resp.get(field) {
            snap.add_window(label, percent(o), time(o, "/resets_at"));
        }
    }
    for (field, label, names) in WEEKLY_SPECS {
        let named = |limit: &&Value| {
            let mut found = LIMIT_NAMES.iter().filter_map(|p| text(limit, p)).map(key);
            found.any(|n| names.iter().any(|m| n.ends_with(m)))
        };
        let direct = resp.get(*field).filter(|o| o.is_object());
        let Some(o) = direct.or_else(|| util::items(resp, "/limits").find(named)) else { continue };
        let used = percent(o);
        if used.is_none() && matches!(*field, "seven_day_opus" | "seven_day_fable") {
            snap.details.unavailable.push(label.to_string());
        }
        snap.add_window(label, used, time(o, "/resets_at"));
    }

    snap.details.overage = resp.get("extra_usage").and_then(|ex| {
        let unit = 10f64.powf(num(ex, "/decimal_places").unwrap_or(2.0));
        let state = match text(ex, "/disabled_reason") {
            _ if flag(ex, "/is_enabled") => OverageState::On,
            Some("out_of_credits") => OverageState::UsedUp,
            _ => OverageState::Off,
        };
        let used = num(ex, "/used_credits").unwrap_or(0.0) / unit;
        let limit = num(ex, "/monthly_limit").filter(|l| *l > 0.0).map(|l| l / unit);
        let left = first_num(resp, &["/spend/balance/amount_minor", "/spend/balance/credits/amount_minor"]).map(|b| b / unit);
        let currency = text(ex, "/currency").unwrap_or("USD").to_string();
        (state == OverageState::On || used > 0.0).then_some(Overage { used, limit, left, currency, state })
    });

    let other = |k: &str| !k.starts_with("seven_day") && !matches!(k, "five_hour" | "extra_usage" | "spend" | "limits");
    let credit = |v: &Value| {
        let limit = num(v, "/limit_dollars").filter(|l| *l > 0.0)?;
        Some(CloudCredit { left: num(v, "/remaining_dollars")?, limit, expires_at: time(v, "/resets_at") })
    };
    let mut credits = resp.as_object().into_iter().flatten().filter(|(k, _)| other(k)).filter_map(|(_, v)| credit(v));
    snap.details.cloud_credit = credits.next().filter(|c| c.expires_at.is_none_or(|t| t > Utc::now()));
}

fn profile_account(token: &str) -> Option<String> {
    let profile = util::fetch_json(PROFILE_URL, token, &[BETA]).ok()?;
    first_text(&profile, &["/email", "/account/email", "/user/email"]).map(String::from)
}

impl Claude {
    fn may_renew(&mut self, now: Instant) -> bool {
        let ok = self.renewed.is_none_or(|t| now.duration_since(t) >= RENEW_AGAIN);
        if ok {
            self.renewed = Some(now);
        }
        ok
    }

    fn signed_in_with(&mut self, token: u64) {
        let refused = self.backoff.as_ref().is_some_and(|b| b.1.0 == ProviderStatus::SignedOut);
        if refused && self.token != Some(token) {
            self.backoff = None;
            self.failures = 0;
        }
        self.token = Some(token);
    }

    fn settle(&mut self, reply: Result<http::Reply, String>) -> Result<Value, Failure> {
        let r = reply.inspect_err(|_| self.unchanged = 0).map_err(ProviderStatus::Error)?;
        if r.ok() {
            self.failures = 0;
            self.backoff = None;
            return Ok(r.json);
        }
        let mut failure = Failure::from(util::refusal(&r));
        let (secs, held) = if r.status == 429 {
            (r.retry_after.unwrap_or(0).max(900), ProviderStatus::Error("rate limited, waiting".into()).into())
        } else {
            if failure.0 == ProviderStatus::SignedOut {
                failure.1 = Some(EXPIRED.into());
            }
            self.failures += 1;
            self.unchanged = 0;
            (60 << self.failures.min(4), failure.clone())
        };
        self.backoff = Some((Instant::now() + Duration::from_secs(secs), held));
        Err(failure)
    }
}

impl Provider for Claude {
    fn id(&self) -> ProviderId {
        ProviderId::Claude
    }

    fn every(&self) -> u64 {
        match self.unchanged {
            0 => 180,
            1 => 300,
            _ => 900,
        }
    }

    fn read(&mut self, snap: &mut ProviderSnapshot, previous: Option<&ProviderSnapshot>) -> Fetched {
        let dir = crate::paths::claude_dir();
        let credential = || Credential::read(&dir.join(".credentials.json"));
        let usable = |c: &Credential| c.valid(Utc::now().timestamp_millis());
        snap.local = crate::stats::claude();
        let mut cred = credential().ok_or_else(|| util::signed_out(dir.is_dir() || util::which("claude").is_some()))?;
        let expired = || (ProviderStatus::SignedOut, Some(EXPIRED.to_string()));
        if !usable(&cred) && self.may_renew(Instant::now()) && run_renewal() {
            cred = credential().ok_or_else(expired)?;
        }
        snap.plan = cred.plan.take();
        if !usable(&cred) {
            return Err(expired());
        }

        let token = util::hash_of(&cred.token);
        self.signed_in_with(token);
        if let Some((_, held)) = self.backoff.as_ref().filter(|b| Instant::now() < b.0) {
            return Err(held.clone());
        }
        let json = self.settle(http::signed_get(USAGE_URL, &cred.token, &[BETA]))?;
        parse_usage(&json, snap);
        let same = previous.is_some_and(|p| !p.stale && same_windows(&p.windows, &snap.windows));
        self.unchanged = if same { self.unchanged + 1 } else { 0 };
        if self.profile.as_ref().is_none_or(|p| p.0 != token || p.1.is_none()) {
            self.profile = Some((token, profile_account(&cred.token)));
        }
        snap.account = self.profile.as_ref().and_then(|p| p.1.clone());
        Ok(Some(Utc::now()))
    }
}

fn same_windows(a: &[UsageWindow], b: &[UsageWindow]) -> bool {
    let near = |a: &UsageWindow, b: &UsageWindow| match (a.resets_at, b.resets_at) {
        (Some(x), Some(y)) => (x - y).num_seconds().abs() < 60,
        (x, y) => x == y,
    };
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.label == b.label && a.used_pct == b.used_pct && near(a, b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_jittering_reset_time_is_still_the_same_reading() {
        let at = |pct: f32, secs: i64| vec![UsageWindow { label: "5h".into(), used_pct: pct, resets_at: chrono::DateTime::from_timestamp(secs, 5) }];
        assert!(same_windows(&at(10.0, 1000), &at(10.0, 1030)));
        assert!(!same_windows(&at(10.0, 1000), &at(11.0, 1000)) && !same_windows(&at(10.0, 1000), &at(10.0, 9000)) && !same_windows(&at(10.0, 1000), &[]));
    }

    #[test]
    fn an_expired_sign_in_is_renewed_now_and_then() {
        let c = |ms| Credential { token: "t".into(), expires_ms: ms, plan: None };
        assert!(c(300).valid(200) && c(0).valid(200) && !c(100).valid(200));
        assert!(!c(300).valid(300), "expired");
        let mut p = Claude::default();
        let t = Instant::now();
        assert!(p.may_renew(t));
        assert!(!p.may_renew(t + Duration::from_secs(60)));
        assert!(p.may_renew(t + RENEW_AGAIN));
    }

    #[test]
    fn a_failure_is_held_as_itself_and_a_dead_network_is_not_held() {
        let reply = |status| Ok(http::Reply { status, json: json!({"five_hour": {}}), retry_after: None });
        let error = |m: &str| (ProviderStatus::Error(m.into()), None);
        let held = |p: &Claude| p.backoff.as_ref().map(|b| (b.0.saturating_duration_since(Instant::now()).as_secs(), b.1.clone()));
        let mut p = Claude { unchanged: 5, ..Default::default() };
        p.signed_in_with(1);
        assert_eq!(p.settle(Err("timed out".into())), Err(error("timed out")));
        assert_eq!((held(&p), p.every()), (None, 180));

        p.unchanged = 5;
        let expired = (ProviderStatus::SignedOut, Some(EXPIRED.to_string()));
        assert_eq!(p.settle(reply(401)), Err(expired.clone()));
        assert!(matches!(held(&p), Some((118..=120, h)) if h == expired));
        assert_eq!(p.every(), 180);
        p.signed_in_with(1);
        assert!(p.backoff.is_some(), "the refused sign-in is still the same");
        p.signed_in_with(2);
        assert_eq!((held(&p), p.failures), (None, 0), "a new sign-in is tried at once");
        p.failures = 1;
        assert_eq!(p.settle(reply(503)), Err(error("server error 503")));
        assert!(matches!(held(&p), Some((238..=240, h)) if h == error("server error 503")));

        p.unchanged = 5;
        assert_eq!(p.settle(reply(429)), Err(error("rate limited")));
        assert!(matches!(held(&p), Some((898..=900, h)) if h == error("rate limited, waiting")));
        p.signed_in_with(3);
        assert!(p.backoff.is_some(), "a rate limit outlives a new sign-in");
        assert_eq!(p.every(), 900);

        assert_eq!(p.settle(reply(200)), Ok(json!({"five_hour": {}})));
        assert_eq!((held(&p), p.failures), (None, 0));
    }

    #[test]
    fn parses_windows_limits_and_credits() {
        let parsed = |v: Value| {
            let mut snap = ProviderSnapshot::new(ProviderId::Claude, ProviderStatus::Ok);
            parse_usage(&v, &mut snap);
            (snap.windows, snap.details)
        };
        let (w, details) = parsed(json!({
            "five_hour": {"utilization": 42.5, "resets_at": "2026-12-20T15:00:00Z"},
            "seven_day": {"utilization": 10.0, "resets_at": "2026-12-25T00:00:00Z"},
            "seven_day_opus": null,
            "seven_day_fable": {"utilization": null},
            "limits": [{"kind":"weekly","percent": 33, "resets_at":"2026-12-25T00:00:00Z",
                        "scope": {"model": {"display_name": "Claude Sonnet"}}}],
            "extra_usage": {"is_enabled": true, "monthly_limit": 2000, "used_credits": 500},
            "iguana_necktie": {"limit_dollars": 100.0, "remaining_dollars": 75.0, "resets_at": "2099-12-31T00:00:00Z"},
            "spend": {"used": {"amount_minor": 0}}
        }));
        let labels: Vec<_> = w.iter().map(|x| x.label.as_str()).collect();
        assert_eq!(labels, ["5h", "Week", "Sonnet week"]);
        assert_eq!(w[0].used_pct, 42.5);
        assert_eq!(w[2].used_pct, 33.0);
        assert_eq!(details.unavailable, ["Fable week"]);
        let o = details.overage.unwrap();
        assert_eq!((o.used, o.limit, o.left, o.currency.as_str(), o.state), (5.0, Some(20.0), None, "USD", OverageState::On));
        let c = details.cloud_credit.unwrap();
        assert_eq!((c.left, c.limit), (75.0, 100.0));
        let old = parsed(json!({"x": {"limit_dollars": 100.0, "remaining_dollars": 75.0, "resets_at": "2001-01-01T00:00:00Z"}}));
        assert!(old.1.cloud_credit.is_none());

        let extra = |ex: Value, balance: Value| parsed(json!({"extra_usage": ex, "spend": {"balance": balance}})).1.overage;
        let bought = json!({"is_enabled": false, "monthly_limit": 4000, "used_credits": 2051.0, "currency": "USD", "decimal_places": 2, "disabled_reason": "out_of_credits"});
        let o = extra(bought, Value::Null).unwrap();
        assert_eq!((o.used, o.limit, o.left, o.state), (20.51, Some(40.0), None, OverageState::UsedUp));
        assert_eq!(extra(json!({"is_enabled": false, "used_credits": 100}), Value::Null).unwrap().state, OverageState::Off);
        let o = extra(json!({"is_enabled": true, "monthly_limit": null, "used_credits": 0}), json!({"amount_minor": 1230})).unwrap();
        assert_eq!((o.used, o.limit, o.left), (0.0, None, Some(12.3)));
        assert!(extra(json!({"is_enabled": false, "monthly_limit": null, "used_credits": null}), Value::Null).is_none(), "never bought");
    }

    #[test]
    fn reads_fixture_credential() {
        let dir = crate::files::Temp::new("claude");
        let p = dir.join(".credentials.json");
        std::fs::write(&p, r#"{"claudeAiOauth":{"accessToken":"t-fixture","expiresAt":4102444800000,"subscriptionType":"max"}}"#).unwrap();
        let c = Credential::read(&p).unwrap();
        assert_eq!(c.expires_ms, 4102444800000);
        assert_eq!(c.plan.as_deref(), Some("Max"));
    }
}
