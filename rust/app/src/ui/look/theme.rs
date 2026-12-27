use std::cell::Cell;

use jayos_core::base64::{Engine, alphabet::STANDARD, engine::{DecodePaddingMode, GeneralPurpose, general_purpose::PAD}};
use serde_json::{Value, json};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::ui::draw::rgb;
use crate::ui::settings::{hex, hex6};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub bg: u32,
    pub bezel: u32,
    pub text: u32,
    pub sub: u32,
    pub dim: u32,
    pub card: u32,
    pub green: u32,
    pub yellow: u32,
    pub orange: u32,
    pub red: u32,
    pub blue: u32,
    pub purple: u32,
    pub light: bool,
    pub accented: bool,
}

const fn palette(light: bool, [bg, bezel, text, sub, dim, card, green, yellow, orange, red, blue, purple]: [u32; 12]) -> Palette {
    Palette { bg, bezel, text, sub, dim, card, green, yellow, orange, red, blue, purple, light, accented: false }
}

pub const DARK: Palette =
    palette(false, [0x1A1A1E, 0x000000, 0xF5F5F7, 0xA1A1A6, 0x8E8E93, 0xFFFFFF, 0x30D158, 0xFFD60A, 0xFF9F0A, 0xFF453A, 0x0A84FF, 0xBF5AF2]);
const LIGHT: Palette =
    palette(true, [0xF2F2F7, 0xF2F2F7, 0x1C1C1E, 0x48484A, 0x6E6E73, 0x000000, 0x248A3D, 0xA05A00, 0xC93400, 0xD70015, 0x0040DD, 0x8944AB]);
const ONE_DARK: Palette =
    palette(false, [0x282C34, 0x000000, 0xD7DAE0, 0xABB2BF, 0x7F848E, 0xFFFFFF, 0x98C379, 0xE5C07B, 0xD19A66, 0xE06C75, 0x61AFEF, 0xC678DD]);
const DRACULA: Palette =
    palette(false, [0x282A36, 0x000000, 0xF8F8F2, 0xC8C8D8, 0x8B93C4, 0xFFFFFF, 0x50FA7B, 0xF1FA8C, 0xFFB86C, 0xFF5555, 0x8BE9FD, 0xBD93F9]);
const NORD: Palette =
    palette(false, [0x2E3440, 0x000000, 0xECEFF4, 0xD8DEE9, 0x8C97AD, 0xFFFFFF, 0xA3BE8C, 0xEBCB8B, 0xD08770, 0xBF616A, 0x88C0D0, 0xB48EAD]);
const SOLARIZED_DARK: Palette =
    palette(false, [0x002B36, 0x000000, 0xEEE8D5, 0x93A1A1, 0x768C92, 0xFFFFFF, 0x859900, 0xB58900, 0xCB4B16, 0xDC322F, 0x268BD2, 0x6C71C4]);
const SOLARIZED_LIGHT: Palette =
    Palette { bg: 0xFDF6E3, bezel: 0xFDF6E3, text: 0x073642, sub: 0x586E75, dim: 0x839496, card: 0x000000, light: true, ..SOLARIZED_DARK };

pub const THEMES: [(&str, &str, Palette); 7] = [
    ("dark", "Dark", DARK),
    ("light", "Light", LIGHT),
    ("one-dark", "One Dark", ONE_DARK),
    ("dracula", "Dracula", DRACULA),
    ("nord", "Nord", NORD),
    ("solarized-dark", "Solarized Dark", SOLARIZED_DARK),
    ("solarized-light", "Solarized Light", SOLARIZED_LIGHT),
];

type Role = fn(&Palette) -> u32;

