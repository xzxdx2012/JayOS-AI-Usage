use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::model::{ProviderSnapshot, ProviderStatus};

pub mod burndown;
pub mod history;
pub mod topup;
pub mod versions;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Details {
    pub version: Option<String>,
    pub cloud_credit: Option<CloudCredit>,
    pub overage: Option<Overage>,
    pub unavailable: Vec<String>,
    pub resets_available: Option<u32>,
    pub credits: Option<Credits>,
    pub cursor: Option<CursorPlan>,
    pub deepseek: Option<DeepSeekBudget>,
    pub history: Vec<(String, Vec<(i64, f32)>)>,
}

impl Details {
    pub fn series(&self, label: &str) -> &[(i64, f32)] {
        self.history.iter().find(|(l, _)| l == label).map_or(&[], |(_, v)| v)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CloudCredit {
    pub left: f64,
    pub limit: f64,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Overage {
    pub used: f64,
    pub limit: Option<f64>,
    pub left: Option<f64>,
    pub currency: String,
    pub state: OverageState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum OverageState {
    On,
    Off,
    UsedUp,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Credits {
    pub balance: f64,
    pub unlimited: bool,
    pub reference: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CursorPlan {
    pub used: Option<f64>,
    pub limit: Option<f64>,
    pub percent: Option<f64>,
    pub api_percent: Option<f64>,
    pub on_demand_enabled: Option<bool>,
    pub on_demand_used: Option<f64>,
    pub analytics: Option<CursorAnalytics>,
}

impl CursorPlan {
    fn share(&self) -> Option<f64> {
        let counted = || Some(self.used? / self.limit.filter(|l| *l > 0.0)? * 100.0);
        self.percent.or_else(counted)
    }

    pub fn bar_percent(&self) -> Option<f64> {
        self.share().map(|p| p.min(100.0))
    }

    pub fn over(&self) -> bool {
        self.share().is_some_and(|p| p > 100.0)
    }

    pub fn count_text(&self) -> Option<String> {
        let (u, l) = (self.used?, self.limit.filter(|l| *l > 0.0)?);
        let counted = (u / l * 100.0).round().min(100.0);
        if (counted - self.bar_percent()?.round()).abs() > 2.0 {
            return None;
        }
        Some(format!("{} / {}", u.round() as i64, l.round() as i64))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CursorAnalytics {
    pub edits_30d: Option<u64>,
    pub edits_today: Option<u64>,
    pub top_model: Option<String>,
    pub top_pct: u32,
    pub lines: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DeepSeekBudget {
    pub remaining: f64,
    pub total: f64,
    pub used: f64,
    pub used_pct: f64,
    pub topped_up: Option<f64>,
    pub granted: Option<f64>,
    pub stale: bool,
}

pub fn enrich(snap: &mut ProviderSnapshot) {
    if snap.status == ProviderStatus::NotInstalled {
        return;
    }
    snap.details.version = versions::version(snap.id);
    if !snap.stale
        && let Some(c) = snap.details.credits.as_mut()
    {
        c.reference = topup::codex_reference(c.balance, c.unlimited);
    }
    history::record_and_attach(snap);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_plan_rules() {
        let p = CursorPlan { used: Some(500.0), limit: Some(2000.0), percent: Some(25.4), ..Default::default() };
        assert_eq!(p.bar_percent(), Some(25.4));
        assert_eq!(p.count_text().as_deref(), Some("500 / 2000"));
        assert!(!p.over());
        let p = CursorPlan { used: Some(2000.0), limit: Some(2000.0), percent: Some(10.0), ..Default::default() };
        assert_eq!(p.count_text(), None);
        let p = CursorPlan { percent: Some(130.0), ..Default::default() };
        assert_eq!(p.bar_percent(), Some(100.0));
        assert!(p.over());
        let p = CursorPlan { used: Some(2100.0), limit: Some(2000.0), ..Default::default() };
        assert_eq!(p.bar_percent(), Some(100.0));
        assert!(p.over());
    }
}
