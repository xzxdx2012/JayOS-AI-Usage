use std::sync::atomic::{AtomicBool, Ordering};

use jayos_core::files::{patiently, strip_bom, write_synced};
use jayos_core::model::{AgentKind, ProviderId};
use serde_json::Value;

use super::look::{FsMode, Readout};
use crate::i18n::Lang;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Jelly {
    Off,
    Soft,
    #[default]
    Standard,
}

impl Jelly {
    pub fn amount(self) -> f32 {
        [0.0, 0.5, 1.0][self as usize]
    }
}

impl Choice for Jelly {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[(Jelly::Off, "off", "Off"), (Jelly::Soft, "soft", "Soft"), (Jelly::Standard, "normal", "Standard")];
}

pub const DEFAULT_STATE_PORT: u16 = 47811;

pub const BACKGROUNDS: [(&str, u32); 8] = [
    ("Graphite", 0x1A1A1E),
    ("Pure black", 0x050505),
    ("Warm gray", 0x28231E),
    ("Slate", 0x1B2330),
    ("Forest", 0x14281D),
    ("Navy", 0x121F3A),
    ("Plum", 0x261838),
    ("Wine", 0x33151C),
];

pub fn hex(c: u32) -> String {
    format!("#{c:06X}")
}

pub fn hex6(h: &str) -> Option<u32> {
    if h.len() == 6 && h.bytes().all(|c| c.is_ascii_hexdigit()) { u32::from_str_radix(h, 16).ok() } else { None }
}

fn parse_hex(h: &str) -> Option<u32> {
    hex6(h.strip_prefix('#')?)
}

pub fn provider(k: &str) -> Option<ProviderId> {
    ProviderId::ALL.into_iter().find(|id| key(*id) == k)
}

pub fn key(id: ProviderId) -> &'static str {
    match id {
        ProviderId::Claude => "claude",
        ProviderId::Codex => "codex",
        ProviderId::Cursor => "cursor",
        ProviderId::Grok => "grok",
        ProviderId::DeepSeek => "deepseek",
        ProviderId::Antigravity => "antigravity",
    }
}

trait Stored: Sized {
    fn read(v: &Value) -> Option<Self>;
    fn write(&self) -> Value;
}

pub trait Choice: Copy + Default + PartialEq + 'static {
    const ALL: &'static [(Self, &'static str, &'static str)];

    fn label(self) -> &'static str {
        Self::ALL.iter().find(|c| c.0 == self).map_or("", |c| c.2)
    }
}

impl<T: Choice> Stored for T {
    fn read(v: &Value) -> Option<Self> {
        let key = v.as_str()?;
        Some(T::ALL.iter().find(|c| c.1.eq_ignore_ascii_case(key)).map_or_else(T::default, |c| c.0))
    }
    fn write(&self) -> Value {
        T::ALL.iter().find(|c| c.0 == *self).map_or("", |c| c.1).into()
    }
}

macro_rules! stored_as {
    ($($ty:ty: $read:expr, $write:expr;)*) => {
        $(impl Stored for $ty {
            fn read(v: &Value) -> Option<Self> {
                ($read)(v)
            }
            fn write(&self) -> Value {
                Value::from(($write)(self))
            }
        })*
    };
}

fn list<T>(v: &Value, one: impl Fn(&str) -> Option<T>) -> Option<Vec<T>> {
    Some(v.as_array()?.iter().filter_map(Value::as_str).filter_map(one).collect())
}

stored_as! {
    bool: Value::as_bool, |x: &bool| *x;
    u32: |v: &Value| v.as_u64().map(|x| x as u32), |x: &u32| *x;
    String: |v: &Value| v.as_str().map(str::to_string), String::as_str;
    Option<String>: |v: &Value| v.as_str().map(|p| (!p.is_empty()).then(|| p.to_string())), |x: &Option<String>| x.clone().unwrap_or_default();
    Lang: |v: &Value| v.as_str().map(Lang::from_code), |l: &Lang| l.code();
    Option<ProviderId>: |v: &Value| v.as_str().map(provider), |id: &Option<ProviderId>| id.map(key);
    Vec<ProviderId>: |v| list(v, provider), |a: &Vec<ProviderId>| a.iter().map(|id| key(*id)).collect::<Vec<_>>();
    Vec<AgentKind>: |v| list(v, AgentKind::from_key), |a: &Vec<AgentKind>| a.iter().map(|a| a.key()).collect::<Vec<_>>();
}

