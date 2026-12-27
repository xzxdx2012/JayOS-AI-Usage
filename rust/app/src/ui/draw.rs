use jayos_core::model::ProviderId;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::core::*;
use windows_numerics::{Matrix3x2, Vector2};

use super::gfx::Gfx;
use super::motion::{self, F};
use super::textcache::Face;
use super::{App, CX};

#[path = "draw_chrome.rs"]
pub mod chrome;
#[path = "draw_rings.rs"]
pub mod rings;
#[path = "draw_strip.rs"]
pub mod strip_icons;
use crate::i18n::t;
use crate::view::{Card, Icon, Relay, View};

mod res;
mod painter;
mod silhouette;
mod request;

pub use res::*;
pub use painter::*;
pub use silhouette::*;
pub use request::*;

mod cards;
mod relay;
pub use relay::RelayMotion;
pub mod confetti;
pub use cards::{draw_cards, hero_height};

pub const EDGE: (f32, f32, f32, f32) = (132.0, 5.0, 2.5, 2.5);
pub const NOTCH_H: f32 = 32.0;
pub const NOTCH_RB: f32 = 12.0;
pub const NOTCH_SH: f32 = 7.0;
pub const NOTCH_PAD_X: f32 = 12.0;
pub const NOTCH_MIN_W: f32 = 150.0;
pub const PANEL_W: f32 = 680.0;
pub const PANEL_W_COMPACT: f32 = 520.0;

pub fn panel_w(v: &View) -> f32 {
    if is_compact(v) { PANEL_W_COMPACT } else { PANEL_W }
}

pub fn is_compact(v: &View) -> bool {
    v.cards.iter().any(|c| c.compact)
}
pub const PANEL_RB: f32 = 22.0;
pub const PANEL_SH: f32 = 10.0;
pub const GUTTER: f32 = 14.0;
pub const RAIL_W: f32 = 132.0;
pub const RAIL_GAP: f32 = 10.0;
pub const CARD_W: f32 = 384.0;
pub const CARD_RB: f32 = 24.0;
pub const CARD_SH: f32 = 10.0;
const CARD_PAD_X: f32 = 18.0;
const CARD_PAD_TOP: f32 = 14.0;
const CARD_PAD_BOT: f32 = 12.0;

const NOTICE_GAP: f32 = 8.0;
const NOTICE_SIZE: f32 = 11.5;
const PIN_W: f32 = 27.0;

const TOP_PAD: f32 = 8.0;
const HEADER_H: f32 = 30.0;
const HEADER_GAP: f32 = 12.0;
const FOOTER_H: f32 = 26.0;
const BOTTOM_PAD: f32 = 9.0;

