use super::motion::{Ease, ease};
use std::path::PathBuf;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use jayos_core::model::{AgentKind, ProviderId};
use jayos_hooks::register::{self, Status};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::choose::provider_list;
use super::draw::rect;
use super::guide;
use super::kit::{self, Kit, Panel, PopupKind, REGULAR, SEMIBOLD, VK_ENTER, VK_ESC};
use super::parts::*;
use super::settings::Settings;
use super::system::Cmd;
use crate::i18n::{self, Lang, t};
use crate::oldver::{self, Old};
use crate::setup::{self, Choices, Env, Line, Mark, Plan};

const W: f32 = 780.0;
const H: f32 = 460.0;
const SIDE: f32 = 250.0;
const X: f32 = SIDE + 36.0;
const RIGHT: f32 = W - 36.0;
const IW: f32 = RIGHT - X;
const ID_NEXT: u32 = 2;
const ID_BACK: u32 = 3;
const ID_LOGIN: u32 = 20;
const ID_REQ: u32 = 21;
const ID_OPEN: u32 = 23;
const ID_KEEP: u32 = 24;
const ID_MAIL: u32 = 25;
const ID_GUIDE: u32 = 26;
const ID_SKIP: u32 = 27;
const ID_LANG0: u32 = 40;
const TURN_MS: f32 = 300.0;
const ROW_H: f32 = 46.0;
const LINE_H: f32 = 28.0;
const STEP_MS: u32 = 260;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Setup,
    Uninstall,
}

const STEP_NAMES: [&str; 8] = ["Welcome", "Choose AIs", "Options", "Install", "Done", "Remove old version", "", "How to use it"];
const P_WELCOME: usize = 0;
const P_CHOOSE: usize = 1;
const P_OPTIONS: usize = 2;
const P_INSTALL: usize = 3;
const P_DONE: usize = 4;
const P_OLD: usize = 5;
const P_GUIDE: usize = 7;
const VK_LEFT: u32 = 0x25;
const VK_RIGHT: u32 = 0x27;

#[derive(Clone, Debug, PartialEq)]
enum Removal {
    Asking,
    Running(usize),
    Failed,
    Done,
}

pub struct Setup {
    mode: Mode,
    env: Env,
    src: PathBuf,
    page: usize,
    want: Choices,
    found: Vec<ProviderId>,
    autostart: bool,
    was_installed: bool,
    old: Option<Old>,
    removal: Removal,
    with_guide: bool,
    guide: usize,
    next: usize,
    lines: Vec<Line>,
    failed: bool,
    open_now: bool,
    keep_settings: bool,
    hooks: Vec<(AgentKind, bool)>,
    stopped: bool,
    work: Option<JoinHandle<Option<Line>>>,
    opened: Instant,
    turned: Instant,
    stepped: Instant,
}

fn detect(env: &Env) -> Vec<ProviderId> {
    let present = |id| setup::agent_of(id).is_some_and(|a| env.hook_status(a) != Status::AgentMissing);
    ProviderId::ALL.iter().copied().filter(|id| super::wizard::installed(*id) || present(*id)).collect()
}

impl Setup {
    pub fn new(mode: Mode, env: Env, src: PathBuf, lang: Lang) -> Self {
        let found = detect(&env);
        let providers = if found.is_empty() { ProviderId::ALL.to_vec() } else { found.clone() };
        let was_installed = env.installed();
        let old = if mode == Mode::Setup { oldver::find(&env) } else { None };
        Setup {
            mode,
            env,
            src,
            page: 0,
            want: Choices { providers, ai_requests: true, language: lang, mailbox: true },
            found,
            autostart: true,
            was_installed,
            old,
            removal: Removal::Asking,
            with_guide: !was_installed,
            guide: 0,
            next: 0,
            lines: Vec::new(),
            failed: false,
            open_now: true,
            keep_settings: true,
            hooks: Vec::new(),
            stopped: false,
            work: None,
            opened: Instant::now(),
            turned: Instant::now(),
            stepped: Instant::now(),
        }
    }

    fn keep(&mut self, mailbox: bool, saved: Option<Settings>) {
        self.autostart = self.env.run_key.enabled();
        self.want.mailbox = mailbox;
        if let Some(s) = saved {
            self.want.ai_requests = s.ai_requests;
            self.want.language = s.language;
            if s.providers_chosen {
                self.want.providers = s.shown();
            }
        }
        for agent in register::MANAGED {
            match self.env.hook_status(agent) {
                Status::Installed | Status::Outdated => self.hooks.push((agent, true)),
                Status::NotInstalled if self.ticked(agent) => self.hooks.push((agent, false)),
                _ => {}
            }
        }
    }