fn within(v: &Value, range: std::ops::RangeInclusive<u64>) -> Option<u64> {
    v.as_u64().filter(|n| range.contains(n))
}

macro_rules! settings {
    ($($field:ident: $of:ty = $default:expr, $key:literal $(($read:expr, $write:expr))?;)*) => {
        #[derive(Clone, Debug, PartialEq)]
        pub struct Settings {
            $(pub $field: $of,)*
        }

        impl Default for Settings {
            fn default() -> Self {
                Self { $($field: $default,)* }
            }
        }

        impl Settings {
            fn read_keys(&mut self, v: &Value) {
                $(
                    let one = |k: &str| v.get(k).and_then(|x| settings!(@read x $(, $read)?));
                    if let Some(x) = one($key) {
                        self.$field = x;
                    }
                )*
            }

            pub fn to_json(&self) -> Value {
                let mut o = serde_json::Map::new();
                $( o.insert($key.into(), settings!(@write &self.$field $(, $write)?)); )*
                Value::Object(o)
            }
        }
    };
    (@read $v:ident) => { Stored::read($v) };
    (@read $v:ident, $f:expr) => { ($f)($v) };
    (@write $v:expr) => { Stored::write($v) };
    (@write $v:expr, $f:expr) => { ($f)($v) };
}