pub fn rgb(c: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((c >> 16) & 0xFF) as f32 / 255.0,
        g: ((c >> 8) & 0xFF) as f32 / 255.0,
        b: (c & 0xFF) as f32 / 255.0,
        a,
    }
}
pub fn argb(c: u32) -> D2D1_COLOR_F {
    rgb(c & 0xFFFFFF, ((c >> 24) & 0xFF) as f32 / 255.0)
}
pub fn rect(l: f32, t: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: l, top: t, right: l + w, bottom: t + h }
}
pub fn rr(r: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }
}
pub fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}
pub fn xform(s: f32, x: f32, y: f32) -> Matrix3x2 {
    Matrix3x2 { m11: s, m12: 0.0, m21: 0.0, m22: s, m31: x, m32: y }
}
fn inside(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

#[derive(Clone, Debug, PartialEq)]
pub enum HitAction {
    OpenApp(ProviderId),
    Connect(ProviderId),
    SelectCard(usize),
    Refresh,
    Accounts,
    Settings,
    Pin,
    Request(usize),
    Pages(super::pages::PageHit),
    RequestScroll(usize),
    Update,
    Collapse,
    OpenUrl(String),
    Session(String),
    Usage(ProviderId),
}

pub fn heroes_height(v: &View) -> f32 {
    v.cards.iter().map(hero_height).fold(0.0, f32::max).max(120.0).max(super::deck::rail_height(v.cards.len()))
}

pub fn panel_height(v: &View) -> f32 {
    let body = super::pages::shared_body(heroes_height(v));
    TOP_PAD + HEADER_H + HEADER_GAP + body + 10.0 + 1.0 + 9.0 + FOOTER_H + BOTTOM_PAD
}

pub fn notch_width(f: &App) -> f32 {
    (row_width(f, true) + 2.0 * NOTCH_PAD_X).ceil().max(NOTCH_MIN_W) + f.pages.pill_width(&f.settings)
}

pub fn tags_fit(f: &App) -> bool {
    let tags: f32 = f.view.cards.iter().map(|c| tag_width(&f.gfx, c, true) + row_style(false).1).sum();
    tags + PIN_W + 2.0 * NOTCH_PAD_X + f.pages.pill_width(&f.settings) <= super::CANVAS_W
}

fn row_style(rings: bool) -> (f32, f32) {
    if rings { (12.0, 9.0) } else { (13.0, 6.0) }
}

fn row_width(f: &App, widest: bool) -> f32 {
    let (g, v, rings) = (&f.gfx, &f.view, f.look_rings());
    let (size, gap) = row_style(rings);
    let mut w = if v.cards.is_empty() {
        measure(g, Face::Notch, &t("AI Usage"), size, SEMIBOLD)
    } else {
        v.cards.iter().map(|c| item_width(g, c, rings, widest) + gap).sum::<f32>() - gap + 6.0
    };
    if let Some((_, _, line)) = rings::notice(f) {
        w += NOTICE_GAP + measure(g, Face::Notch, &line, NOTICE_SIZE, SEMIBOLD);
    }
    if f.settings.pin_button { w + PIN_W } else { w }
}

fn item_width(g: &Gfx, c: &Card, rings: bool, widest: bool) -> f32 {
    if rings { rings::item_width(g, c) } else { tag_width(g, c, widest) }
}

fn tag_width(g: &Gfx, c: &Card, widest: bool) -> f32 {
    let mut w = 3.0 + 17.0 + 6.0 + 9.0;
    for (i, (label, text, _)) in c.metrics.iter().enumerate() {
        if i > 0 {
            w += 15.0;
        }
        if !label.is_empty() {
            w += measure(g, Face::Notch, label, 10.5, REGULAR) + 4.0;
        }
        let text = if widest && text.ends_with('%') { "100%" } else { text };
        w += value_width(c, measure(g, Face::Notch, text, 13.0, SEMIBOLD));
    }
    w
}

fn value_width(c: &Card, w: f32) -> f32 {
    if c.id == ProviderId::DeepSeek { w.max(46.0) } else { w }
}

fn painter<'a>(f: &'a App, alpha: f32, hits: &'a mut Vec<Hit>) -> Painter<'a> {
    Painter::new(&f.gfx, &f.res, Face::Notch, alpha, hits)
}

pub fn render(f: &App, hits: &mut Vec<Hit>) -> Result<()> {
    hits.clear();
    let (g, nv) = (&f.gfx, &f.nv);
    let [notch, head, body] = [F::NotchA, F::HeadA, F::BodyA].map(|a| nv[a].clamp(0.0, 1.0));
    let (shoulder, top) = motion::dock_shape(nv[F::Sh].max(0.0), motion::dock_at(nv[F::Dock], nv[F::WinY]));
    let (w, h) = motion::squashed(f.size(), f.squash());
    let geo = silhouette(g, CX, w, h, nv[F::Rb], shoulder, top)?;
    let mask = geo.cast()?;
    g.draw(|| {
        if let Some(bg) = backdrop_brush(g, f.res.panel_bg) {
            unsafe { g.dc.FillGeometry(&geo, &bg, None) };
        }
        push_mask(&g.dc, Some(mask), rect(-1e5, -1e5, 2e5, 2e5), 1.0);
        if let Some(card) = &f.card {
            if body > 0.01 {
                draw_request(&mut painter(f, body, hits), &card.ui, CX, (1.0 - body) * -10.0, f.hover.as_ref());
            }
        } else {
            if notch > 0.01 {
                draw_readout(&mut painter(f, notch, hits), f);
            }
            if head > 0.01 || body > 0.01 {
                draw_panel(f, head, body, hits);
            }
        }
        if let Some(t) = super::insights::confetti_t() {
            confetti::draw(&painter(f, 1.0, hits), f, t);
        }
        unsafe { g.dc.PopLayer() };
    })
}

fn draw_readout(p: &mut Painter, f: &App) {
    let v = &f.view;
    let rings = f.look_rings();
    let notice = rings::notice(f);
    let (size, gap) = row_style(rings);
    let row_w = row_width(f, false) + f.pages.pill_width(&f.settings);
    let cy = NOTCH_H / 2.0 + f.nv[F::NotchDy] - 0.5;
    let mut x = super::pages::draw_pill(p, f, CX - row_w / 2.0, cy);
    if v.cards.is_empty() {
        x += p.label(&t("AI Usage"), size, SEMIBOLD, 0xF2F2F7, x, cy - 10.0, 20.0);
    } else {
        x += 3.0;
    }
    for c in &v.cards {
        faded(p, c.readout_alpha, |p| {
            if rings {
                rings::draw_ring(p, c, x, cy, &f.settings, notice.as_ref().is_some_and(|n| n.0 == c.id));
            } else {
                draw_tag(p, f, c, x, cy);
            }
        });
        if rings {
            strip_icons::on_ring(p, f, c.id, x + rings::RING_D / 2.0, cy, rings::RING_D);
        }
        x += item_width(p.g, c, rings, false) + gap;
    }
    if !v.cards.is_empty() {
        x += 3.0 - gap;
    }
    if let Some((_, level, line)) = notice {
        x += NOTICE_GAP;
        x += p.label(&line, NOTICE_SIZE, SEMIBOLD, if level >= 90 { 0xFF453A } else { 0xFFD60A }, x, cy - 10.0, 20.0);
    }
    if f.settings.pin_button {
        chrome::pin(p, f, x, cy);
    }
}

fn draw_tag(p: &mut Painter, f: &App, c: &Card, x: f32, cy: f32) {
    p.fill(rect(x, cy - 10.5, tag_width(p.g, c, false), 21.0), 10.0, 0x17FFFFFF);
    strip_icons::tile(p, &f.strip, c.id, (x + 3.0, cy - 8.5, 17.0, 5.0), true);
    let mut tx = x + 26.0;
    for (i, (label, text, color)) in c.metrics.iter().enumerate() {
        if i > 0 {
            p.fill(rect(tx + 7.0, cy - 5.0, 1.0, 10.0), 0.0, 0x2EFFFFFF);
            tx += 15.0;
        }
        if !label.is_empty() {
            tx += p.label(label, 10.5, REGULAR, 0x8E8E93, tx, cy - 9.0, 20.0) + 4.0;
        }
        tx += value_width(c, p.label(text, 13.0, SEMIBOLD, *color, tx, cy - 10.0, 20.0));
    }
}

fn draw_panel(f: &App, head: f32, body: f32, hits: &mut Vec<Hit>) {
    let v = &f.view;
    let pw = panel_w(v);
    let x0 = CX - pw / 2.0 + GUTTER;
    let inner = pw - 2.0 * GUTTER;

    chrome::header(&mut painter(f, head, hits), f, x0, inner);

    let body_y = TOP_PAD + HEADER_H + HEADER_GAP + f.nv[F::BodyDy];
    let hero_h = heroes_height(v);
    let mut p = painter(f, body, hits);
    super::pages::draw_pages(&mut p, f, x0, body_y, inner, hero_h);
    let fy = TOP_PAD + HEADER_H + HEADER_GAP + super::pages::shared_body(hero_h) + 10.0;
    p.fill(rect(x0, fy, inner, 1.0), 0.0, 0x16FFFFFF);
    let ry = fy + 10.0;
    if let Some(img) = &p.res.brand_img {
        let sz = unsafe { img.GetSize() };
        let k = (22.0 / sz.width.max(1.0)).min(22.0 / sz.height.max(1.0));
        let (w, h) = (sz.width * k, sz.height * k);
        p.plain_image(img, rect(x0 + 2.0 + (22.0 - w) / 2.0, ry + 2.0 + (22.0 - h) / 2.0, w, h));
    } else {
        p.fill_icon(BRAND, x0 + 4.0, ry + 4.5, 17.0, 32.0, 0xA1A1A6);
    }
    if !super::pages::footer(&mut p, f, x0 + 29.0, ry) {
        let w = p.label("JayOS", 12.5, REGULAR, 0xA1A1A6, x0 + 29.0, ry, FOOTER_H);
        p.text(crate::update::shown(), 11.0, REGULAR, 0x7C7C82, rect(x0 + 29.0 + w + 6.0, ry + 0.5, 60.0, FOOTER_H), 0);
    }
    let gear = rect(x0 + inner - 26.0, ry, 26.0, 26.0);
    p.icon(Icon::Sliders, gear.left + 5.0, ry + 5.0, 16.0, 0xAEAEB2, 1.5);
    p.hit(gear, HitAction::Settings);
    if let Some(rl) = &f.view.relay {
        let max_w = (gear.left - 10.0) - (x0 + inner / 2.0 + 80.0);
        let names = Relay { word: String::new(), ..rl.clone() };
        let word = Relay { from: String::new(), to: String::new(), ..rl.clone() };
        let rl = [rl, &names].into_iter().find(|r| relay::relay_width(&p, r) <= max_w).unwrap_or(&word);
        let w = relay::relay_width(&p, rl).min(max_w.max(0.0));
        let r = rect(gear.left - 10.0 - w, ry, w, FOOTER_H);
        relay::draw_relay(&mut p, rl, r, f.relay.at(std::time::Instant::now()));
        p.hit(r, HitAction::OpenUrl(crate::view::MAILBOX_URL.into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hero_height_follows_content() {
        let mut s = jayos_core::model::ProviderSnapshot::new(ProviderId::Claude, jayos_core::model::ProviderStatus::Ok);
        s.windows = vec![crate::view::window("5h", 15.0, 2), crate::view::window("Week", 65.0, 60)];
        s.local = Some(Default::default());
        let c = crate::view::card(&s, chrono::Utc::now());
        let h = hero_height(&c);
        assert!((140.0..260.0).contains(&h), "{h}");
        let v = View { cards: vec![c], syncing: false, relay: None };
        assert!(panel_height(&v) > h + 90.0);
    }

    #[test]
    fn hits_pick_the_topmost() {
        let hits = vec![
            Hit { rect: rect(0.0, 0.0, 100.0, 100.0), action: HitAction::Refresh, drag: false },
            Hit { rect: rect(10.0, 10.0, 10.0, 10.0), action: HitAction::Pin, drag: false },
        ];
        assert_eq!(action_at(&hits, 15.0, 15.0), Some(HitAction::Pin));
        assert_eq!(action_at(&hits, 50.0, 50.0), Some(HitAction::Refresh));
        assert_eq!(action_at(&hits, 150.0, 50.0), None);
    }
}
