use super::super::parts::*;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcctState {
    SignedIn,
    SignIn,
    NotSetUp,
    NotInstalled,
    Error,
    Checking,
    Harness,
}

impl AcctState {
    fn look(self) -> (&'static str, u32) {
        match self {
            AcctState::SignedIn => ("Signed in", GREEN),
            AcctState::SignIn => ("Sign in", RED),
            AcctState::NotSetUp => ("Not set up", GREY),
            AcctState::NotInstalled => ("Not installed", GREY),
            AcctState::Error => ("Error", ORANGE),
            AcctState::Checking => ("Checking", GREY),
            AcctState::Harness => ("Open DeepSeek Harness sign-in", BLUE),
        }
    }

    pub fn text(self) -> String {
        t(self.look().0)
    }

    pub fn color(self) -> u32 {
        self.look().1
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub id: ProviderId,
    pub state: AcctState,
    pub stale: bool,
    pub hidden: bool,
}

pub fn account_state(s: &ProviderSnapshot) -> (AcctState, bool) {
    let has_data = !s.windows.is_empty() || s.balance.is_some();
    let st = match &s.status {
        ProviderStatus::Loading => AcctState::Checking,
        ProviderStatus::Ok => return (AcctState::SignedIn, s.stale),
        ProviderStatus::SignedOut => AcctState::SignIn,
        ProviderStatus::NotInstalled => AcctState::NotSetUp,
        ProviderStatus::Error(_) if has_data => return (AcctState::SignedIn, true),
        ProviderStatus::Error(_) => AcctState::Error,
    };
    if s.id == ProviderId::DeepSeek && st != AcctState::Checking {
        return (if crate::openapp::desktop_exe(s.id).is_some() { AcctState::Harness } else { AcctState::NotInstalled }, false);
    }
    (st, false)
}

pub fn accounts(snaps: &[ProviderSnapshot], hidden: &[ProviderId]) -> Vec<Account> {
    ProviderId::ALL
        .iter()
        .map(|id| {
            let (state, stale) = snaps.iter().find(|s| s.id == *id).map_or((AcctState::Checking, false), account_state);
            Account { id: *id, state, stale, hidden: hidden.contains(id) }
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Ctx {
    pub settings: Settings,
    pub autostart: bool,
    pub update: Option<Release>,
    pub checking: bool,
    pub accounts: Vec<Account>,
    pub refreshing: Vec<ProviderId>,
    pub hooks: Vec<super::super::agents::HookRow>,
    pub mailbox: Option<jayos_hooks::mailbox::Config>,
    pub codex_session: Option<String>,
    pub mail_queued: Option<usize>,
    pub sounds: crate::sound::Library,
    pub hotkeys_taken: Vec<String>,
}

impl Ctx {
    #[cfg(test)]
    pub fn for_tests(settings: Settings) -> Self {
        Ctx { settings, autostart: false, update: None, checking: false, accounts: accounts(&[], &[]), refreshing: Vec::new(), hooks: Vec::new(), mailbox: None, codex_session: None, mail_queued: None, sounds: Default::default(), hotkeys_taken: Vec::new() }
    }

    pub fn account(&self, id: ProviderId) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    Sheet,
    MailSettings,
    Accounts,
    Picker,
    Wizard(ProviderId),
    Providers,
    Usage,
    Mailbox,
    Lab,
    MailSetup,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Settings(Box<Settings>),
    Preview(Option<u32>),
    Autostart(bool),
    Refresh(Option<ProviderId>),
    Connect(ProviderId),
    Url(String),
    DeepSeekLogin,
    Open(Open),
    Close(PopupKind),
    Push(PageId),
    Sync,
    SetBrand,
    ResetBrand,
    Restore,
    Update,
    CopyStats,
    CopyText(String),
    PickMailFolder,
    CopyPicture,
    ExportSettings,
    ImportSettings,
    TestAlert,
    DismissAlert,
    OpenPanel,
    FoldPanel,
    Hook(jayos_core::model::AgentKind, bool),
    ReinstallHooks,
    AutoAllow,
    CopyTheme,
    ImportTheme,
    PlaySound(String, bool),
    AddSounds,
    ImportSounds(Vec<std::path::PathBuf>),
    RemoveSound(String),
    Quit,
    Hidden(bool),
}