settings! {
    panel_bg: u32 = 0x1A1A1E, "PanelBg" (|v: &Value| v.as_str().and_then(parse_hex), |c: &u32| Value::from(hex(*c)));
    panel_bg_recent: Vec<u32> = Vec::new(), "PanelBgRecent" (
        |v: &Value| list(v, parse_hex).map(|mut a| { a.truncate(8); a }),
        |a: &Vec<u32>| Value::from(a.iter().map(|c| hex(*c)).collect::<Vec<_>>())
    );
    language: Lang = Lang::Zh, "Language";
    brand_image: Option<String> = None, "BrandImage";
    pinned: bool = false, "NotchPinned";
    pin_button: bool = true, "NotchPinButton";
    follow_monitor: bool = false, "DropdownMonitor" (
        |v: &Value| v.as_str().map(|m| m.eq_ignore_ascii_case("Active")),
        |follow: &bool| Value::from(if *follow { "Active" } else { "Primary" })
    );
    anim_fast: bool = false, "AnimSpeed" (
        |v: &Value| v.as_str().map(|a| a.eq_ignore_ascii_case("fast")),
        |fast: &bool| Value::from(if *fast { "fast" } else { "normal" })
    );
    jelly: Jelly = Jelly::Standard, "JellyAmount";
    last_card: Option<ProviderId> = None, "LastCard";
    hidden: Vec<ProviderId> = Vec::new(), "Sections" (
        |v: &Value| v.as_object().map(|o| o.iter().filter(|(_, on)| on.as_bool() == Some(false)).filter_map(|(k, _)| provider(k)).collect()),
        |hidden: &Vec<ProviderId>| Value::Object(ProviderId::ALL.iter().map(|id| (key(*id).into(), Value::Bool(!hidden.contains(id)))).collect())
    );
    last_shown: Vec<ProviderId> = Vec::new(), "LastShown";
    providers_chosen: bool = false, "ProvidersChosen";
    show_stats: bool = true, "ShowStats";
    compact: bool = false, "Compact";
    show_remaining: bool = true, "ShowRemaining";
    show_graph: bool = false, "ShowGraph";
    page_music: bool = true, "PageMusic";
    page_shelf: bool = true, "PageShelf";
    notch_now_playing: bool = true, "NotchNowPlaying";
    notch_lyrics: bool = true, "NotchLyrics";
    synced_lyrics: bool = true, "SyncedLyrics";
    clipboard_history: bool = true, "ClipboardHistory";
    ai_requests: bool = true, "AiRequests";
    auto_allow: bool = false, "AutoAllow";
    notify_done: bool = true, "AiNotifyDone";
    notify_attention: bool = true, "AiNotifyAttention";
    request_remind_secs: u32 = 25, "AiRequestRemind";
    sound_done: String = crate::sound::DEFAULT.into(), "SoundDone";
    sound_ask: String = crate::sound::DEFAULT.into(), "SoundAttention";
    show_alerts: bool = true, "ShowAlerts";
    alert_state: Value = Value::Object(Default::default()), "AlertState" (|v: &Value| v.is_object().then(|| v.clone()), Value::clone);
    start_hidden: bool = false, "StartHidden";
    toggle_hotkey: String = String::new(), "ToggleOverlayHotkey";
    refresh_hotkey: String = String::new(), "RefreshHotkey";
    auto_update_check: bool = true, "AutoUpdateCheck";
    show_pace: bool = true, "InsightPace";
    show_totals: bool = false, "InsightTotals";
    show_provenance: bool = true, "InsightProvenance";
    status_badges: bool = true, "StatusBadges";
    unused_alert: bool = true, "UnusedAlert";
    unused_alert_hours: u32 = 24, "UnusedAlertHours" (|v: &Value| within(v, 1..=168).map(|n| n as u32), Stored::write);
    unused_alert_left: u32 = 40, "UnusedAlertLeft" (|v: &Value| within(v, 1..=100).map(|n| n as u32), Stored::write);
    weekly_confetti: bool = false, "WeeklyConfetti";
    hide_personal: bool = false, "HidePersonal";
    wsl_logs: bool = false, "WslLogs";
    quota_commands: bool = false, "QuotaCommands";
    state_file: bool = false, "StateFile";
    state_http: bool = false, "StateHttp";
    state_port: u16 = DEFAULT_STATE_PORT, "StateHttpPort" (|v: &Value| within(v, 1024..=65535).map(|n| n as u16), |p: &u16| Value::from(*p));
    keep_awake: bool = false, "KeepAwakeWhileWorking";
    agent_notice_only: Vec<AgentKind> = Vec::new(), "AgentNoticeOnly";
    agents_met: Vec<AgentKind> = Vec::new(), "AgentsMet";
    theme: String = "dark".into(), "NotchTheme" (|v: &Value| v.as_str().map(str::to_ascii_lowercase), Stored::write);
    theme_custom: String = String::new(), "ThemeCustom";
    accent_windows: bool = false, "AccentWindows";
    accent_album: bool = false, "AccentAlbum";
    readout: Readout = Readout::Auto, "NotchReadout";
    rings_nested: bool = true, "RingsBoth";
    ring_icon: bool = true, "RingIcon";
    usage_notice: bool = true, "UsageNotice";
    fullscreen: FsMode = FsMode::Hide, "FullscreenMode";
    fullscreen_requests: bool = true, "FullscreenRequests";
    hide_capture: bool = false, "HideFromCapture";
    size_pct: u32 = 90, "NotchSize" (|v: &Value| v.as_u64().map(|n| n.clamp(80, 130) as u32), Stored::write);
    font: String = String::new(), "UiFont";
    text_pct: u32 = 100, "TextScale" (|v: &Value| v.as_u64().map(|n| n.clamp(90, 125) as u32), Stored::write);
}

impl Settings {
    pub fn apply(&mut self, v: &Value) {
        if v.get("Sections").is_some_and(Value::is_object) {
            self.providers_chosen = true;
        }
        self.read_keys(v);
    }

    pub fn agent_prefs(&self) -> crate::state::AgentPrefs {
        crate::state::AgentPrefs { notice_only: self.agent_notice_only.clone(), all_notice_only: !self.ai_requests, auto_allow: self.auto_allow, keep_awake: self.keep_awake }
    }

