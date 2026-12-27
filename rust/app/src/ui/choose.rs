use jayos_core::model::ProviderId;

use super::draw::rect;
use super::kit::{Kit, Panel, PopupKind, R, REGULAR, SEMIBOLD, VK_ENTER, VK_ESC};
use super::menu::toggle;
use super::parts::*;
use super::system::{Account, Cmd, Ctx, provider_name};
use crate::i18n::t;

const W: f32 = 340.0;
const ROW_H: f32 = 34.0;
const ROWS_H: f32 = ProviderId::ALL.len() as f32 * ROW_H;
const TOP: f32 = 60.0;
const H: f32 = TOP + ROWS_H + 70.0;
const ID_CONTINUE: u32 = 2;

pub struct Choose {
    cx: Ctx,
    checked: Vec<ProviderId>,
    first_run: bool,
    done: bool,
}

fn defaults(cx: &Ctx) -> Vec<ProviderId> {
    let found: Vec<ProviderId> = cx.accounts.iter().filter(|a| !a.missing()).map(|a| a.id).collect();
    if found.is_empty() { ProviderId::ALL.to_vec() } else { found }
}

pub fn provider_list(k: &mut Kit, card: R, (left, right): (f32, f32), chosen: &[ProviderId], missing: impl Fn(ProviderId) -> bool) {
    k.fill_rgb(card, 10.0, CARD);
    let h = (card.bottom - card.top) / ProviderId::ALL.len() as f32;
    let x = card.left + left;
    for (i, id) in ProviderId::ALL.into_iter().enumerate() {
        let y = card.top + i as f32 * h;
        k.row(rect(card.left, y, card.right - card.left, h), 8.0, ID_ROW + i as u32);
        let cb = rect(x, y + (h - 16.0) / 2.0, 16.0, 16.0);
        if chosen.contains(&id) {
            k.fill_rgb(cb, 4.0, BLUE);
            k.glyph('\u{E73E}', 10.0, 0xFFFFFF, cb);
        } else {
            k.stroke(cb, 4.0, 0xFF636366, 1.5);
        }
        let x = x + left + 16.0;
        k.provider_tile(id, x, y + (h - 20.0) / 2.0, 20.0, 5.0);
        k.text(provider_name(id), 12.5, REGULAR, WHITE, rect(x + 30.0, y, 150.0, h), 0);
        if missing(id) {
            k.text(&t("Not installed"), 11.5, REGULAR, GREY, rect(card.right - right - 132.0, y, 132.0, h), 1);
        }
    }
}

impl Choose {
    pub fn new(cx: Ctx) -> Self {
        let first_run = !cx.settings.providers_chosen;
        let checked = if first_run { defaults(&cx) } else { cx.settings.shown() };
        Choose { cx, checked, first_run, done: false }
    }

    fn result(&self, checked: &[ProviderId]) -> Vec<Cmd> {
        let mut s = self.cx.settings.clone();
        s.show_only(checked);
        vec![Cmd::Settings(Box::new(s))]
    }
}

impl Panel for Choose {
    fn kind(&self) -> PopupKind {
        PopupKind::Providers
    }

    fn size(&self) -> (f32, f32) {
        (W, H)
    }

    fn paint(&mut self, k: &mut Kit) {
        k.sheet(W, H);
        let x = 22.0;
        let w = W - 44.0;
        k.text(&t("Which AIs do you use?"), 15.0, SEMIBOLD, WHITE, rect(x, 20.0, w - 30.0, 22.0), 0);
        k.close_button(W - 22.0 - 22.0, 20.0);
        let missing = |id| self.cx.account(id).is_some_and(Account::missing);
        provider_list(k, rect(x - 4.0, TOP, w + 8.0, ROWS_H), (10.0, 14.0), &self.checked, missing);
        k.end_button(W - 22.0, TOP + ROWS_H + 18.0, (40.0, 32.0), &t("Continue"), true, ID_CONTINUE);
    }

    fn click(&mut self, id: u32) -> Vec<Cmd> {
        match id {
            ID_CONTINUE => {
                self.done = true;
                let mut c = self.result(&self.checked);
                c.push(Cmd::Close(PopupKind::Providers));
                c
            }
            _ => {
                if let Some(p) = row_of(id).and_then(|i| ProviderId::ALL.get(i)) {
                    toggle(&mut self.checked, *p);
                }
                Vec::new()
            }
        }
    }

    fn key(&mut self, vk: u32) -> Vec<Cmd> {
        match vk {
            VK_ESC => self.close(),
            VK_ENTER => self.click(ID_CONTINUE),
            _ => Vec::new(),
        }
    }

    fn sync(&mut self, cx: &Ctx) {
        self.cx = cx.clone();
    }

    fn closing(&mut self) -> Vec<Cmd> {
        if self.first_run && !self.done { self.result(&defaults(&self.cx)) } else { Vec::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::settings::Settings;
    use crate::ui::system::AcctState;

    #[test]
    fn continue_hides_the_unchecked_and_keeps_one() {
        let mut cx = Ctx::for_tests(Settings::default());
        cx.accounts[1].state = AcctState::SignedIn;
        let mut c = Choose::new(cx);
        assert!(c.first_run);
        c.checked = vec![ProviderId::Claude];
        let Cmd::Settings(s) = &c.result(&c.checked)[0] else { panic!() };
        assert!(s.providers_chosen);
        assert_eq!(s.hidden.len(), ProviderId::ALL.len() - 1);
        let Cmd::Settings(s) = &c.result(&[])[0] else { panic!() };
        assert!(!s.hidden.contains(&ProviderId::Codex));
        assert!(!c.closing().is_empty(), "first run: closing applies defaults");
    }
}
