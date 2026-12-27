use jayos_core::model::ProviderId;

use super::{band, shown_pct, window_meta};
use crate::ui::settings::Settings;

macro_rules! icons {
    ($($name:ident $path:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon {
            $($name),*
        }

        impl Icon {
            pub fn data(self) -> &'static str {
                match self {
                    $(Icon::$name => $path),*
                }
            }
        }
    };
}

icons! {
    Clock "M8,1.75 A6.25,6.25 0 1 1 7.99,1.75 Z M8,4.6 V8 L10.4,9.4",
    Calendar "M3,3.5 H13 A1,1 0 0 1 14,4.5 V13 A1,1 0 0 1 13,14 H3 A1,1 0 0 1 2,13 V4.5 A1,1 0 0 1 3,3.5 Z M2,7 H14 M5.2,2 V4.8 M10.8,2 V4.8",
    Database "M2.5,4 A5.5,2 0 1 0 13.5,4 A5.5,2 0 1 0 2.5,4 Z M2.5,4 V12 A5.5,2 0 0 0 13.5,12 V4 M2.5,8 A5.5,2 0 0 0 13.5,8",
    Person "M10.7,5 A2.7,2.7 0 1 1 5.3,5 A2.7,2.7 0 1 1 10.7,5 Z M2.8,14 C3.3,11 5.4,9.6 8,9.6 C10.6,9.6 12.7,11 13.2,14",
    Dollar "M8,1.75 A6.25,6.25 0 1 1 7.99,1.75 Z M10,5.9 C9.6,5.2 8.9,4.9 8,4.9 C6.9,4.9 6.1,5.5 6.1,6.35 C6.1,8.4 9.9,7.5 9.9,9.65 C9.9,10.55 9.1,11.1 8,11.1 C7,11.1 6.3,10.8 5.9,10.1 M8,3.7 V4.9 M8,11.1 V12.3",
    Bars "M3,13.5 V9.5 M6.5,13.5 V5.5 M10,13.5 V8 M13.5,13.5 V3",
    Moon "M13.2,9.9 A5.6,5.6 0 1 1 6.1,2.8 A4.5,4.5 0 0 0 13.2,9.9 Z",
    Chat "M3,3 H13 A1,1 0 0 1 14,4 V10.5 A1,1 0 0 1 13,11.5 H7.2 L4.3,13.8 V11.5 H3 A1,1 0 0 1 2,10.5 V4 A1,1 0 0 1 3,3 Z",
    Info "M8,1.75 A6.25,6.25 0 1 1 7.99,1.75 Z M8,7.3 V11.3 M8,4.7 V4.9",
    Refresh "M2.7,6.2 A5.4,5.4 0 0 1 12.6,5 M13,2.2 V5.4 H9.8 M13.3,9.8 A5.4,5.4 0 0 1 3.4,11 M3,13.8 V10.6 H6.2",
    Sliders "M2.5,4.5 H8.1 M11.9,4.5 H13.5 M11.9,4.5 A1.9,1.9 0 1 1 8.1,4.5 A1.9,1.9 0 1 1 11.9,4.5 Z M2.5,11.5 H4.1 M7.9,11.5 H13.5 M7.9,11.5 A1.9,1.9 0 1 1 4.1,11.5 A1.9,1.9 0 1 1 7.9,11.5 Z",
    ChevDown "M4.5,6.3 L8,9.8 L11.5,6.3",
    Bolt "M9,1.8 L3.5,9 H7.6 L7,14.2 L12.5,7 H8.4 Z",
    Tag "M2,2.5 H7.8 L14,8.7 L8.7,14 L2.5,7.8 V2.5 Z M6.2,5.4 A0.8,0.8 0 1 1 4.6,5.4 A0.8,0.8 0 1 1 6.2,5.4 Z",
    Layers "M8,2 L14,5 L8,8 L2,5 Z M2,8 L8,11 L14,8 M2,11 L8,14 L14,11",
    List "M3,3 H13 A1,1 0 0 1 14,4 V12 A1,1 0 0 1 13,13 H3 A1,1 0 0 1 2,12 V4 A1,1 0 0 1 3,3 Z M4.8,6 H11.2 M4.8,8.3 H11.2 M4.8,10.6 H9",
    Eye "M1.5,8 C3.2,4.8 5.5,3.5 8,3.5 C10.5,3.5 12.8,4.8 14.5,8 C12.8,11.2 10.5,12.5 8,12.5 C5.5,12.5 3.2,11.2 1.5,8 Z M10.2,8 A2.2,2.2 0 1 1 5.8,8 A2.2,2.2 0 1 1 10.2,8 Z",
    EyeOff "M1.5,8 C3.2,4.8 5.5,3.5 8,3.5 C10.5,3.5 12.8,4.8 14.5,8 C12.8,11.2 10.5,12.5 8,12.5 C5.5,12.5 3.2,11.2 1.5,8 Z M2.5,2.5 L13.5,13.5",
    Bell "M4,11 V7.2 A4,4 0 0 1 12,7.2 V11 L13.2,12.3 H2.8 Z M6.6,13.8 A1.5,1.5 0 0 0 9.4,13.8",
    BellOff "M4,11 V7.2 A4,4 0 0 1 12,7.2 V11 L13.2,12.3 H2.8 Z M6.6,13.8 A1.5,1.5 0 0 0 9.4,13.8 M2,2 L14,14",
    Copy "M5.5,5.5 H12.5 A1,1 0 0 1 13.5,6.5 V13 A1,1 0 0 1 12.5,14 H6.5 A1,1 0 0 1 5.5,13 Z M3.5,10.5 H3 A1,1 0 0 1 2,9.5 V3 A1,1 0 0 1 3,2 H9.5 A1,1 0 0 1 10.5,3 V3.5",
    Download "M8,2 V10 M4.8,6.8 L8,10 L11.2,6.8 M2.5,11.5 V13.5 H13.5 V11.5",
    Window "M3,3 H13 A1,1 0 0 1 14,4 V12 A1,1 0 0 1 13,13 H3 A1,1 0 0 1 2,12 V4 A1,1 0 0 1 3,3 Z",
    Keyboard "M2.5,4 H13.5 A1,1 0 0 1 14.5,5 V11 A1,1 0 0 1 13.5,12 H2.5 A1,1 0 0 1 1.5,11 V5 A1,1 0 0 1 2.5,4 Z M4,6.6 H4.3 M6.5,6.6 H6.8 M9.2,6.6 H9.5 M11.7,6.6 H12 M4,8.6 H4.3 M11.7,8.6 H12 M5.8,10 H10.2",
    Trend "M2,11.5 L6,7.5 L8.6,10.1 L14,4.6 M10.6,4.6 H14 V8",
    Power "M8,2 V7.5 M5,3.7 A5.3,5.3 0 1 0 11,3.7",
    Minus "M4,8 H12",
    Globe "M8,1.75 A6.25,6.25 0 1 1 7.99,1.75 Z M1.9,8 H14.1 M8,1.75 C5.7,4 5.7,12 8,14.25 M8,1.75 C10.3,4 10.3,12 8,14.25",
    Swatch "M3,3 H13 A1,1 0 0 1 14,4 V12 A1,1 0 0 1 13,13 H3 A1,1 0 0 1 2,12 V4 A1,1 0 0 1 3,3 Z M8,3 V13 M8,8 H14",
    Palette "M8,2 A6,6 0 1 0 8,14 C9,14 9.4,13.3 9,12.6 C8.5,11.8 9,10.8 10,10.8 H11.5 A2.5,2.5 0 0 0 14,8.3 C14,4.8 11.3,2 8,2 Z M5,7.3 H5.3 M7.2,4.9 H7.5 M10.3,5.3 H10.6",
    Pin "M9.6,2 L14,6.4 M11.8,4.2 L8.9,7.1 L10.1,10.6 L5.4,5.9 L8.9,7.1 M7.75,8.25 L2.6,13.4",
    Gear "M10.2,8 A2.2,2.2 0 1 1 5.8,8 A2.2,2.2 0 1 1 10.2,8 Z M8,1.6 V3.3 M8,12.7 V14.4 M1.6,8 H3.3 M12.7,8 H14.4 M3.5,3.5 L4.7,4.7 M11.3,11.3 L12.5,12.5 M3.5,12.5 L4.7,11.3 M11.3,4.7 L12.5,3.5",
    Check "M2.8,8.2 L6.4,11.7 L13.4,4.4",
    Attention "M8,2 L14.2,13.5 H1.8 Z M8,5.4 V9.1 M8,11.4 V11.6",
    Link "M6.5,9.5 L9.5,6.5 M7,4.5 L8.4,3.1 A2.6,2.6 0 0 1 12.9,7.6 L11.5,9 M9,11.5 L7.6,12.9 A2.6,2.6 0 0 1 3.1,8.4 L4.5,7",
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    Spectrum(f32),
    Band(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: String,
    pub icon: Icon,
    pub label: String,
    pub value: String,
    pub color: u32,
    pub sub: String,
    pub bar: Option<f32>,
    pub fill: Fill,
    pub word: String,
    pub limit: bool,
    pub pill: Option<(String, u32)>,
    pub spark: Vec<f32>,
    pub spark_color: u32,
    pub short: String,
    pub short_color: u32,
    pub pace: Option<PaceMark>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaceMark {
    pub tick: f32,
    pub color: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IncidentLine {
    pub text: String,
    pub color: u32,
    pub url: String,
}

impl Row {
    pub(super) fn new(key: &str, icon: Icon, label: String) -> Row {
        Row {
            key: key.to_string(),
            icon,
            label,
            value: "--".into(),
            color: 0xF5F5F7,
            sub: String::new(),
            bar: None,
            fill: Fill::Spectrum(0.0),
            word: String::new(),
            limit: false,
            pill: None,
            spark: Vec::new(),
            spark_color: 0x38BDF8,
            short: String::new(),
            short_color: 0xA1A1A6,
            pace: None,
        }
    }

    pub(super) fn window(label: &str) -> Row {
        let (name, icon, _, short, color) = window_meta(label);
        Row { short, short_color: color, spark_color: color, ..Row::new(label, icon, name) }
    }

    pub(super) fn gauge(self, used: f32, o: &Settings) -> Row {
        Row { color: band(used), bar: Some(shown_pct(used, o.show_remaining)), fill: Fill::Spectrum(used), ..self }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mini {
    pub icon: Icon,
    pub icon_color: u32,
    pub label: String,
    pub value: String,
    pub value_color: u32,
    pub big: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub text: String,
    pub strong: bool,
    pub color: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stat {
    pub icon: Icon,
    pub color: u32,
    pub label: String,
    pub value: Vec<Part>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillKind {
    Ok,
    Syncing,
    Stale,
    SignIn,
    Problem,
    NotSetUp,
    Loading,
    Neutral(u32),
}

impl PillKind {
    pub fn color(self) -> u32 {
        match self {
            PillKind::Ok => 0x30D158,
            PillKind::Stale => 0xFF9F0A,
            PillKind::SignIn | PillKind::Problem => 0xFF453A,
            PillKind::NotSetUp | PillKind::Loading | PillKind::Neutral(_) => 0xA1A1A6,
            PillKind::Syncing => 0xE5E5EA,
        }
    }
    pub fn dot(self) -> u32 {
        if let PillKind::Neutral(c) = self { c } else { self.color() }
    }
    pub fn bg_border(self) -> (u32, u32) {
        match self {
            PillKind::Syncing => (0x14FF_FFFF, 0x26FF_FFFF),
            PillKind::NotSetUp | PillKind::Loading | PillKind::Neutral(_) => (0x10FF_FFFF, 0x22FF_FFFF),
            _ => (0x1A00_0000 | self.color(), 0x3800_0000 | self.color()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub color: u32,
    pub size: f32,
    pub bold: bool,
    pub link: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Relay {
    pub from: String,
    pub to: String,
    pub progress: f32,
    pub word: String,
    pub color: u32,
    pub behind: usize,
    pub stuck: bool,
}

pub fn line(text: impl Into<String>, color: u32, size: f32, bold: bool) -> Line {
    Line { text: text.into(), color, size, bold, link: false }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: ProviderId,
    pub tag: Option<String>,
    pub pill: (String, PillKind),
    pub rows: Vec<Row>,
    pub minis: Vec<Mini>,
    pub lines: Vec<Line>,
    pub stats: Vec<Stat>,
    pub metrics: Vec<(String, String, u32)>,
    pub main_pct: Option<f32>,
    pub compact: bool,
    pub detail: String,
    pub dim: f32,
    pub readout_alpha: f32,
    pub incident: Option<IncidentLine>,
    pub dot: Option<u32>,
}

impl Card {
    pub(super) fn readout(&mut self, short: &str, pct: f32) {
        self.metrics.push((short.into(), format!("{pct:.0}%"), band(pct)));
        self.main_pct.get_or_insert(pct);
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub cards: Vec<Card>,
    pub syncing: bool,
    pub relay: Option<Relay>,
}
