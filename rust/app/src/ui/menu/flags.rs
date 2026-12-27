use super::*;

macro_rules! switches {
    ($($f:ident $label:literal $icon:ident $($field:ident)?,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Flag {
            $($f,)*
        }

        impl Flag {
            pub fn info(self) -> (&'static str, Icon) {
                match self {
                    $(Self::$f => ($label, Icon::$icon),)*
                }
            }

            fn get(self, s: &Settings) -> Option<bool> {
                match self {
                    $(Self::$f => switches!(@get s $($field)?),)*
                }
            }

            fn field(self, s: &mut Settings) -> Option<&mut bool> {
                match self {
                    $(Self::$f => switches!(@field s $($field)?),)*
                }
            }
        }
    };
    (@get $s:ident) => { None };
    (@get $s:ident $field:ident) => { Some($s.$field) };
    (@field $s:ident) => { None };
    (@field $s:ident $field:ident) => { Some(&mut $s.$field) };
}

switches! {
    FollowMonitor "Follow active monitor" Window follow_monitor,
    ShowStats "Show stats panel" Bars show_stats,
    Compact "Compact mode" List compact,
    ShowRemaining "Show remaining (not used)" Bars show_remaining,
    ShowGraph "Show history graph" Trend show_graph,
    PinButton "Pin button on notch" Pin pin_button,
    AiRequests "AI requests in the notch" Chat ai_requests,
    AutoAllow "Auto-allow" Check auto_allow,
    PageMusic "Music page" List page_music,
    PageShelf "Shelf page" List page_shelf,
    NotchNowPlaying "Now playing on the notch" Eye notch_now_playing,
    NotchLyrics "Lyrics on the notch" Chat notch_lyrics,
    SyncedLyrics "Synced lyrics" Chat synced_lyrics,
    ClipboardHistory "Clipboard history" Copy clipboard_history,
    AnimFast "Fast animations" Trend anim_fast,
    OpenAtLogin "Open at login" Power,
    StartHidden "Start hidden to tray" EyeOff start_hidden,
    ShowAlerts "Threshold alerts" Sliders show_alerts,
    NotifyDone "Notify when a task finishes" Check notify_done,
    NotifyAttention "Notify when the AI needs you" Attention notify_attention,
    KeepAwake "Keep awake while AI works" Power keep_awake,
    Pace "Pace on meters" Trend show_pace,
    Totals "Today and 7-day totals" Bars show_totals,
    Provenance "Mark estimates (est.)" Info show_provenance,
    StatusBadges "Provider status badges" Attention status_badges,
    UnusedAlert "Resets soon, mostly unused" Bell unused_alert,
    Confetti "Confetti on weekly reset" Palette weekly_confetti,
    HidePersonal "Hide personal info" EyeOff hide_personal,
    WslLogs "Include WSL logs" Database wsl_logs,
    QuotaCommands "Run commands on quota events" Keyboard quota_commands,
    StateFile "Write state file" Database state_file,
    StateHttp "Local HTTP feed" Link state_http,
    AccentWindows "Windows accent colour" Palette accent_windows,
    AccentAlbum "Album-art tint" Palette accent_album,
    HideCapture "Hide from screen capture" EyeOff hide_capture,
    FsRequests "Requests still show" Chat fullscreen_requests,
    RingsNested "Two rings (5h outside, week inside)" Clock rings_nested,
    RingIcon "AI icon in the ring" Clock ring_icon,
    UsageNotice "Highlight at 70% / 90%" Bell usage_notice,
}

pub fn flag(cx: &Ctx, f: Flag) -> bool {
    f.get(&cx.settings).unwrap_or(cx.autostart)
}

pub fn set_flag(s: &mut Settings, f: Flag, on: bool) {
    if let Some(field) = f.field(s) {
        *field = on;
    }
    if f == Flag::PinButton && !on {
        s.pinned = false;
    }
}

pub fn label_of(f: Flag) -> String {
    t(f.info().0)
}
