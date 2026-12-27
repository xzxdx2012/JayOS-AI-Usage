use std::time::Instant;

use jayos_core::model::{HookRequest, ProviderId, ProviderSnapshot};
use jayos_hooks::protocol::{Reply, RequestExtra};

pub const WM_APP_DATA: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;
pub const WM_APP_SHOW: u32 = WM_APP_DATA + 1;

pub struct PendingRequest {
    pub id: u64,
    pub request: HookRequest,
    pub extra: RequestExtra,
    pub waits: bool,
    pub received: Instant,
}

#[derive(Default)]
pub struct Shared {
    pub snapshots: Vec<ProviderSnapshot>,
    pub requests: Vec<PendingRequest>,
    pub version: u64,
    pub sessions: Vec<crate::sessions::SessionInfo>,
    pub agents_seen: Vec<jayos_core::model::AgentKind>,
    pub refreshing: Vec<ProviderId>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentPrefs {
    pub notice_only: Vec<jayos_core::model::AgentKind>,
    pub all_notice_only: bool,
    pub auto_allow: bool,
    pub keep_awake: bool,
}

pub enum Action {
    Answer { id: u64, reply: Reply },
    Dismiss { id: u64 },
    Reveal { id: u64 },
    FocusSession { key: String },
    CopyText(String),
    Refresh(Option<ProviderId>),
    OpenApp(ProviderId),
    Connect(ProviderId),
    OpenUrl(String),
    AgentPrefs(AgentPrefs),
    Quit,
}

pub trait Backend {
    fn pump(&mut self) -> bool;
    fn state(&self) -> &Shared;
    fn act(&mut self, action: Action);
}
