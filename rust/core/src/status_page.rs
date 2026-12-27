use serde_json::Value;

use crate::model::ProviderId;
use crate::providers::util::{items, text};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Indicator {
    None,
    Maintenance,
    Minor,
    Major,
    Critical,
}

impl Indicator {
    fn from_str(s: &str) -> Indicator {
        match s {
            "minor" => Indicator::Minor,
            "major" => Indicator::Major,
            "critical" => Indicator::Critical,
            "maintenance" => Indicator::Maintenance,
            _ => Indicator::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageStatus {
    pub indicator: Indicator,
    pub description: String,
    pub incident: Option<String>,
    pub url: String,
}

pub fn page(id: ProviderId) -> Option<&'static str> {
    match id {
        ProviderId::Claude => Some("https://status.claude.com"),
        ProviderId::Codex => Some("https://status.openai.com"),
        ProviderId::Cursor => Some("https://status.cursor.com"),
        _ => None,
    }
}

fn relevant(i: &Value) -> bool {
    let name = text(i, "/name").unwrap_or("").to_lowercase();
    let mut texts: Vec<String> = items(i, "/components").filter_map(|c| text(c, "/name")).map(str::to_lowercase).collect();
    if texts.is_empty() {
        texts.push(name.clone());
    }
    let mobile = |t: &String| t.split(|c: char| !c.is_alphanumeric()).any(|w| ["ios", "android", "mobile", "iphone"].contains(&w));
    !(texts.iter().all(mobile) || ["ios app", "android app", "mobile app"].iter().any(|k| name.contains(k)))
}

pub fn parse(v: &Value, page_url: &str) -> Option<PageStatus> {
    let st = v.get("status")?;
    let mut indicator = Indicator::from_str(text(st, "/indicator").unwrap_or("none"));
    let status = |i: &Value| text(i, "/status").unwrap_or("").to_string();
    let open = |i: &&Value| !matches!(status(i).as_str(), "resolved" | "postmortem" | "completed" | "scheduled") && relevant(i);
    let incident = items(v, "/incidents").find(open);
    let found = incident.or_else(|| items(v, "/scheduled_maintenances").find(|m| status(m) == "in_progress"));
    if indicator == Indicator::None && found.is_some() {
        indicator = match incident {
            Some(i) => Indicator::from_str(text(i, "/impact").unwrap_or("")).max(Indicator::Minor),
            None => Indicator::Maintenance,
        };
    } else if indicator == Indicator::Minor && found.is_none() {
        indicator = Indicator::None;
    }
    Some(PageStatus {
        indicator,
        description: text(st, "/description").unwrap_or("").to_string(),
        incident: found.and_then(|i| text(i, "/name")).map(String::from),
        url: found.and_then(|i| text(i, "/shortlink")).filter(|s| s.starts_with("https://")).unwrap_or(page_url).to_string(),
    })
}

pub fn fetch(id: ProviderId) -> Option<PageStatus> {
    let base = page(id)?;
    let r = crate::providers::http::get(&format!("{base}/api/v2/summary.json"), &[("Accept", "application/json")]).ok()?;
    parse(&r.json, base).filter(|_| r.ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn operational_page() {
        let v = json!({ "page": { "name": "OpenAI" }, "status": { "indicator": "none", "description": "All Systems Operational" }, "components": [] });
        let s = parse(&v, "https://status.openai.com").unwrap();
        assert_eq!(s.indicator, Indicator::None);
        assert_eq!(s.incident, None);
        assert_eq!(s.url, "https://status.openai.com");
        assert!(parse(&json!({ "nope": 1 }), "x").is_none());
    }

    #[test]
    fn open_incident_wins_over_resolved_ones() {
        let v = json!({
            "status": { "indicator": "minor", "description": "Partially Degraded Service" },
            "incidents": [
                { "name": "Old outage", "status": "resolved", "impact": "major", "shortlink": "https://stspg.io/old" },
                { "name": " Elevated errors on Claude Opus ", "status": "investigating", "impact": "minor", "shortlink": "https://stspg.io/abc" }
            ]
        });
        let s = parse(&v, "https://status.claude.com").unwrap();
        assert_eq!(s.indicator, Indicator::Minor);
        assert_eq!(s.incident.as_deref(), Some("Elevated errors on Claude Opus"));
        assert_eq!(s.url, "https://stspg.io/abc");
        assert_eq!(s.description, "Partially Degraded Service");
    }

    #[test]
    fn maintenance_and_impact_fallback() {
        let v = json!({
            "status": { "indicator": "none", "description": "All Systems Operational" },
            "incidents": [],
            "scheduled_maintenances": [
                { "name": "Later", "status": "scheduled" },
                { "name": "Database upgrade", "status": "in_progress", "shortlink": "http://insecure" }
            ]
        });
        let s = parse(&v, "https://status.cursor.com").unwrap();
        assert_eq!((s.indicator, s.incident.as_deref()), (Indicator::Maintenance, Some("Database upgrade")));
        assert_eq!(s.url, "https://status.cursor.com", "only https links are opened");
        let v = json!({ "status": { "indicator": "none" }, "incidents": [{ "name": "API down", "status": "identified", "impact": "critical" }] });
        assert_eq!(parse(&v, "u").unwrap().indicator, Indicator::Critical);
        assert!(Indicator::Critical > Indicator::Minor && Indicator::Minor > Indicator::Maintenance);
        assert_eq!(page(ProviderId::Antigravity), None);
    }

    #[test]
    fn mobile_and_unrelated_minor_incidents_are_ignored() {
        let ios = json!({ "name": "Some users unable to sign in with Apple on the Claude iOS app", "status": "investigating", "impact": "minor", "components": [{ "name": "Claude iOS app" }] });
        assert!(!relevant(&ios));
        let api = json!({ "name": "Elevated errors", "status": "investigating", "impact": "minor", "components": [{ "name": "Claude API (api.anthropic.com)" }] });
        assert!(relevant(&api));
        assert!(relevant(&json!({ "name": "Errors in some scenarios", "status": "investigating" })));
        let big = json!({ "name": "Claude.ai is down", "status": "investigating", "impact": "major" });
        assert!(relevant(&big));
        let v = json!({ "status": { "indicator": "minor" }, "incidents": [ios] });
        let p = parse(&v, "https://status.claude.com").unwrap();
        assert_eq!((p.indicator, p.incident), (Indicator::None, None));
    }
}