fn role(c: u32) -> Option<Role> {
    Some(match c {
        0xF5F5F7 | 0xF2F2F7 | 0xEDEDF0 | 0xE5E5EA | 0xD1D1D6 => |p| p.text,
        0xC7C7CC | 0xAEAEB2 | 0xA1A1A6 | 0x98989D => |p| p.sub,
        0x8E8E93 | 0x7C7C82 | 0x6E6E73 | 0x636366 | 0x5E5E63 => |p| p.dim,
        0x111113 => |p| if p.bg == DARK.bg && !p.light { 0x111113 } else { p.bg },
        0x30D158 => |p| p.green,
        0xFFD60A => |p| p.yellow,
        0xFF9F0A | 0xFFB340 => |p| p.orange,
        0xFF453A | 0xFF6961 => |p| p.red,
        0x0A84FF => |p| p.blue,
        0xBF5AF2 => |p| p.purple,
        _ => return None,
    })
}

impl Palette {
    fn colours(&mut self) -> [(&'static str, &mut u32); 10] {
        [
            ("text", &mut self.text),
            ("sub", &mut self.sub),
            ("dim", &mut self.dim),
            ("card", &mut self.card),
            ("green", &mut self.green),
            ("yellow", &mut self.yellow),
            ("orange", &mut self.orange),
            ("red", &mut self.red),
            ("blue", &mut self.blue),
            ("purple", &mut self.purple),
        ]
    }

    pub fn map(&self, c: u32, overlay: bool) -> u32 {
        if overlay && c == 0xFFFFFF {
            return self.card;
        }
        let Some(get) = role(c) else { return c };
        let mine = get(self);
        if mine == get(&DARK) { c } else { mine }
    }

    pub fn with_accent(mut self, accent: u32) -> Palette {
        self.blue = accent;
        self.accented = true;
        self
    }
}

#[derive(Clone, Copy)]
struct Current {
    pal: Palette,
    bg: Option<u32>,
    identity: bool,
}

thread_local! {
    static CUR: Cell<Current> = const { Cell::new(Current { pal: DARK, bg: None, identity: true }) };
}

pub fn set(pal: Palette, bg: Option<u32>) {
    CUR.with(|c| c.set(Current { pal, bg, identity: pal == DARK && bg.is_none() }));
}

pub fn switch_on() -> u32 {
    if current().accented { 0x0A84FF } else { 0x30D158 }
}

pub fn current() -> Palette {
    CUR.with(|c| c.get().pal)
}

pub fn map(c: u32, overlay: bool) -> u32 {
    CUR.with(|cur| {
        let cur = cur.get();
        if cur.identity { c } else { cur.pal.map(c, overlay) }
    })
}

pub fn map_f(c: D2D1_COLOR_F) -> D2D1_COLOR_F {
    if CUR.with(|cur| cur.get().identity) {
        return c;
    }
    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    let old = (u(c.r) << 16) | (u(c.g) << 8) | u(c.b);
    let new = map(old, c.a < 0.999);
    if new == old { c } else { rgb(new, c.a) }
}

pub fn panel_bg(setting: u32) -> u32 {
    CUR.with(|c| c.get().bg).unwrap_or(setting)
}

pub fn bezel() -> u32 {
    current().bezel
}

pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xFF) as f32, ((b >> s) & 0xFF) as f32);
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