    pub fn keeping_live(mut self, live: &Settings) -> Settings {
        self.alert_state = live.alert_state.clone();
        self.last_card = live.last_card;
        self.last_shown = live.last_shown.clone();
        self.agents_met = live.agents_met.clone();
        if self.pin_button {
            self.pinned = live.pinned;
        }
        self
    }

    pub fn defaults(&self) -> Settings {
        Settings {
            hidden: self.hidden.clone(),
            providers_chosen: self.providers_chosen,
            alert_state: self.alert_state.clone(),
            agents_met: self.agents_met.clone(),
            last_card: self.last_card,
            pinned: self.pinned,
            language: self.language,
            start_hidden: self.start_hidden,
            ..Settings::default()
        }
    }

    #[cfg(test)]
    pub fn parse(v: &Value) -> Self {
        let mut s = Settings::default();
        s.apply(v);
        s
    }

    pub fn shown(&self) -> Vec<ProviderId> {
        ProviderId::ALL.into_iter().filter(|id| !self.hidden.contains(id)).collect()
    }

    pub fn show_only(&mut self, chosen: &[ProviderId]) {
        let keep = if chosen.is_empty() { &[ProviderId::Codex] } else { chosen };
        self.hidden = ProviderId::ALL.into_iter().filter(|id| !keep.contains(id)).collect();
        self.providers_chosen = true;
    }

    fn own_path() -> std::path::PathBuf {
        jayos_core::paths::app_data().join("ui-state.json")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::own_path())
    }

    fn load_from(path: &std::path::Path) -> Self {
        let mut s = Settings::default();
        let bytes = match patiently(|| std::fs::read(path)) {
            Ok(bytes) => bytes,
            Err(e) => {
                UNREAD.fetch_or(e.kind() != std::io::ErrorKind::NotFound, Ordering::Relaxed);
                return s;
            }
        };
        match serde_json::from_slice::<Value>(strip_bom(&bytes)) {
            Ok(v) => s.apply(&v),
            Err(_) => {
                let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
                let _ = std::fs::rename(path, path.with_extension(format!("json.bad-{stamp}")));
            }
        }
        s
    }

    pub fn save(&self) {
        if !UNREAD.load(Ordering::Relaxed) {
            let _ = self.save_to(&Self::own_path());
        }
    }

    fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        write_synced(path, &serde_json::to_vec_pretty(&self.to_json())?)
    }

}