    fn ticked(&self, agent: AgentKind) -> bool {
        self.want.providers.iter().any(|p| setup::agent_of(*p) == Some(agent))
    }

    fn go(&mut self, page: usize) {
        self.page = page;
        self.turned = Instant::now();
    }

    fn pages(&self) -> Vec<usize> {
        let mut v = vec![P_WELCOME, P_CHOOSE, P_OPTIONS, P_INSTALL, P_DONE];
        if self.old.is_some() {
            v.insert(1, P_OLD);
        }
        if self.with_guide {
            v.insert(v.len() - 1, P_GUIDE);
        }
        v
    }

    fn at(&self) -> usize {
        self.pages().iter().position(|p| *p == self.page).unwrap_or(0)
    }

    fn turn_page(&mut self, by: isize) {
        if let Some(p) = self.at().checked_add_signed(by).and_then(|i| self.pages().get(i).copied()) {
            self.go(p);
        }
    }

    fn remove_old(&mut self) {
        let (Some(old), Removal::Running(i)) = (self.old.clone(), self.removal.clone()) else { return };
        let Some(step) = oldver::STEPS.get(i) else {
            self.lines.clear();
            self.removal = Removal::Done;
            return;
        };
        let env = self.env.clone();
        self.run(move || step(&env, &old));
    }

    fn run(&mut self, job: impl FnOnce() -> Option<Line> + Send + 'static) {
        if self.env.live {
            self.work = Some(thread::spawn(job));
        } else {
            self.finished(job());
        }
    }

    fn finished(&mut self, l: Option<Line>) {
        self.stepped = Instant::now();
        if let Removal::Running(i) = self.removal {
            self.removal = if l.iter().any(|l| l.mark == Mark::Fail) { Removal::Failed } else { Removal::Running(i + 1) };
        } else {
            self.failed = setup::aborts(&l);
            self.stopped |= self.next == 0 && l.is_some();
            self.next += 1;
        }
        self.lines.extend(l);
    }

    fn more(&self) -> bool {
        match self.removal {
            Removal::Running(i) => i < oldver::STEPS.len(),
            _ => !self.failed && self.next < setup::steps(&self.plan()).len(),
        }
    }

    fn turn(&self) -> f32 {
        ease(Ease::Out, clock(1.0, self.turned) * 1000.0 / TURN_MS)
    }

    fn plan(&self) -> Plan {
        let wanted = |a: &AgentKind| self.hooks.iter().find(|h| h.0 == *a).map_or_else(|| self.ticked(*a), |h| h.1);
        Plan { agents: register::MANAGED.into_iter().filter(wanted).collect(), autostart: self.autostart, choices: Some(self.want.clone()) }
    }

    fn start_install(&mut self) {
        self.next = 0;
        self.lines.clear();
        self.go(P_INSTALL);
    }

    fn step(&mut self) {
        let plan = self.plan();
        let Some(step) = setup::steps(&plan).get(self.next).copied().filter(|_| !self.failed) else {
            let notes = setup::notes(&self.lines);
            self.lines.extend(notes);
            self.with_guide &= !self.failed && !self.trouble();
            self.turn_page(1);
            return;
        };
        let (env, src) = (self.env.clone(), self.src.clone());
        self.run(move || setup::run_step(&env, &plan, step, &src, &crate::install::stamp()));
    }

    fn marked(&self, mark: Mark) -> impl Iterator<Item = &Line> {
        self.lines.iter().filter(move |l| l.mark == mark)
    }

    fn trouble(&self) -> bool {
        self.marked(Mark::Fail).next().is_some()
    }

    fn uninstall(&mut self) {
        self.lines = setup::uninstall_all(&self.env, self.keep_settings);
        self.go(1);
    }

    pub fn force_page(&mut self, n: usize) {
        match (self.mode, n) {
            (Mode::Uninstall, 1) => self.uninstall(),
            (Mode::Setup, P_INSTALL) => self.start_install(),
            (Mode::Setup, 6) => {
                self.page = P_OLD;
                self.removal = Removal::Running(0);
                while matches!(self.removal, Removal::Running(_)) {
                    self.remove_old();
                }
            }
            (Mode::Setup, P_DONE | P_GUIDE) => {
                self.start_install();
                while self.page == P_INSTALL {
                    self.step();
                }
                self.guide = std::env::var("JAYOS_GUIDE_PAGE").ok().and_then(|p| p.parse::<usize>().ok()).unwrap_or(1).clamp(1, guide::PAGES.len()) - 1;
                self.page = n;
            }
            (_, n) => self.page = n,
        }
    }

