use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderId {
    Claude,
    Codex,
    Cursor,
    Grok,
    DeepSeek,
    Antigravity,
}

impl ProviderId {
    pub const ALL: [ProviderId; 6] = [
        ProviderId::Claude,
        ProviderId::Codex,
        ProviderId::Cursor,
        ProviderId::Grok,
        ProviderId::DeepSeek,
        ProviderId::Antigravity,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            ProviderId::Claude => "Claude",
            ProviderId::Codex => "Codex",
            ProviderId::Cursor => "Cursor",
            ProviderId::Grok => "Grok",
            ProviderId::DeepSeek => "DeepSeek",
            ProviderId::Antigravity => "Antigravity",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UsageWindow {
    pub label: String,
    pub used_pct: f32,
    pub resets_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Money {
    pub amount: f64,
    pub currency: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum ProviderStatus {
    Loading,
    Ok,
    NotInstalled,
    SignedOut,
    Error(String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LocalStats {
    pub today_tokens: u64,
    pub today_messages: u64,
    pub week_tokens: u64,
    pub total_tokens: u64,
    pub sessions: u64,
    pub in_tokens: u64,
    pub out_tokens: u64,
    pub cost_usd: f64,
    pub messages: u64,
    pub today_after_hours_messages: u64,
    pub today_after_hours_tokens: u64,
    pub catching_up: bool,
    pub today_cost_usd: f64,
    pub week_cost_usd: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProviderSnapshot {
    pub id: ProviderId,
    pub status: ProviderStatus,
    pub windows: Vec<UsageWindow>,
    pub balance: Option<Money>,
    pub plan: Option<String>,
    pub account: Option<String>,
    pub local: Option<LocalStats>,
    pub note: Option<String>,
    pub fetched_at: Option<DateTime<Utc>>,
    pub stale: bool,
    pub details: crate::details::Details,
}

impl ProviderSnapshot {
    pub fn new(id: ProviderId, status: ProviderStatus) -> Self {
        Self {
            id,
            status,
            windows: Vec::new(),
            balance: None,
            plan: None,
            account: None,
            local: None,
            note: None,
            fetched_at: None,
            stale: false,
            details: Default::default(),
        }
    }

    pub fn add_window(&mut self, label: &str, used_pct: Option<f64>, resets_at: Option<DateTime<Utc>>) {
        if let Some(used) = used_pct {
            self.windows.push(UsageWindow { label: label.into(), used_pct: used.clamp(0.0, 100.0) as f32, resets_at });
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    Claude,
    Codex,
    Antigravity,
    DeepSeek,
    Other,
}

impl AgentKind {
    const NAMES: [(AgentKind, &'static str, &'static str); 5] = [
        (AgentKind::Claude, "claude", "Claude Code"),
        (AgentKind::Codex, "codex", "Codex"),
        (AgentKind::Antigravity, "antigravity", "Antigravity"),
        (AgentKind::DeepSeek, "deepseek", "DeepSeek Harness"),
        (AgentKind::Other, "other", "Other"),
    ];

    pub fn key(self) -> &'static str {
        Self::NAMES[self as usize].1
    }

    pub fn from_key(key: &str) -> Option<AgentKind> {
        let key = if key == "dsh" { "deepseek" } else { key };
        Self::NAMES.iter().find(|n| n.1 == key).map(|n| n.0)
    }

    pub fn display_name(self) -> &'static str {
        Self::NAMES[self as usize].2
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HookRequestKind {
    Permission {
        tool: String,
        detail: String,
        can_always_allow: bool,
    },
    Stop { last_message: String },
    Notice { message: String },
    Activity { event: String, text: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HookRequest {
    pub id: String,
    pub agent: AgentKind,
    pub session: String,
    pub cwd: String,
    #[serde(flatten)]
    pub kind: HookRequestKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum HookAnswer {
    Allow,
    AllowAlways,
    Deny { message: Option<String> },
    InTerminal,
}

#[cfg(test)]
mod tests {
    use super::AgentKind;

    #[test]
    fn every_agent_finds_its_own_names() {
        for (kind, key, name) in AgentKind::NAMES {
            assert_eq!((kind.key(), kind.display_name(), AgentKind::from_key(key)), (key, name, Some(kind)));
            assert_eq!(serde_json::to_value(kind).unwrap(), key);
        }
        assert_eq!(AgentKind::from_key("dsh"), Some(AgentKind::DeepSeek));
        assert_eq!(AgentKind::from_key("nobody"), None);
    }
}
