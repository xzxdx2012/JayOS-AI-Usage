use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use chrono::Utc;
use serde_json::Value;

use super::Fetched;
use super::util::{self, first_num, first_text, flag, time};
use crate::model::{ProviderSnapshot, ProviderStatus};

fn refused(message: &str) -> ProviderStatus {
    let lower = message.to_ascii_lowercase();
    if ["sign in", "signed in", "log in", "logged in", "login", "unauthenticated", "not authenticated", "unauthorized"].iter().any(|k| lower.contains(k)) {
        return ProviderStatus::SignedOut;
    }
    let line = message.lines().map(|l| l.trim().trim_start_matches("Error: ")).find(|l| !l.is_empty() && !l.contains('\u{fffd}')).unwrap_or("agy failed");
    ProviderStatus::Error(line.chars().take(100).collect())
}

fn run_agy(exe: &Path) -> Result<String, ProviderStatus> {
    let mut cmd = Command::new(exe);
    cmd.args(["usage", "--json"]).stdout(Stdio::piped()).stderr(Stdio::piped());
    let failed = |why: &str| ProviderStatus::Error(why.into());
    let (status, output, complaint) = util::run_hidden(&mut cmd, Duration::from_secs(20)).ok_or_else(|| failed("cannot start agy"))?;
    match status {
        Ok(Some(s)) if s.success() => Ok(output()),
        Ok(Some(_)) => Err(refused(&complaint())),
        Ok(None) => Err(failed("agy timed out")),
        Err(_) => Err(failed("agy failed")),
    }
}

fn pretty_label(raw: &str) -> String {
    let l = raw.to_ascii_lowercase();
    let (prefix, rest) = l.split_once('-').unwrap_or(("", &l));
    let period = match rest {
        "5h" | "five-hour" | "five_hour" | "5-hour" => Some("5h"),
        "weekly" | "week" | "7d" => Some("week"),
        "daily" | "day" => Some("day"),
        _ => None,
    };
    match period {
        Some(p) if prefix.is_empty() || prefix == "gemini" => util::capitalize(p),
        Some(p) if prefix == "3p" => format!("Claude/GPT {p}"),
        Some(p) => format!("{} {p}", util::capitalize(prefix)),
        None => raw.to_string(),
    }
}

fn collect(v: &Value, hint: &str, snap: &mut ProviderSnapshot, depth: u32) {
    let left = ["/remaining_fraction", "/remainingFraction", "/remaining/remaining_fraction", "/remaining/remainingFraction"];
    if let Some(left) = first_num(v, &left) {
        let label = pretty_label(first_text(v, &["/id", "/bucket_id", "/bucketId", "/display_name", "/displayName", "/label", "/name"]).unwrap_or(hint));
        if !flag(v, "/disabled") && !snap.windows.iter().any(|w| w.label == label) {
            let delay = || {
                let secs = first_num(v, &["/reset_in_seconds", "/resetInSeconds"])?;
                Utc::now().checked_add_signed(chrono::Duration::try_seconds(secs as i64)?)
            };
            let reset = time(v, "/reset_time").or_else(|| time(v, "/resetTime")).or_else(delay);
            snap.add_window(&label, Some((1.0 - left) * 100.0), reset);
        }
    } else if depth < 8 {
        for (key, child) in v.as_object().into_iter().flatten() {
            collect(child, key, snap, depth + 1);
        }
        for child in util::items(v, "") {
            collect(child, hint, snap, depth + 1);
        }
    }
}

fn parse_usage(v: &Value, snap: &mut ProviderSnapshot) {
    let root = ["/command/data", "/data", "/quota"].iter().find_map(|p| v.pointer(p)).unwrap_or(v);
    collect(root, "Quota", snap, 0);
}