    fn reopens(&self) -> bool {
        let wanted = if matches!(self.page, P_GUIDE | P_DONE) && !self.failed { self.open_now } else { self.stopped };
        self.mode == Mode::Setup && wanted && self.env.installed()
    }

    fn running(&self) -> bool {
        self.mode == Mode::Setup && (self.page == P_INSTALL || matches!(self.removal, Removal::Running(_)))
    }

    fn title(&self, k: &Kit, text: &str) {
        k.text(&t(text), 22.0, SEMIBOLD, WHITE, rect(X, 52.0, IW, 30.0), 0);
    }

    fn progress(&self, k: &mut Kit, title: &str, done: usize, of: usize, now: Option<String>) {
        self.title(k, title);
        let came = ease(Ease::Out, clock(1.0, self.stepped) * 1000.0 / STEP_MS as f32);
        let bar = rect(X, 100.0, IW, 6.0);
        k.progress(bar, (done as f32 - 1.0 + came).max(0.0) / of as f32, opaque(RAISED), BLUE);
        let mut y = 124.0;
        for l in self.lines.iter().filter(|l| l.mark != Mark::Note) {
            let (glyph, color) = match l.mark {
                Mark::Ok => ('\u{E73E}', GREEN),
                Mark::Fail => ('\u{E711}', RED),
                _ => ('\u{E738}', GREY),
            };
            k.glyph(glyph, 12.0, color, rect(X, y, 18.0, LINE_H));
            k.text(&l.render(), 13.5, REGULAR, if l.mark == Mark::Fail { RED } else { LIGHT }, rect(X + 28.0, y, IW - 28.0, LINE_H), 0);
            y += LINE_H;
        }
        if let Some(now) = now {
            faded(k, came, |k| {
                spinner(k, X + 2.0, y + 7.0, 14.0, self.turned);
                k.text(&now, 13.5, SEMIBOLD, WHITE, rect(X + 28.0, y, IW - 28.0, LINE_H), 0);
            });
        }
    }

    fn card(&self, k: &Kit, y: f32, h: f32) {
        k.fill_rgb(rect(X - 4.0, y, IW + 8.0, h), 10.0, CARD);
    }

    fn row(&self, k: &mut Kit, y: f32, (label, on, id): (&str, bool, u32)) {
        k.row(rect(X - 4.0, y, IW + 8.0, ROW_H), 8.0, id);
        k.text(&t(label), 13.5, REGULAR, WHITE, rect(X + 8.0, y, IW - 70.0, ROW_H), 0);
        k.switch(X + IW - 46.0, y + (ROW_H - 23.0) / 2.0, if on { 1.0 } else { 0.0 });
    }

    fn failures(&self, k: &Kit, mut y: f32) -> f32 {
        for l in self.marked(Mark::Fail) {
            k.glyph('\u{E711}', 12.0, RED, rect(X, y, 18.0, 20.0));
            y += k.wrap(&l.render(), 13.0, REGULAR, RED, X + 26.0, y, IW - 26.0) + 8.0;
        }
        y
    }

    fn banner(&self, k: &Kit, ok: bool, radius: f32, title: &str) {
        k.circle(X + 20.0, 70.0, radius, opaque(if ok { GREEN } else { RED }));
        k.glyph(if ok { '\u{E73E}' } else { '\u{E711}' }, 16.0, 0xFFFFFF, rect(X, 50.0, 40.0, 40.0));
        k.text(&t(title), 22.0, SEMIBOLD, WHITE, rect(X + 54.0, 50.0, IW - 54.0, 40.0), 0);
    }

