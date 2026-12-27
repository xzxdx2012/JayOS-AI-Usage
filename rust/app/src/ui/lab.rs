use std::process::{Child, Command};

use jayos_core::model::ProviderId;

use super::draw::rect;
use super::kit::{Kit, Panel, PopupKind, REGULAR, SEMIBOLD};
use super::parts::*;
use super::system::{Cmd, Open};
use crate::i18n::{t, tf};

const W: f32 = 620.0;
const X0: f32 = 22.0;
const INNER: f32 = W - 2.0 * X0;
const CHIP_H: f32 = 28.0;
const GAP: f32 = 8.0;

const ID_END: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Window(Open),
    Sandbox(&'static str, bool),
    Demo(&'static str),
    State(&'static str, &'static str),
}

struct Group {
    title: String,
    entries: Vec<(String, Act)>,
}

fn group(title: &str, entries: &[(&str, Act)]) -> Group {
    Group { title: t(title), entries: entries.iter().map(|(label, act)| (t(label), *act)).collect() }
}

fn groups() -> [Group; 4] {
    use Act::*;
    let mut windows = group(
        "Windows",
        &[
            ("Accounts", Window(Open::Accounts)),
            ("Choose AIs", Window(Open::Providers)),
            ("Mailbox", Window(Open::Mailbox)),
            ("Mailbox setup", Window(Open::MailSetup)),
            ("Usage & spend", Window(Open::Usage)),
            ("Colour picker", Window(Open::Picker)),
            ("Settings", Window(Open::Sheet)),
        ],
    );
    windows.entries.extend(ProviderId::ALL.map(|id| (tf("Connect {0}", &[&super::wizard::profile(id).name]), Window(Open::Wizard(id)))));
    [
        group(
            "Install and uninstall (sandbox)",
            &[
                ("Install wizard (fresh PC)", Sandbox("setup", true)),
                ("Install wizard (update)", Sandbox("setup", false)),
                ("Uninstall wizard", Sandbox("uninstall", false)),
            ],
        ),
        windows,
        group(
            "Request and notice cards (demo)",
            &[
                ("Run a command", Demo("permission")),
                ("Edit a file", Demo("edit")),
                ("Too long to show", Demo("truncated")),
                ("Confirmed in the app", Demo("inapp")),
                ("Allow and remember", Demo("scoped")),
                ("DeepSeek approval", Demo("dsh")),
                ("One question", Demo("question")),
                ("Several questions", Demo("questions")),
                ("Suggested answers", Demo("continue")),
                ("Notice: done", Demo("notice-done")),
                ("Notice: a question", Demo("notice-ask")),
                ("Notice: needs approval", Demo("notice-permission")),
                ("Notice: waiting", Demo("notice-idle")),
                ("Notice: needs input", Demo("notice-input")),
            ],
        ),
        group(
            "Notch and panel states (demo)",
            &[
                ("Everything normal", Demo("none")),
                ("Refreshing", State("JAYOS_DEMO_REFRESH", "1")),
                ("Loading", State("JAYOS_DEMO_STATUS", "loading")),
                ("Stale data", State("JAYOS_DEMO_STATUS", "stale")),
                ("Needs sign-in", State("JAYOS_DEMO_STATUS", "signin")),
                ("Error", State("JAYOS_DEMO_STATUS", "error")),
                ("Service incident", State("JAYOS_DEMO_INCIDENT", "1")),
                ("No sessions", State("JAYOS_DEMO_SESSIONS", "none")),
                ("A letter on its way", State("JAYOS_DEMO_RELAY", "arriving")),
                ("Music page", State("JAYOS_PAGE", "music")),
                ("Shelf page", State("JAYOS_PAGE", "shelf")),
            ],
        ),
    ]
}

fn lab_dir() -> std::path::PathBuf {
    jayos_core::paths::app_data().join("lab")
}

fn spawn(act: Act) -> Option<Child> {
    let mut c = Command::new(std::env::current_exe().ok()?);
    c.env("LOCALAPPDATA", lab_dir());
    for k in ["JAYOS_FORCE", "JAYOS_DEMO", "JAYOS_DEMO_REQ", "JAYOS_OFFSCREEN", "JAYOS_SNAPSHOT"] {
        c.env_remove(k);
    }
    match act {
        Act::Window(_) => return None,
        Act::Sandbox(wizard, _) => c.env("JAYOS_FORCE", wizard),
        Act::Demo(request) => c.env("JAYOS_DEMO", "1").env("JAYOS_DEMO_REQ", request),
        Act::State(key, value) => c.env("JAYOS_DEMO", "1").env("JAYOS_DEMO_REQ", "none").env(key, value),
    };
    c.spawn().ok()
}

pub struct Lab {
    groups: [Group; 4],
    child: Option<Child>,
    hid: bool,
    h: f32,
}

impl Lab {
    pub fn new() -> Self {
        Lab { groups: groups(), child: None, hid: false, h: 600.0 }
    }

    fn act(&self, index: usize) -> Option<Act> {
        self.groups.iter().flat_map(|g| &g.entries).nth(index).map(|e| e.1)
    }

    fn end(&mut self) -> Vec<Cmd> {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if std::mem::take(&mut self.hid) { vec![Cmd::Hidden(false)] } else { Vec::new() }
    }

    fn running(&mut self) -> bool {
        self.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }
}

impl Panel for Lab {
    fn kind(&self) -> PopupKind {
        PopupKind::Lab
    }

    fn size(&self) -> (f32, f32) {
        (W, self.h)
    }

    fn max_size(&self) -> (f32, f32) {
        (W, 820.0)
    }

    fn paint(&mut self, k: &mut Kit) {
        k.sheet(W, self.h);
        k.text(&t("Interface lab"), 20.0, SEMIBOLD, WHITE, rect(X0, 18.0, INNER - 200.0, 28.0), 0);
        k.close_button(X0 + INNER - 22.0, 20.0);
        let mut y = 64.0;
        if self.running() {
            let bar = rect(X0, y, INNER, 40.0);
            k.fill_rgb(bar, 10.0, 0x1E2A3A);
            let end = t("End it");
            let bw = k.measure(&end, 12.0, SEMIBOLD) + 24.0;
            k.text(&t(if self.hid { "A demo notch is running. Your real notch is hidden." } else { "A sandbox window is open." }), 12.5, REGULAR, LIGHT, rect(X0 + 12.0, y, INNER - bw - 34.0, 40.0), 0);
            k.button(rect(X0 + INNER - bw - 8.0, y + 7.0, bw, 26.0), &end, true, ID_END);
            y += 50.0;
        }
        let mut id = ID_ROW;
        for g in &self.groups {
            k.text(&g.title, 14.0, SEMIBOLD, WHITE, rect(X0, y, INNER, 20.0), 0);
            y += 28.0;
            let mut x = X0;
            for (label, _) in &g.entries {
                let w = k.measure(label, 12.5, REGULAR) + 24.0;
                if x > X0 && x + w > X0 + INNER {
                    x = X0;
                    y += CHIP_H + GAP;
                }
                let chip = rect(x, y, w, CHIP_H);
                k.fill_rgb(chip, 9.0, if k.is_pressed(id) { BLUE } else if k.is_hover(id) { LIFTED } else { RAISED });
                k.text(label, 12.5, REGULAR, WHITE, chip, 2);
                k.hit(chip, id);
                x += w + GAP;
                id += 1;
            }
            y += CHIP_H + 20.0;
        }
        self.h = (y + 4.0).min(820.0);
    }

    fn click(&mut self, id: u32) -> Vec<Cmd> {
        if id == ID_END {
            return self.end();
        }
        let Some(act) = row_of(id).and_then(|i| self.act(i)) else { return Vec::new() };
        if let Act::Window(o) = act {
            return vec![Cmd::Open(o)];
        }
        let mut out = self.end();
        if let Act::Sandbox(_, true) = act {
            let _ = std::fs::remove_dir_all(lab_dir().join("JayOS").join("setup-test"));
            crate::setup::delete_tree(r"Software\JayOS-Test\snapshot");
        }
        self.child = spawn(act);
        self.hid = self.child.is_some() && !matches!(act, Act::Sandbox(..));
        if self.hid {
            out.clear();
        }
        out.push(if self.hid { Cmd::Hidden(true) } else { Cmd::Sync });
        out
    }

    fn tick_ms(&self) -> Option<u32> {
        Some(500)
    }

    fn tick(&mut self) -> Vec<Cmd> {
        if self.child.is_some() && !self.running() {
            return [self.end(), vec![Cmd::Sync]].concat();
        }
        Vec::new()
    }

    fn closing(&mut self) -> Vec<Cmd> {
        self.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_has_a_translated_label_and_a_place() {
        let g = groups();
        let n: usize = g.iter().map(|x| x.entries.len()).sum();
        let lab = Lab::new();
        assert!(lab.act(n - 1).is_some() && lab.act(n).is_none());
        assert!(g.iter().flat_map(|x| &x.entries).all(|e| !e.0.is_empty()));
    }

    #[test]
    fn demos_never_use_the_real_data_folder() {
        assert!(lab_dir().ends_with("lab"));
        for (label, act) in groups().iter().skip(2).flat_map(|x| &x.entries) {
            assert!(matches!(act, Act::Demo(_) | Act::State(..)), "{label}");
        }
    }
}
