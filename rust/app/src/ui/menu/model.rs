use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageId {
    Root,
    Account,
    Platforms,
    Platform(ProviderId),
    Brand,
    Providers,
    Login,
    Background,
    Panels,
    Language,
    Island,
    Jelly,
    System,
    Hotkeys,
    HotkeyFor(bool),
    Alerts,
    Notch,
    Remind,
    Sounds,
    SoundFor(bool),
    Agents,
    Mailbox,
    MailMembers,
    MailWait,
    MailKeep,
    Insights,
    Unused,
    Advanced,
    Look,
    LookTheme,
    LookReadout,
    LookSize,
    LookText,
    LookFont,
    LookFullscreen,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Id {
    Page(PageId),
    Run(Vec<Cmd>),
    Flag(Flag),
    Bg(u32),
    Put(&'static str, Value),
    Sound(bool, String),
    Show(ProviderId),
    Hook(AgentKind),
    IslandAnswers(AgentKind),
    Mailbox,
    MailboxBind,
    MailboxWait(u64),
    MailKeep(u32),
    MailboxMember(usize),
    EditCommands,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Glyph {
    None,
    Line(Icon),
    Group(Icon, u32),
    Provider(ProviderId),
    Swatch(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Switch(bool),
    Check(bool),
    Drill,
    Action,
    Disabled,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: Id,
    pub label: String,
    pub glyph: Glyph,
    pub kind: Kind,
    pub value: String,
    pub value_color: u32,
    pub danger: bool,
}

impl Item {
    pub fn new(id: Id, label: String, glyph: Glyph, kind: Kind) -> Self {
        Item { id, label, glyph, kind, value: String::new(), value_color: 0x8E8E93, danger: false }
    }

    pub fn icon(self, icon: Icon) -> Self {
        Item { glyph: Glyph::Line(icon), ..self }
    }

    pub fn kind(self, kind: Kind) -> Self {
        Item { kind, ..self }
    }

    pub fn value(self, value: impl Into<String>) -> Self {
        Item { value: value.into(), ..self }
    }

    pub fn tint(self, value_color: u32) -> Self {
        Item { value_color, ..self }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Section {
    pub header: String,
    pub items: Vec<Item>,
}

pub const TILES: [(Flag, u32, u32, &str); 4] = [
    (
        Flag::PageMusic,
        0xFF6482,
        0xFF2D55,
        "M9,3.2 L20.5,1.2 L20.5,15.6 A3.4,3.4 0 1 1 18.6,12.6 L18.6,5.5 L10.9,6.9 L10.9,17.6 A3.4,3.4 0 1 1 9,14.6 Z",
    ),
    (
        Flag::PageShelf,
        0x64D2FF,
        0x0A84FF,
        "M3,13 L6.6,4.6 A1.6,1.6 0 0 1 8.1,3.6 L15.9,3.6 A1.6,1.6 0 0 1 17.4,4.6 L21,13 L21,18.6 A2.4,2.4 0 0 1 18.6,21 L5.4,21 A2.4,2.4 0 0 1 3,18.6 Z M5.4,13 L9.2,13 A2.8,2.8 0 0 0 14.8,13 L18.6,13 L15.6,5.8 L8.4,5.8 Z",
    ),
    (
        Flag::NotchLyrics,
        0xDA8FFF,
        0xAF52DE,
        "M5,3 L19,3 A3,3 0 0 1 22,6 L22,14.5 A3,3 0 0 1 19,17.5 L11,17.5 L6.2,21.2 A0.7,0.7 0 0 1 5.1,20.6 L5.1,17.5 L5,17.5 A3,3 0 0 1 2,14.5 L2,6 A3,3 0 0 1 5,3 Z M6.5,7.6 L17.5,7.6 L17.5,9.4 L6.5,9.4 Z M6.5,11.2 L13.5,11.2 L13.5,13 L6.5,13 Z",
    ),
    (
        Flag::AnimFast,
        0xFFD60A,
        0xFF9F0A,
        "M13.6,1.8 L4.4,13.4 A0.6,0.6 0 0 0 4.9,14.4 L11,14.4 L9.9,21.6 A0.4,0.4 0 0 0 10.6,21.9 L19.6,10.4 A0.6,0.6 0 0 0 19.1,9.4 L13,9.4 L14.3,2.1 A0.4,0.4 0 0 0 13.6,1.8 Z",
    ),
];

pub const GROUPS: [(PageId, u32, Icon); 8] = [
    (PageId::Account, 0x0A84FF, Icon::Person),
    (PageId::Background, 0xFF9F0A, Icon::Swatch),
    (PageId::Look, 0x5E5CE6, Icon::Palette),
    (PageId::Panels, 0x30D158, Icon::Sliders),
    (PageId::Island, 0xBF5AF2, Icon::Layers),
    (PageId::Mailbox, 0x64D2FF, Icon::Chat),
    (PageId::System, 0x8E8E93, Icon::Power),
    (PageId::Alerts, 0xFF453A, Icon::Bell),
];

pub const REMIND: [(u32, &str); 5] = [(0, "Off"), (10, "10 s"), (25, "25 s"), (45, "45 s"), (60, "60 s")];

pub fn links(id: ProviderId) -> (&'static str, &'static str, &'static str, &'static str) {
    match id {
        ProviderId::Claude => ("Usage", "https://claude.ai/settings/usage", "Install Claude Code", "https://docs.anthropic.com/en/docs/claude-code"),
        ProviderId::Codex => ("ChatGPT Codex", "https://chatgpt.com/codex", "Install Codex CLI", "https://developers.openai.com/codex/cli"),
        ProviderId::Cursor => ("Dashboard", "https://cursor.com/settings", "Cursor docs", "https://cursor.com/docs"),
        ProviderId::Grok => ("Console / billing", "https://console.x.ai", "Install Grok CLI", "https://docs.x.ai/build/overview"),
        ProviderId::DeepSeek => ("Usage", "https://platform.deepseek.com/usage", "Docs", "https://api-docs.deepseek.com"),
        ProviderId::Antigravity => ("Usage", "https://antigravity.google", "Docs", "https://antigravity.google/docs"),
    }
}
