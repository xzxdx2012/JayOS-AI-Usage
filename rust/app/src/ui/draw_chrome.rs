use super::*;

const ICON_HOVER: u32 = 0x1AFFFFFF;
const ICON_PRESSED: u32 = 0x2AFFFFFF;

fn button_box(p: &mut Painter, f: &App, r: D2D_RECT_F, a: HitAction, border: u32) {
    if f.pressed.as_ref() == Some(&a) {
        p.fill(r, 10.0, ICON_PRESSED);
    } else if f.hover.as_ref() == Some(&a) {
        p.fill(r, 10.0, ICON_HOVER);
    }
    p.stroke(r, 10.0, border, 1.0);
    p.hit(r, a);
}

pub const PIN_SLACK_X: f32 = 5.0;
pub const PIN_SLACK_Y: f32 = 6.0;

pub fn pin(p: &mut Painter, f: &App, x: f32, cy: f32) {
    let r = rect(x + 5.0, cy - 11.0, 22.0, 22.0);
    let hot = f.hover == Some(HitAction::Pin) || f.pressed == Some(HitAction::Pin);
    let (fg, bg, glyph) = match (f.pinned(), hot) {
        (true, _) => (0x0A84FF, 0x260A84FF, '\u{E840}'),
        (_, true) => (0xC7C7CC, 0x14FFFFFF, '\u{E718}'),
        _ => (0x8E8E93, 0, '\u{E718}'),
    };
    p.fill(r, 11.0, bg);
    p.glyph(glyph, 11.0, fg, rect(r.left, r.top + 1.0, 22.0, 22.0));
    p.hit(rect(r.left - PIN_SLACK_X, r.top - PIN_SLACK_Y, 22.0 + 2.0 * PIN_SLACK_X, 22.0 + 2.0 * PIN_SLACK_Y), HitAction::Pin);
}

pub fn header(p: &mut Painter, f: &App, x0: f32, inner: f32) {
    let y = TOP_PAD;
    let tile = rect(x0, y, 30.0, 30.0);
    let (held, hot) = (f.pressed == Some(HitAction::Collapse), f.hover == Some(HitAction::Collapse));
    let floating = !f.docked();
    let back = if floating && held { 0x33FFFFFF } else if floating && hot { 0x26FFFFFF } else { 0x14FFFFFF };
    p.boxed(tile, 8.0, back, 0x1CFFFFFF);
    if floating {
        p.fill_rgb(rect(x0 + 9.5, y + 14.1, 11.0, 1.8), 0.9, if hot { 0xF2F2F7 } else { 0xAEAEB2 });
        p.hit(tile, HitAction::Collapse);
    } else {
        p.icon(Icon::Bars, x0 + 7.0, y + 7.0, 16.0, 0xE5E5EA, 2.2);
    }
    let rise = super::super::pages::header_title(p, f, x0 + 40.0, y);
    if rise.is_none() {
        p.alpha = 0.0;
        p.interactive = false;
    }
    let ty = y + rise.unwrap_or(0.0);
    let tw = p.label(&t("AI Usage"), 18.0, BOLD, 0xF5F5F7, x0 + 40.0, ty, 29.0);

    let sx = x0 + 40.0 + tw + 12.0;
    p.ellipse(sx + 4.0, ty + 15.5, 4.0, rgb(f.header.chrome.dot(), 1.0));

    let label = f.header.pill(crate::i18n::lang());
    let alert = f.header.needs_sign_in;
    let lw = p.measure(&label, 12.0, REGULAR);
    let pill_w = 9.0 + 16.0 + 7.0 + lw + 6.0 + if alert { 12.0 } else { 0.0 } + 16.0 + 9.0;
    let pr = rect(x0 + inner - pill_w, y + 1.0, pill_w, 28.0);
    let auto = f.settings.auto_allow && f.settings.ai_requests;
    let state = crate::ui::system::header_notice().unwrap_or_else(|| if auto { t("Auto-allow is on") } else { f.header.text(crate::i18n::lang()) });
    p.text(&state, 12.0, REGULAR, if auto { 0xFF9F0A } else { 0xA1A1A6 }, rect(sx + 14.0, ty, (pr.left - 84.0 - sx - 14.0).max(0.0), 30.0), 0);
    button_box(p, f, pr, HitAction::Accounts, if alert { 0x55FF453A } else { 0x22FFFFFF });
    p.icon(Icon::Person, pr.left + 9.0, y + 7.0, 16.0, 0xC7C7CC, 1.5);
    p.text(&label, 12.0, REGULAR, 0xE5E5EA, rect(pr.left + 32.0, y, lw + 2.0, 30.0), 0);
    let mut cx = pr.left + 32.0 + lw + 6.0;
    if alert {
        p.ellipse(cx + 3.0, y + 15.0, 3.0, rgb(0xFF453A, 1.0));
        cx += 12.0;
    }
    p.icon(Icon::ChevDown, cx, y + 7.0, 16.0, 0x8E8E93, 1.5);

    let rb = rect(pr.left - 8.0 - 30.0, y, 30.0, 30.0);
    button_box(p, f, rb, HitAction::Refresh, 0x22FFFFFF);
    let old = p.push_transform(Matrix3x2::rotation_around(f.spin_angle().unwrap_or(0.0), v2(rb.left + 15.0, y + 15.0)));
    p.icon(Icon::Refresh, rb.left + 7.0, y + 7.0, 16.0, 0xC7C7CC, 1.5);
    p.set_transform(old);

    let ub = rect(rb.left - 8.0 - 30.0, y, 30.0, 30.0);
    button_box(p, f, ub, HitAction::Update, 0x22FFFFFF);
    let newer = crate::ui::system::update_available().is_some();
    let busy = crate::ui::system::update_checking();
    faded(p, if busy { 0.45 } else { 1.0 }, |p| {
        p.icon(Icon::Download, ub.left + 7.0, y + 7.0, 16.0, if newer { 0x30D158 } else { 0xC7C7CC }, 1.5);
    });
    if newer {
        p.ellipse(ub.right - 7.5, ub.top + 7.5, 3.5, rgb(0x30D158, 1.0));
    }
}

pub fn on_header_strip(y: f32) -> bool {
    y <= TOP_PAD + HEADER_H + 4.0
}