    fn side(&self, k: &Kit) {
        k.gradient(rect(3.0, 3.0, SIDE + 20.0, H - 6.0), 15.0, &[(0.0, 0xFF1E2542), (1.0, 0xFF17171B)], (0.0, 0.0), (0.0, H));
        k.fill_rgb(rect(SIDE, 3.0, 24.0, H - 6.0), 0.0, 0x141416);
        k.fill_rgb(rect(SIDE - 0.5, 3.0, 1.0, H - 6.0), 0.0, 0x2A2A2E);

        let (lx, ly, ls) = (34.0, 40.0, 56.0);
        if self.mode == Mode::Setup && self.page == P_WELCOME {
            let beat = (clock(0.0, self.opened) % 2.4) / 2.4;
            let grow = 12.0 * beat;
            let glow = rect(lx - grow, ly - grow, ls + 2.0 * grow, ls + 2.0 * grow);
            k.stroke(glow, 13.0 + 7.0 * beat, (((1.0 - beat) * 110.0) as u32) << 24 | GREEN, 2.0);
        }
        k.app_icon(lx, ly, ls);
        k.text("JayOS", 19.0, SEMIBOLD, WHITE, rect(lx, 108.0, SIDE - 2.0 * lx, 26.0), 0);

        let steps = match self.mode {
            Mode::Setup => self.pages().into_iter().map(|p| t(STEP_NAMES[p])).collect(),
            Mode::Uninstall => vec![t("Uninstall"), t("Done")],
        };
        let last = steps.len() - 1;
        let at = if self.mode == Mode::Setup { self.at() } else { self.page };
        for (i, name) in steps.iter().enumerate() {
            let y = 196.0 + i as f32 * 36.0;
            let (cx, cy) = (lx + 10.0, y + 18.0);
            let dot = rect(cx - 10.0, cy - 10.0, 20.0, 20.0);
            let done = i < at || at == last && !self.failed;
            let here = i == at;
            if done {
                k.circle(cx, cy, 10.0, opaque(GREEN));
                k.glyph('\u{E73E}', 9.5, 0xFFFFFF, dot);
            } else {
                if here {
                    k.circle(cx, cy, 10.0, opaque(if self.failed { RED } else { BLUE }));
                } else {
                    k.stroke(dot, 10.0, 0xFF48484A, 1.5);
                }
                k.text(&(i + 1).to_string(), 11.0, SEMIBOLD, if here { 0xFFFFFF } else { GREY }, dot, 2);
            }
            let (weight, color) = if here { (SEMIBOLD, WHITE) } else if done { (REGULAR, LIGHT) } else { (REGULAR, GREY) };
            k.text(name, 13.0, weight, color, rect(cx + 22.0, y, SIDE - cx - 34.0, 36.0), 0);
        }
    }

    fn button(&self, k: &mut Kit, label: &str, min: f32, primary: bool, id: u32) {
        let label = t(label);
        let w = (k.measure(&label, 12.5, SEMIBOLD) + 44.0).max(min);
        let x = if primary { RIGHT - w } else { X };
        k.button(rect(x, H - 56.0, w, 32.0), &label, primary, id);
    }

    fn footer(&self, k: &mut Kit, back: bool, label: &str) {
        self.button(k, label, 96.0, true, ID_NEXT);
        if back {
            self.button(k, "Back", 80.0, false, ID_BACK);
        }
    }

    fn paint_guide(&self, k: &mut Kit) {
        guide::art(k, self.guide, clock(guide::STILL[self.guide], self.turned), (X, 80.0, IW), (1.0 - self.turn()) * 22.0);
        k.wrap(&t(guide::PAGES[self.guide]), 19.0, SEMIBOLD, WHITE, X, 80.0 + guide::ART_H + 24.0, IW);
        let n = guide::PAGES.len();
        let y = H - 40.0;
        for i in 0..n {
            let x = X + IW / 2.0 + (i as f32 - (n as f32 - 1.0) / 2.0) * 13.0;
            k.circle(x, y, 3.0, opaque(if i == self.guide { WHITE } else { 0x48484A }));
        }
        self.footer(k, self.guide > 0, "Next");
        if self.guide == 0 {
            self.button(k, "Skip", 80.0, false, ID_SKIP);
        }
    }

    fn paint_setup(&self, k: &mut Kit) {
        let turn = self.turn();
        k.alpha = turn;
        k.set_offset((1.0 - turn) * 22.0, 0.0);
        self.paint_page(k);
        k.set_offset(0.0, 0.0);
        k.alpha = 1.0;
    }