pub fn luma(c: u32) -> f32 {
    let c = rgb(c, 1.0);
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

pub fn readable_accent(c: u32, light: bool) -> u32 {
    let l = luma(c);
    if !light && l < 0.32 {
        mix(c, 0xFFFFFF, 0.32 - l + 0.1)
    } else if light && l > 0.6 {
        mix(c, 0x000000, l - 0.6 + 0.15)
    } else {
        c
    }
}

pub fn windows_accent() -> Option<u32> {
    let (mut c, mut opaque) = (0u32, windows::core::BOOL(0));
    unsafe { windows::Win32::Graphics::Dwm::DwmGetColorizationColor(&mut c, &mut opaque).ok()? };
    Some(c & 0xFFFFFF)
}

pub fn cover_accent(bgra: &[u8]) -> Option<u32> {
    let mut hues = [[0u64; 4]; 24];
    let mut colourful = 0;
    for p in bgra.as_chunks::<4>().0 {
        let [b, g, r] = [p[0], p[1], p[2]].map(i32::from);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        if max < 50 || d * 4 < max {
            continue;
        }
        colourful += 1;
        let sixth = |a: i32, b: i32, base: i32| base * 4 + (a - b) * 4 / d;
        let hue = if max == r { sixth(g, b, 0) } else if max == g { sixth(b, r, 2) } else { sixth(r, g, 4) };
        let bin = &mut hues[hue.rem_euclid(24) as usize];
        for (sum, v) in bin.iter_mut().zip([d, r * d, g * d, b * d]) {
            *sum += v as u64;
        }
    }
    let [n, r, g, b] = *hues.iter().max_by_key(|h| h[0])?;
    (colourful * 25 >= bgra.len() / 4 && n > 0).then(|| ((r / n) << 16 | (g / n) << 8 | (b / n)) as u32)
}

const PREFIX: &str = "jayos-theme:";
const B64: GeneralPurpose = GeneralPurpose::new(&STANDARD, PAD.with_decode_allow_trailing_bits(true).with_decode_padding_mode(DecodePaddingMode::RequireNone));

fn parse_hex(v: Option<&Value>) -> Option<u32> {
    hex6(v?.as_str()?.trim().trim_start_matches('#'))
}

pub fn export(p: &Palette, name: &str) -> String {
    let mut o = json!({ "v": 1, "name": name, "bg": hex(p.bg), "bezel": hex(p.bezel) });
    for (k, c) in (*p).clone().colours() {
        o[k] = hex(*c).into();
    }
    o["light"] = p.light.into();
    format!("{PREFIX}{}", B64.encode(o.to_string()))
}

pub fn import(s: &str) -> Option<(Palette, String)> {
    let s = s.trim().strip_prefix(PREFIX).unwrap_or(s.trim()).replace(char::is_whitespace, "").replace('=', "").replace('-', "+").replace('_', "/");
    let v: Value = serde_json::from_slice(&B64.decode(s).ok()?).ok()?;
    let light = v.get("light").and_then(Value::as_bool).unwrap_or(false);
    let bg = parse_hex(v.get("bg"))?;
    let mut p = Palette { bg, ..if light { LIGHT } else { DARK } };
    p.bezel = parse_hex(v.get("bezel")).unwrap_or(if light { bg } else { p.bezel });
    for (k, c) in p.colours() {
        if let Some(x) = parse_hex(v.get(k)) {
            *c = x;
        }
    }
    let name = v.get("name").and_then(Value::as_str).unwrap_or("Custom").chars().take(40).collect();
    Some((p, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_keeps_every_original_colour() {
        for c in [
            0xF5F5F7, 0xF2F2F7, 0xEDEDF0, 0xE5E5EA, 0xC7C7CC, 0xAEAEB2, 0xA1A1A6, 0x98989D, 0x8E8E93, 0x7C7C82, 0x6E6E73, 0x636366, 0x5E5E63,
            0x111113, 0x30D158, 0xFFD60A, 0xFF9F0A, 0xFF453A, 0xFF6961, 0x0A84FF, 0xBF5AF2, 0xFFFFFF, 0x1F1400, 0x38BDF8, 0xD1D1D6, 0xFFB340,
        ] {
            assert_eq!(DARK.map(c, false), c, "{c:06X}");
            assert_eq!(DARK.map(c, true), c, "{c:06X} as overlay");
        }
        assert_eq!((DARK.bg, DARK.bezel, DARK.text, DARK.dim), (0x1A1A1E, 0x000000, 0xF5F5F7, 0x8E8E93));
        assert_eq!((DARK.green, DARK.yellow, DARK.red, DARK.blue), (0x30D158, 0xFFD60A, 0xFF453A, 0x0A84FF));
        assert_eq!(THEMES[0], ("dark", "Dark", DARK));
        assert_eq!(crate::ui::settings::Settings::default().panel_bg, DARK.bg);
    }

    #[test]
    fn identity_palette_skips_mapping() {
        set(DARK, None);
        let c = D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.1 };
        assert_eq!(map_f(c), c);
        assert_eq!(map(0x8E8E93, false), 0x8E8E93);
        assert_eq!(panel_bg(0x123456), 0x123456);
        set(LIGHT, Some(LIGHT.bg));
        assert_eq!(map(0xF5F5F7, false), LIGHT.text);
        assert_eq!((map(0xD1D1D6, false), map(0xFFB340, false)), (LIGHT.text, LIGHT.orange));
        assert_eq!(map(0xFFFFFF, true), 0x000000, "white overlays turn dark on light");
        assert_eq!(map(0xFFFFFF, false), 0xFFFFFF, "white on colour stays white");
        let m = map_f(c);
        assert!(m.r < 0.01 && (m.a - 0.1).abs() < 1e-6);
        assert_eq!(panel_bg(0x123456), LIGHT.bg);
        set(DARK, None);
    }

    #[test]
    fn covers_give_their_strongest_colour() {
        let art = |parts: &[(u32, [u8; 3])]| parts.iter().flat_map(|(n, [r, g, b])| [*b, *g, *r, 255].repeat(*n as usize)).collect::<Vec<u8>>();
        assert_eq!(cover_accent(&art(&[(60, [20, 20, 20]), (30, [200, 40, 40]), (10, [40, 60, 200])])), Some(0xC82828));
        assert_eq!(cover_accent(&art(&[(50, [90, 90, 90]), (50, [240, 238, 236])])), None, "a grey cover has none");
        assert_eq!(cover_accent(&[]), None);
    }

    #[test]
    fn an_accent_colours_the_blue_parts_and_the_switches() {
        set(DARK, None);
        assert_eq!(switch_on(), 0x30D158);
        let p = DARK.with_accent(0x7A3EE0);
        set(p, None);
        assert_eq!(map(switch_on(), false), 0x7A3EE0);
        set(DARK, None);
        assert_eq!(p.map(0x0A84FF, false), 0x7A3EE0);
        assert_eq!(p.map(0xF2F2F7, false), 0xF2F2F7, "other roles keep their exact shade");
        assert_eq!(p.map(0x111113, false), 0x111113);
    }

    #[test]
    fn theme_string_round_trip() {
        for (_, name, p) in THEMES {
            let line = export(&p, name);
            assert!(line.starts_with(PREFIX) && !line.contains('\n'));
            assert_eq!(import(&line), Some((p, name.to_string())));
        }
        let line = export(&NORD, "Mine");
        let body = line.strip_prefix(PREFIX).unwrap();
        let wrapped = format!("  {}\n{}  ", &body[..10], &body[10..]).replace('+', "-").replace('/', "_");
        assert_eq!(import(&wrapped).map(|t| t.0), Some(NORD));
        assert_eq!(import("jayos-theme:!!!"), None);
        assert_eq!(import(""), None);
        let partial = format!("{PREFIX}{}", B64.encode(br##"{"bg":"#101010","light":false}"##));
        let (p, name) = import(&partial).unwrap();
        assert_eq!((p.bg, p.text, name.as_str()), (0x101010, DARK.text, "Custom"));
    }

    #[test]
    fn pasted_lines_may_lack_padding_or_have_stray_bits() {
        let line = B64.encode(br##"{"bg":"#101010"}"##);
        assert_eq!(line, "eyJiZyI6IiMxMDEwMTAifQ==");
        for ok in [&line[..], &line[..22], &line[..23], "eyJiZyI6IiMxMDEwMTAifR", "=eyJiZyI6=IiMxMDEwMTAifQ"] {
            assert_eq!(import(ok).map(|t| t.0.bg), Some(0x101010), "{ok}");
        }
        assert_eq!(import(&line[..21]), None);
    }

    #[test]
    fn colour_helpers() {
        assert_eq!(mix(0x000000, 0xFFFFFF, 0.5), 0x808080);
        assert_eq!(mix(0x102030, 0x102030, 0.7), 0x102030);
        assert!(luma(0xFFFFFF) > 0.99 && luma(0) < 0.01);
        assert!(luma(readable_accent(0x101060, false)) > luma(0x101060));
        assert!(luma(readable_accent(0xF0F0A0, true)) < luma(0xF0F0A0));
        assert_eq!(readable_accent(0x0A84FF, false), 0x0A84FF);
    }
}