static UNREAD: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_settings_file() {
        let v: Value = serde_json::json!({
            "PanelBg": "#14281D", "NotchPinned": true, "LastCard": "codex",
            "Sections": { "cursor": false, "claude": true },
            "Language": "zh", "AnimSpeed": "fast", "JellyAmount": "soft",
            "AiRequestRemind": 10, "DropdownMonitor": "Active", "ShowRemaining": false
        });
        let s = Settings::parse(&v);
        assert_eq!(s.panel_bg, 0x14281D);
        assert!(s.pinned);
        assert_eq!(s.last_card, Some(ProviderId::Codex));
        assert_eq!(s.hidden, vec![ProviderId::Cursor]);
        assert_eq!(s.language, Lang::Zh);
        assert!(s.anim_fast);
        assert_eq!(s.jelly, Jelly::Soft);
        assert_eq!(s.request_remind_secs, 10);
        assert!(s.follow_monitor);
        assert!(!s.show_remaining);
        assert_eq!(Settings::parse(&s.to_json()), s);
    }

    #[test]
    fn the_shown_providers_round_trip() {
        let s = Settings { last_shown: vec![ProviderId::Codex, ProviderId::DeepSeek], ..Default::default() };
        assert_eq!(Settings::parse(&s.to_json()).last_shown, s.last_shown);
        assert!(Settings::parse(&serde_json::json!({})).last_shown.is_empty());
    }

    #[test]
    fn agent_settings_round_trip() {
        let s = Settings::parse(&serde_json::json!({ "KeepAwakeWhileWorking": true, "AgentNoticeOnly": ["codex", "dsh", "bogus"] }));
        assert!(s.keep_awake);
        assert_eq!(s.agent_notice_only, vec![AgentKind::Codex, AgentKind::DeepSeek]);
        assert_eq!(Settings::parse(&s.to_json()), s);
        assert_eq!(s.agent_prefs().notice_only, vec![AgentKind::Codex, AgentKind::DeepSeek]);
        let d = Settings::default();
        assert!(!d.keep_awake && d.agent_notice_only.is_empty(), "default: answer everything in the notch");
    }

    #[test]
    fn sound_settings_round_trip() {
        let mut s = Settings::default();
        assert_eq!((s.sound_done.as_str(), s.sound_ask.as_str()), ("default", "default"));
        s.sound_done = "none".into();
        s.sound_ask = "user:ding.wav".into();
        let back = Settings::parse(&s.to_json());
        assert_eq!((back.sound_done, back.sound_ask), (s.sound_done, s.sound_ask));
    }

    #[test]
    fn insight_settings_round_trip() {
        let d = Settings::default();
        assert!(d.show_pace && d.status_badges && !d.weekly_confetti && d.unused_alert);
        assert!(!d.hide_personal && !d.wsl_logs && !d.quota_commands, "nothing personal, slow or runnable by default");
        assert_eq!((d.unused_alert_hours, d.unused_alert_left), (24, 40));
        let s = Settings::parse(&serde_json::json!({ "HidePersonal": true, "QuotaCommands": true, "UnusedAlertHours": 12, "UnusedAlertLeft": 0 }));
        assert!(s.hide_personal && s.quota_commands);
        assert_eq!((s.unused_alert_hours, s.unused_alert_left), (12, 40), "0 % is ignored");
        assert_eq!(Settings::parse(&s.to_json()), s);
    }

    #[test]
    fn a_stale_copy_keeps_what_the_app_changed_meanwhile() {
        let live = Settings { alert_state: serde_json::json!({ "claude|5h": { "level": 80 } }), last_card: Some(ProviderId::Codex), last_shown: vec![ProviderId::Codex], pinned: true, ..Default::default() };
        let stale = Settings { compact: true, ..Default::default() };
        let s = stale.clone().keeping_live(&live);
        assert!(s.compact && s.pinned);
        assert_eq!((&s.alert_state, s.last_card, &s.last_shown), (&live.alert_state, live.last_card, &live.last_shown));
        let s = Settings { pin_button: false, ..stale }.keeping_live(&live);
        assert!(!s.pinned, "switching the pin button off still unpins");
    }

    #[test]
    fn defaults_keep_the_language_and_start_hidden() {
        let cur = Settings { language: Lang::Fr, start_hidden: true, compact: true, hidden: vec![ProviderId::Grok], ..Default::default() };
        let d = cur.defaults();
        assert_eq!((d.language, d.start_hidden, d.compact), (Lang::Fr, true, false));
        assert_eq!(d.hidden, cur.hidden);
    }

    #[test]
    fn a_broken_file_is_set_aside_not_overwritten() {
        let dir = jayos_core::files::Temp::new("settings-test");
        let path = dir.join("ui-state.json");
        std::fs::write(&path, "{ \"Language\": \"fr\", }").unwrap();
        assert_eq!(Settings::load_from(&path), Settings::default());
        let kept: Vec<_> = std::fs::read_dir(&*dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(kept.len() == 1 && kept[0].starts_with("ui-state.json.bad-"), "{kept:?}");
        let s = Settings { language: Lang::Fr, ..Default::default() };
        s.save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path), s);
        assert_eq!(Settings::load_from(&dir.join("missing.json")), Settings::default());
    }

    #[test]
    fn own_file_overrides_only_its_keys() {
        let mut s = Settings::parse(&serde_json::json!({ "Language": "ja", "PageMusic": false }));
        s.apply(&serde_json::json!({ "PageMusic": true }));
        assert_eq!(s.language, Lang::Ja);
        assert!(s.page_music);
    }
}