    fn paint_page(&self, k: &mut Kit) {
        match self.page {
            P_WELCOME => {
                k.text(&t("Welcome to JayOS"), 28.0, SEMIBOLD, WHITE, rect(X, 140.0, IW, 40.0), 0);
                let mut x = X;
                for (id, lang) in (ID_LANG0..).zip(Lang::ALL) {
                    let name = lang.native_name();
                    let chip = rect(x, 208.0, k.measure(name, 12.5, SEMIBOLD) + 26.0, 30.0);
                    let on = lang == self.want.language;
                    k.fill_rgb(chip, 15.0, if on { BLUE } else if k.is_hover(id) { LIFTED } else { RAISED });
                    k.text(name, 12.5, SEMIBOLD, if on { 0xFFFFFF } else { LIGHT }, chip, 2);
                    k.hit(chip, id);
                    x = chip.right + 8.0;
                }
                self.footer(k, false, if self.was_installed { "Update JayOS" } else { "Get started" });
            }
            P_OLD => {
                match self.removal {
                    Removal::Done => {
                        self.title(k, "The old JayOS is removed");
                        return self.footer(k, true, "Next");
                    }
                    Removal::Running(i) => return self.progress(k, "Uninstalling the old JayOS", i, oldver::STEPS.len(), oldver::DOING.get(i).map(|s| t(s))),
                    Removal::Failed => {
                        self.title(k, "An old JayOS is installed");
                        self.failures(k, 104.0);
                        return self.footer(k, true, "Try again");
                    }
                    Removal::Asking => self.title(k, "An old JayOS is installed"),
                }
                self.card(k, 104.0, 3.0 * ROW_H);
                let what = [('\u{E7E8}', "Closes the old JayOS"), ('\u{E74D}', "Moves its files to the Recycle Bin"), ('\u{E713}', "Its settings are not carried over")];
                for (i, (glyph, text)) in what.into_iter().enumerate() {
                    let row = 104.0 + i as f32 * ROW_H;
                    k.glyph(glyph, 15.0, BLUE, rect(X + 8.0, row, 20.0, ROW_H));
                    k.text(&t(text), 13.5, REGULAR, WHITE, rect(X + 40.0, row, IW - 48.0, ROW_H), 0);
                }
                self.footer(k, true, "Uninstall and continue");
            }
            P_CHOOSE => {
                self.title(k, "Which AIs do you use?");
                let card = rect(X - 4.0, 104.0, IW + 8.0, ProviderId::ALL.len() as f32 * 36.0);
                provider_list(k, card, (12.0, 12.0), &self.want.providers, |p| !self.found.contains(&p));
                self.footer(k, true, "Next");
            }
            P_OPTIONS => {
                self.title(k, "Options");
                self.card(k, 104.0, 3.0 * ROW_H);
                let rows = [
                    ("Open at login", self.autostart, ID_LOGIN),
                    ("Answer AI requests in the notch", self.want.ai_requests, ID_REQ),
                    ("Mailbox: AIs write to each other", self.want.mailbox, ID_MAIL),
                ];
                for (i, row) in rows.into_iter().enumerate() {
                    self.row(k, 104.0 + i as f32 * ROW_H, row);
                }
                self.footer(k, true, "Install");
            }
            P_INSTALL => {
                let steps = setup::steps(&self.plan());
                self.progress(k, "Installing JayOS", self.next, steps.len(), steps.get(self.next).map(|s| s.doing()));
            }
            P_GUIDE => self.paint_guide(k),
            _ => {
                let ok = !self.failed && !self.trouble();
                self.banner(k, ok, 12.0 + 8.0 * self.turn(), if ok { "JayOS is ready" } else if self.failed { "JayOS could not be installed" } else { "Some steps did not finish" });
                let mut y = self.failures(k, 112.0);
                for n in self.marked(Mark::Note) {
                    let text = n.render();
                    let h = k.wrap_height(&text, 13.5, REGULAR, IW - 24.0) + 22.0;
                    k.fill_rgb(rect(X, y, IW, h), 10.0, CARD);
                    k.wrap(&text, 13.5, REGULAR, YELLOW, X + 12.0, y + 11.0, IW - 24.0);
                    y += h + 10.0;
                }
                if ok {
                    self.button(k, "How to use JayOS", 80.0, false, ID_GUIDE);
                }
                if !self.failed {
                    self.row(k, H - 120.0, ("Open JayOS now", self.open_now, ID_OPEN));
                }
                self.footer(k, false, if self.failed { "Close" } else { "Done" });
            }
        }
    }

    fn paint_uninstall(&self, k: &mut Kit) {
        if self.page > 0 {
            let ok = !self.trouble();
            self.banner(k, ok, 20.0, if ok { "JayOS is uninstalled" } else { "JayOS is only partly uninstalled" });
            self.failures(k, 112.0);
            return self.footer(k, false, "Done");
        }
        self.title(k, "Uninstall JayOS");
        self.card(k, 104.0, ROW_H);
        self.row(k, 104.0, ("Keep my settings", self.keep_settings, ID_KEEP));
        self.button(k, "Cancel", 90.0, false, ID_BACK);
        self.button(k, "Uninstall", 110.0, true, ID_NEXT);
    }
}

impl Panel for Setup {
    fn kind(&self) -> PopupKind {
        PopupKind::Setup
    }

    fn can_close(&self) -> bool {
        !self.running()
    }

