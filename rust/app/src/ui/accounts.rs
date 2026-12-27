use jayos_core::model::ProviderId;

use super::draw::rect;
use super::kit::{Kit, Panel, PopupKind, REGULAR, SEMIBOLD};
use super::parts::*;
use super::system::{Cmd, Ctx, Open, provider_name};
use crate::i18n::t;
use crate::view::Icon;

const W: f32 = 290.0;
const PAD: f32 = 6.0;
const HEAD_H: f32 = 28.0;
const ROW_H: f32 = 34.0;
const ID_REFRESH: u32 = 1;

pub struct Accounts {
    cx: Ctx,
}

impl Accounts {
    pub fn new(cx: Ctx) -> Self {
        Accounts { cx }
    }

    fn height(&self) -> f32 {
        PAD + HEAD_H + self.cx.accounts.len() as f32 * ROW_H + 9.0 + ROW_H + PAD
    }
}

impl Panel for Accounts {
    fn kind(&self) -> PopupKind {
        PopupKind::Accounts
    }

    fn size(&self) -> (f32, f32) {
        (W, self.height())
    }

    fn max_size(&self) -> (f32, f32) {
        (W, PAD * 2.0 + HEAD_H + (ProviderId::ALL.len() as f32 + 1.0) * ROW_H + 9.0)
    }

    fn paint(&mut self, k: &mut Kit) {
        let h = self.height();
        let card = rect(1.0, 1.0, W - 2.0, h - 2.0);
        k.boxed(card, 12.0, opaque(CARD), 0xFF3A3A3E);
        let x = PAD;
        let w = W - 2.0 * PAD;
        k.text(&t("Accounts").to_uppercase(), 10.0, SEMIBOLD, GREY, rect(x + 12.0, PAD + 4.0, w, HEAD_H - 4.0), 0);
        let mut y = PAD + HEAD_H;
        for (i, a) in self.cx.accounts.iter().enumerate() {
            let r = rect(x, y, w, ROW_H);
            k.row(r, 7.0, ID_ROW + i as u32);
            k.provider_tile(a.id, x + 10.0, y + 8.0, 18.0, 4.5);
            let state = a.state.text();
            let sw = k.measure(&state, 12.0, REGULAR).min(150.0);
            k.text(&state, 12.0, REGULAR, a.color(), rect(r.right - 12.0 - sw, y, sw + 1.0, ROW_H), 1);
            let name = provider_name(a.id);
            let (name, color) = if a.hidden { (format!("{name} {}", t("(hidden)")), 0xA1A1A6) } else { (name.to_string(), WHITE) };
            k.text(&name, 12.5, REGULAR, color, rect(x + 38.0, y, r.right - 20.0 - sw - x - 38.0, ROW_H), 0);
            y += ROW_H;
        }
        k.fill_rgb(rect(x + 10.0, y + 4.0, w - 20.0, 1.0), 0.0, 0x38383A);
        y += 9.0;
        k.row(rect(x, y, w, ROW_H), 7.0, ID_REFRESH);
        k.line_icon(Icon::Refresh.data(), x + 11.0, y + 9.0, 16.0, PALE, 1.5);
        k.text(&t("Refresh now"), 12.5, REGULAR, WHITE, rect(x + 38.0, y, w - 50.0, ROW_H), 0);
    }

    fn click(&mut self, id: u32) -> Vec<Cmd> {
        if id == ID_REFRESH {
            return vec![Cmd::Close(PopupKind::Accounts), Cmd::Refresh(None)];
        }
        match row_of(id).and_then(|i| self.cx.accounts.get(i)) {
            Some(a) => vec![Cmd::Close(PopupKind::Accounts), Cmd::Open(Open::Wizard(a.id))],
            None => Vec::new(),
        }
    }

    fn sync(&mut self, cx: &Ctx) {
        self.cx = cx.clone();
    }

    fn close_on_deactivate(&self) -> bool {
        true
    }
}