pub fn read(snap: &mut ProviderSnapshot, _: Option<&ProviderSnapshot>) -> Fetched {
    let agy = util::which("agy").ok_or(ProviderStatus::NotInstalled)?;
    let output = run_agy(&agy)?;
    let v: Value = output
        .find('{')
        .and_then(|i| serde_json::from_str(&output[i..]).ok())
        .ok_or_else(|| ProviderStatus::Error("unrecognised agy output".into()))?;
    if let Some(m) = first_text(&v, &["/error/message", "/error"]) {
        return Err(refused(m).into());
    }
    parse_usage(&v, snap);
    snap.plan = first_text(&v, &["/plan", "/tier", "/command/data/plan"]).map(String::from);
    Ok(Some(Utc::now()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ProviderId, UsageWindow};
    use serde_json::json;

    fn windows(v: Value) -> Vec<UsageWindow> {
        let mut snap = ProviderSnapshot::new(ProviderId::Antigravity, ProviderStatus::Ok);
        parse_usage(&v, &mut snap);
        snap.windows
    }

    #[test]
    fn usage_groups_snake_and_camel() {
        let v = json!({"command": {"name": "usage", "data": {"groups": [
            {"name": "Gemini", "buckets": [
                {"id": "gemini-5h", "remaining": {"remainingFraction": 0.6}, "resetTime": "2026-12-20T20:00:00Z"},
                {"id": "gemini-weekly", "remaining_fraction": 0.9, "reset_in_seconds": 3600}
            ]},
            {"name": "Claude", "buckets": [{"bucket_id": "claude-weekly", "remainingFraction": 1.0, "disabled": true}]}
        ]}}});
        let w = windows(v);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].label, "5h");
        assert!((w[0].used_pct - 40.0).abs() < 0.01);
        assert_eq!(w[1].label, "Week");
        assert!(w[1].resets_at.is_some());
    }

    #[test]
    fn an_absurd_reset_delay_is_dropped() {
        for delay in [json!("Infinity"), json!(1e13), json!(i64::MAX)] {
            let w = windows(json!({"remainingFraction": 0.5, "resetInSeconds": delay}));
            assert_eq!((w.len(), w[0].used_pct, w[0].resets_at), (1, 50.0, None));
        }
    }

    #[test]
    fn both_model_groups_are_kept() {
        let bucket = |id: &str, name: &str, left: f64| json!({"id": id, "name": name, "window": "x", "remaining_fraction": left, "reset_time": "2026-12-28T00:00:00Z", "description": ""});
        let v = json!({"command": {"name": "usage", "data": {"groups": [
            {"name": "Gemini Models", "description": "", "buckets": [bucket("gemini-weekly", "Weekly Limit", 0.8), bucket("gemini-5h", "Five Hour Limit", 0.5)]},
            {"name": "Claude and GPT models", "description": "", "buckets": [bucket("3p-weekly", "Weekly Limit", 0.25), bucket("3p-5h", "Five Hour Limit", 1.0), {"id": "3p-x", "name": "no data"}]}
        ]}}});
        let got: Vec<(String, i64)> = windows(v).into_iter().map(|w| (w.label, w.used_pct.round() as i64)).collect();
        let want = [("Week", 20), ("5h", 50), ("Claude/GPT week", 75), ("Claude/GPT 5h", 0)];
        assert_eq!(got, want.map(|(l, p)| (l.to_string(), p)));
    }

    #[test]
    fn a_missing_sign_in_is_no_error() {
        assert_eq!(refused("Error: Please sign in to view account usage. Launch the CLI without arguments to sign in.\r\n"), ProviderStatus::SignedOut);
        assert_eq!(refused("\r\nError: no network\r\nmore"), ProviderStatus::Error("no network".into()));
        assert_eq!(refused("Error: certificate signed by unknown authority"), ProviderStatus::Error("certificate signed by unknown authority".into()));
        assert_eq!(refused("'node' \u{fffd}\u{fffd}"), ProviderStatus::Error("agy failed".into()));
        assert_eq!(refused(""), ProviderStatus::Error("agy failed".into()));
    }

    #[test]
    fn statusline_quota_map() {
        let v = json!({"quota": {"claude-weekly": {"remaining_fraction": 0.5}}});
        let w = windows(v);
        assert_eq!(w[0].label, "Claude week");
        assert_eq!(w[0].used_pct, 50.0);
    }
}