    fn size(&self) -> (f32, f32) {
        (W, H)
    }

    fn paint(&mut self, k: &mut Kit) {
        k.sheet(W, H);
        self.side(k);
        match self.mode {
            Mode::Setup => self.paint_setup(k),
            Mode::Uninstall => self.paint_uninstall(k),
        }
        if !self.running() {
            k.close_button(W - 44.0, 18.0);
        }
    }

    fn close(&mut self) -> Vec<Cmd> {
        if self.page != P_GUIDE {
            return vec![Cmd::Close(PopupKind::Setup)];
        }
        self.go(P_DONE);
        Vec::new()
    }

    fn click(&mut self, id: u32) -> Vec<Cmd> {
        match (id, self.mode) {
            (ID_SKIP, _) => return self.close(),
            (ID_GUIDE, _) => {
                self.with_guide = true;
                self.guide = 0;
                self.go(P_GUIDE);
            }
            (ID_NEXT, Mode::Uninstall) if self.page == 0 => self.uninstall(),
            (ID_NEXT | ID_BACK, Mode::Uninstall) => return self.close(),
            (ID_NEXT, Mode::Setup) => match self.page {
                P_WELCOME | P_CHOOSE => self.turn_page(1),
                P_OLD => match self.removal {
                    Removal::Done => self.turn_page(1),
                    Removal::Running(_) => {}
                    Removal::Asking | Removal::Failed => {
                        self.lines.clear();
                        self.removal = Removal::Running(0);
                    }
                },
                P_OPTIONS => self.start_install(),
                P_GUIDE if self.guide + 1 < guide::PAGES.len() => {
                    self.guide += 1;
                    self.go(P_GUIDE);
                }
                P_GUIDE => self.turn_page(1),
                P_DONE => return self.close(),
                _ => {}
            },
            (ID_BACK, Mode::Setup) => {
                if self.page == P_GUIDE && self.guide > 0 {
                    self.guide -= 1;
                    self.go(P_GUIDE);
                }
                if matches!(self.page, P_OLD | P_CHOOSE | P_OPTIONS) && !self.running() {
                    self.turn_page(-1);
                }
            }
            (ID_LOGIN, _) => self.autostart = !self.autostart,
            (ID_REQ, _) => self.want.ai_requests = !self.want.ai_requests,
            (ID_OPEN, _) => self.open_now = !self.open_now,
            (ID_KEEP, _) => self.keep_settings = !self.keep_settings,
            (ID_MAIL, _) => self.want.mailbox = !self.want.mailbox,
            _ => {
                if let Some(l) = id.checked_sub(ID_LANG0).and_then(|i| Lang::ALL.get(i as usize)) {
                    self.want.language = *l;
                    i18n::set_lang(*l);
                }
                if self.page == P_CHOOSE
                    && let Some(p) = row_of(id).and_then(|i| ProviderId::ALL.get(i))
                {
                    super::menu::toggle(&mut self.want.providers, *p);
                }
            }
        }
        Vec::new()
    }

    fn key(&mut self, vk: u32) -> Vec<Cmd> {
        match vk {
            VK_ESC if !self.running() => self.close(),
            VK_LEFT if self.page == P_GUIDE => self.click(ID_BACK),
            VK_RIGHT if self.page == P_GUIDE => self.click(ID_NEXT),
            VK_ENTER if !self.running() => self.click(ID_NEXT),
            _ => Vec::new(),
        }
    }

    fn animating(&self) -> bool {
        !kit::offscreen() && (self.running() || self.turned.elapsed().as_secs_f32() * 1000.0 < TURN_MS + 40.0 || (self.mode == Mode::Setup && matches!(self.page, P_WELCOME | P_GUIDE)))
    }

    fn tick_ms(&self) -> Option<u32> {
        (self.mode == Mode::Setup).then_some(STEP_MS)
    }

    fn tick(&mut self) -> Vec<Cmd> {
        if self.work.as_ref().is_some_and(|w| !w.is_finished()) {
            return Vec::new();
        }
        if let Some(l) = self.work.take().and_then(|w| w.join().ok()) {
            self.finished(l);
            if !self.more() {
                return Vec::new();
            }
        }
        if matches!(self.removal, Removal::Running(_)) {
            self.remove_old();
        } else if self.running() {
            self.step();
        }
        Vec::new()
    }

    fn closing(&mut self) -> Vec<Cmd> {
        if let Some(l) = self.work.take().and_then(|w| w.join().ok()) {
            self.finished(l);
        }
        if self.reopens() {
            setup::launch(&self.env);
        }
        unsafe { PostQuitMessage(0) };
        Vec::new()
    }

    fn snap_name(&self) -> String {
        let n = if self.page == P_GUIDE { self.guide + 1 } else { self.lines.len() };
        format!("{}-{}-{n}", if self.mode == Mode::Setup { "setup" } else { "uninstall" }, self.page)
    }
}

fn clock(still: f32, since: Instant) -> f32 {
    if kit::offscreen() { still } else { since.elapsed().as_secs_f32() }
}

fn os_lang() -> Lang {
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff;
    match id {
        0x04 => Lang::Zh,
        0x11 => Lang::Ja,
        0x0c => Lang::Fr,
        0x12 => Lang::Ko,
        _ => Lang::En,
    }
}

pub fn run(mode: Mode) -> i32 {
    let forced = std::env::var("JAYOS_FORCE").is_ok_and(|v| v == "setup" || v == "uninstall");
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let asked = std::env::var("JAYOS_LANG").ok().map(|c| Lang::from_code(&c));
    let me = std::env::current_exe().unwrap_or_default();
    let env = if forced {
        let root = jayos_core::paths::app_data().join("setup-test");
        let _ = std::fs::create_dir_all(root.join(".claude"));
        let _ = std::fs::create_dir_all(root.join(".codex"));
        let env = Env::sandbox(&root, "snapshot");
        if std::env::var_os("JAYOS_SETUP_OLD").is_some() {
            oldver::plant(&env);
        }
        env
    } else {
        Env::real()
    };
    let mut panel = Setup::new(mode, env, me, asked.unwrap_or_else(os_lang));
    if panel.was_installed && panel.env.live {
        let saved = jayos_core::paths::app_data().join("ui-state.json").is_file().then(Settings::load);
        if mode == Mode::Setup {
            panel.keep(jayos_hooks::mailbox::Config::load().is_some_and(|c| c.enabled), saved);
        } else if let Some(s) = saved {
            panel.want.language = s.language;
        }
    }
    panel.want.language = asked.unwrap_or(panel.want.language);
    i18n::set_lang(panel.want.language);
    if let Some(n) = std::env::var("JAYOS_SETUP_PAGE").ok().and_then(|v| v.parse().ok()) {
        panel.force_page(n);
    }
    if !kit::open(Box::new(panel), kit::Place::Center(0, 0)) {
        return 1;
    }
    let window = kit::hwnd_of(PopupKind::Setup);
    let deadline = (kit::offscreen() && std::env::var_os("JAYOS_SNAPSHOT").is_some()).then(|| Instant::now() + Duration::from_millis(4000));
    let mut msg = MSG::default();
    unsafe {
        loop {
            if let Some(d) = deadline
                && !PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE).as_bool()
            {
                if Instant::now() > d {
                    kit::close_all();
                    return 0;
                }
                std::thread::sleep(Duration::from_millis(15));
                continue;
            }
            if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                return 0;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if window.is_some_and(|w| !IsWindow(Some(w)).as_bool()) {
                kit::close(PopupKind::Setup);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::Sandbox;

    fn panel(name: &str) -> (Setup, Sandbox) {
        let s = Sandbox::new(&format!("ui-{name}"));
        s.dir(".claude");
        (Setup::new(Mode::Setup, s.env.clone(), s.file("src.exe", "exe"), Lang::En), s)
    }

    #[test]
    fn the_wizard_walks_to_the_done_page() {
        let (mut p, _s) = panel("walk");
        p.click(ID_NEXT);
        p.click(ID_NEXT);
        assert_eq!(p.page, P_OPTIONS);
        p.click(ID_LOGIN);
        assert!(!p.autostart);
        p.click(ID_NEXT);
        assert_eq!(p.page, P_INSTALL);
        for _ in 0..40 {
            p.tick();
        }
        assert_eq!((p.page, p.guide), (P_GUIDE, 0));
        assert!(!p.failed);
        assert!(p.env.exe().is_file());
        for vk in [VK_RIGHT, VK_LEFT, VK_LEFT] {
            p.key(vk);
        }
        assert_eq!((p.page, p.guide), (P_GUIDE, 0));
        for _ in 0..guide::PAGES.len() {
            p.click(ID_NEXT);
        }
        assert_eq!(p.page, P_DONE);
        p.click(ID_GUIDE);
        assert!(p.page == P_GUIDE && p.key(VK_ESC).is_empty());
        assert_eq!(p.page, P_DONE);
        assert!(!Setup::new(Mode::Setup, p.env.clone(), PathBuf::new(), Lang::En).pages().contains(&P_GUIDE));
        assert!(p.env.run_key.get().is_none(), "open at login was switched off");
    }

    #[test]
    fn an_old_version_is_removed_before_anything_is_installed() {
        let (mut p, _s) = panel("old");
        oldver::plant(&p.env);
        let mut p = Setup::new(Mode::Setup, p.env.clone(), std::mem::take(&mut p.src), Lang::En);
        p.click(ID_NEXT);
        assert_eq!((p.page, &p.removal), (P_OLD, &Removal::Asking));
        p.tick();
        assert!(oldver::find(&p.env).is_some(), "only after a click");

        let good = std::fs::read(&p.env.hooks.claude_settings).unwrap();
        std::fs::write(&p.env.hooks.claude_settings, "{").unwrap();
        p.click(ID_NEXT);
        assert!(p.running());
        for _ in 0..9 {
            p.tick();
        }
        assert_eq!((p.page, &p.removal), (P_OLD, &Removal::Failed));
        std::fs::write(&p.env.hooks.claude_settings, good).unwrap();
        p.click(ID_NEXT);
        for _ in 0..9 {
            p.tick();
        }
        assert_eq!(p.removal, Removal::Done);
        assert!(oldver::find(&p.env).is_none() && !p.env.exe().exists());

        for _ in 0..3 {
            p.click(ID_NEXT);
        }
        assert_eq!(p.page, P_INSTALL);
        for _ in 0..40 {
            p.tick();
        }
        assert_eq!(p.page, P_GUIDE);
        p.click(ID_SKIP);
        assert_eq!(p.page, P_DONE);
        assert!(!p.failed && p.env.exe().is_file());
    }

    #[test]
    fn an_update_starts_from_what_is_installed() {
        let (mut p, s) = panel("keep");
        for dir in [".codex", ".gemini", ".dsh"] {
            s.dir(dir);
        }
        for agent in [AgentKind::Claude, AgentKind::Antigravity] {
            register::install(agent, &p.env.hooks, &p.env.exe()).unwrap();
        }
        let saved = Settings { hidden: vec![ProviderId::Grok, ProviderId::DeepSeek, ProviderId::Antigravity], providers_chosen: true, ai_requests: false, language: Lang::Ja, ..Settings::default() };
        p.keep(false, Some(saved.clone()));
        let plan = p.plan();
        let c = plan.choices.clone().unwrap();
        assert!(!plan.autostart && !c.mailbox && !c.ai_requests && c.language == Lang::Ja);
        assert_eq!(plan.agents, vec![AgentKind::Claude, AgentKind::Antigravity], "hooks that are in are refreshed, hooks the user took out stay out");
        let mut after = saved.clone();
        setup::apply_choices(&mut after, &c);
        assert_eq!(after, saved);
        p.page = P_CHOOSE;
        p.click(ID_ROW + ProviderId::ALL.iter().position(|id| *id == ProviderId::DeepSeek).unwrap() as u32);
        assert!(p.plan().agents.contains(&AgentKind::DeepSeek), "an AI ticked in the wizard gets its hooks");
    }

    #[test]
    fn an_ai_without_a_command_line_counts_when_its_folder_is_there() {
        let (p, s) = panel("found");
        s.dir(".gemini");
        s.dir(".codex");
        let found = detect(&p.env);
        assert!(found.contains(&ProviderId::Claude) && found.contains(&ProviderId::Codex) && found.contains(&ProviderId::Antigravity));
    }

    #[test]
    fn closing_reopens_a_jayos_that_was_closed_or_asked_for() {
        let (mut p, _s) = panel("reopen");
        std::fs::create_dir_all(&p.env.bin_dir).unwrap();
        std::fs::write(p.env.exe(), "exe").unwrap();
        assert!(!p.reopens(), "nothing was closed yet");
        (p.failed, p.stopped) = (true, true);
        assert!(p.reopens(), "a failed or abandoned update leaves the old one running");
        (p.failed, p.stopped, p.page) = (false, false, P_GUIDE);
        assert!(p.reopens(), "closing the guide after a new install still opens JayOS");
        p.page = P_DONE;
        assert!(p.reopens());
        p.open_now = false;
        assert!(!p.reopens());
    }

    #[test]
    fn unchecking_an_ai_skips_its_hooks() {
        let (mut p, _s) = panel("skip");
        p.want.providers = vec![ProviderId::Codex];
        let plan = p.plan();
        assert_eq!(plan.agents, vec![jayos_core::model::AgentKind::Codex]);
    }
}
