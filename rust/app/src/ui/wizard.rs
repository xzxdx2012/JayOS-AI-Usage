use jayos_core::model::ProviderId;
use std::time::{Duration, Instant};

use super::draw::rect;
use super::kit::{Kit, Panel, PopupKind, REGULAR, SEMIBOLD};
use super::menu::links;
use super::parts::*;
use super::system::{AcctState, Cmd, Ctx, provider_name};
use crate::getcli::{self, Stage};
use crate::i18n::{Lang, lang, t, tf};

const W: f32 = 380.0;
const X0: f32 = 23.0;
const INNER: f32 = 334.0;
const TEXT_X: f32 = X0 + 12.0 + 26.0;
const TEXT_W: f32 = INNER - 24.0 - 26.0;

const ID_STEP1: u32 = 2;
const ID_STEP2: u32 = 3;
const ID_RECHECK: u32 = 4;
const ID_DONE: u32 = 5;
const ID_COPY: u32 = 6;
const ID_INSTALL: u32 = 7;
const ID_STOP: u32 = 8;
const MB: f32 = 1_048_576.0;
const CHECK_SHOWN: Duration = Duration::from_millis(800);
const CHECK_LIMIT: Duration = Duration::from_secs(20);
const RESULT_SHOWN: Duration = Duration::from_secs(4);

pub use crate::openapp::installed;

pub struct Profile {
    pub name: &'static str,
    site: &'static str,
    install: &'static str,
}

pub fn profile(id: ProviderId) -> Profile {
    let (name, site, install) = match id {
        ProviderId::Claude => ("Claude Code", links(id).3, "irm https://claude.ai/install.ps1 | iex"),
        ProviderId::Codex => ("Codex", links(id).3, "irm https://chatgpt.com/codex/install.ps1 | iex"),
        ProviderId::Grok => ("Grok Bot", links(id).3, "irm https://x.ai/cli/install.ps1 | iex"),
        ProviderId::Antigravity => ("Antigravity", links(id).3, "irm https://antigravity.google/cli/install.ps1 | iex"),
        ProviderId::Cursor => (
            "Cursor",
            "https://cursor.com/download",
            "Get-Setup 'https://api2.cursor.sh/updates/download/golden/win32-x64-user/cursor/latest' '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /MERGETASKS=!runcode'",
        ),
        ProviderId::DeepSeek => (
            "DeepSeek Harness",
            if lang() == Lang::Zh { "https://www.deepseek.com/download/" } else { "https://www.deepseek.com/en/download/" },
            "Get-Setup 'https://download.deepseek.com/desktop/dsh-latest-windows-x64.exe' '/S'",
        ),
    };
    Profile { name, site, install }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Check {
    Idle,
    Busy(Instant),
    Told(Instant),
}

#[derive(Default)]
struct Step {
    title: String,
    text: String,
    button: Option<String>,
    done: bool,
    disabled: bool,
    install: bool,
    failed: bool,
    running: bool,
}

pub struct Wizard {
    id: ProviderId,
    cx: Ctx,
    installed: bool,
    login_started: bool,
    copied: bool,
    ticks: u32,
    h: f32,
    opened: Instant,
    job: Option<Stage>,
    bar: f32,
    check: Check,
}

impl Wizard {
    pub fn new(id: ProviderId, cx: Ctx) -> Self {
        let mut w = Wizard { id, cx, installed: false, login_started: false, copied: false, ticks: 0, h: 300.0, opened: Instant::now(), job: None, bar: 0.0, check: Check::Idle };
        w.look();
        w
    }

    fn look(&mut self) {
        self.job = getcli::stage(self.id);
        self.installed = !self.running() && installed(self.id);
    }

    fn running(&self) -> bool {
        self.job.as_ref().is_some_and(|s| !matches!(s, Stage::Failed(_)))
    }

    fn state(&self) -> (AcctState, bool) {
        self.cx.account(self.id).map_or((AcctState::Checking, false), |a| (a.state, a.stale))
    }

    fn command(&self) -> Option<&'static str> {
        Some(profile(self.id).install).filter(|c| c.starts_with("irm "))
    }

    fn signed_in(&self) -> bool {
        self.state() == (AcctState::SignedIn, false)
    }

    fn needs_install(&self) -> bool {
        !self.installed && self.id != ProviderId::DeepSeek
    }

    fn follow_check(&mut self) {
        match self.check {
            Check::Busy(at) if at.elapsed() >= CHECK_SHOWN && (!self.cx.refreshing.contains(&self.id) || at.elapsed() >= CHECK_LIMIT) => self.check = Check::Told(Instant::now()),
            Check::Told(at) if at.elapsed() >= RESULT_SHOWN => self.check = Check::Idle,
            _ => {}
        }
    }

    fn result(&self) -> (&'static str, u32) {
        match self.state() {
            (AcctState::SignedIn, false) if !self.needs_install() => ("Signed in", GREEN),
            _ if self.needs_install() => ("Not installed", SOFT),
            (AcctState::Error, _) | (AcctState::SignedIn, true) => ("Error", ORANGE),
            _ => ("Not signed in", ORANGE),
        }
    }

    fn draw_check(&self, k: &mut Kit, y: f32) {
        if let Check::Busy(since) = self.check {
            spinner(k, X0, y + 8.0, 14.0, since);
            return k.text(&t("Checking…"), 13.0, REGULAR, SOFT, rect(X0 + 22.0, y, 180.0, 30.0), 0);
        }
        link(k, &t("Check again"), X0, y, 30.0, ID_RECHECK);
        if let Check::Told(_) = self.check {
            let (text, color) = self.result();
            k.text(&t(text), 13.0, SEMIBOLD, color, rect(X0 + k.measure(&t("Check again"), 12.0, REGULAR) + 16.0, y, 150.0, 30.0), 0);
        }
    }

    fn steps(&self) -> (Step, Step) {
        let p = profile(self.id);
        let ok = self.signed_in();
        let running = self.running();
        let job = self.job.as_ref().filter(|_| !self.installed);
        let s1 = Step {
            title: tf("Install {0}", &[&p.name]),
            text: match job {
                Some(Stage::Failed(why)) if why.is_empty() => tf("Could not install {0}", &[&p.name]),
                Some(Stage::Failed(why)) => t(why),
                _ => String::new(),
            },
            button: (!self.installed && !running).then(|| tf("Open {0} website", &[&p.name])),
            done: self.installed,
            install: !self.installed && !running,
            failed: job.is_some() && !running,
            running,
            ..Step::default()
        };
        let (title, button) = match self.id {
            ProviderId::Codex => (t("Sign in with your ChatGPT account"), tf("Sign in to {0}", &[&p.name])),
            ProviderId::Cursor => (tf("Sign in inside {0}", &[&p.name]), tf("Open {0}", &[&p.name])),
            id => {
                let name = if id == ProviderId::DeepSeek { "DeepSeek" } else { provider_name(id) };
                (tf("Sign in to your {0} account", &[&name]), tf("Sign in to {0}", &[&name]))
            }
        };
        let s2 = Step { title, button: Some(button), done: !self.needs_install() && ok, disabled: self.needs_install(), ..Step::default() };
        (s1, s2)
    }

    fn status(&self) -> Option<(String, u32)> {
        if self.signed_in() || self.needs_install() {
            None
        } else if self.state().0 == AcctState::SignedIn {
            Some((t("The last refresh failed"), ORANGE))
        } else {
            self.login_started.then(|| (t("Waiting for you to sign in…"), GREY))
        }
    }

    fn step_height(&self, k: &Kit, s: &Step, status: Option<&str>) -> f32 {
        let mut h = 28.0;
        if !s.text.is_empty() {
            h += 6.0 + k.wrap_height(&s.text, 12.5, REGULAR, TEXT_W);
        }
        if s.running {
            h += 12.0 + 6.0 + 6.0 + 16.0 + 10.0 + 26.0;
        }
        h += 36.0 * (u32::from(s.install) + u32::from(s.button.is_some())) as f32;
        if let Some(text) = status {
            h += 8.0 + k.wrap_height(text, 12.5, REGULAR, TEXT_W);
        }
        h + 12.0
    }

    fn draw_step(&self, k: &mut Kit, n: u32, s: &Step, y: f32) -> f32 {
        let status = if n == 2 { self.status() } else { None };
        let h = self.step_height(k, s, status.as_ref().map(|s| s.0.as_str()));
        faded(k, if s.disabled { 0.45 } else { 1.0 }, |k| {
            k.fill_rgb(rect(X0, y, INNER, h), 10.0, CARD);
            let (color, mark) = if s.done { (GREEN, "\u{2713}".to_string()) } else { (BLUE, n.to_string()) };
            dot(k, rect(X0 + 12.0, y + 10.0, 18.0, 18.0), color, &mark);
            k.text(&s.title, 13.0, SEMIBOLD, WHITE, rect(TEXT_X, y + 10.0, TEXT_W, 18.0), 0);
            let mut y = y + 28.0;
            if !s.text.is_empty() {
                y += 6.0 + k.wrap(&s.text, 12.5, REGULAR, if s.failed { ORANGE } else { SOFT }, TEXT_X, y + 6.0, TEXT_W);
            }
            if s.running
                && let Some(stage) = &self.job
            {
                y += 12.0;
                self.draw_progress(k, stage, y);
                y += 6.0 + 6.0 + 16.0 + 10.0;
                let label = t("Cancel");
                let r = rect(TEXT_X, y, k.measure(&label, 12.0, SEMIBOLD) + 24.0, 26.0);
                if *stage == Stage::Finishing {
                    faded(k, 0.4, |k| {
                        k.fill_rgb(r, 9.0, RAISED);
                        k.text(&label, 12.5, SEMIBOLD, WHITE, r, 2);
                    });
                } else {
                    k.button(r, &label, false, ID_STOP);
                }
                y += 26.0;
            }
            if s.install {
                y += 10.0;
                let mut x = TEXT_X;
                let copy = (if self.copied { "Copied" } else { "Copy command" }, false, ID_COPY);
                for (label, primary, id) in std::iter::once((if s.failed { "Try again" } else { "Install for me" }, true, ID_INSTALL)).chain(self.command().map(|_| copy)) {
                    let label = t(label);
                    let w = k.measure(&label, 12.0, SEMIBOLD) + 24.0;
                    k.button(rect(x, y, w, 26.0), &label, primary, id);
                    x += w + 8.0;
                }
                y += 26.0;
            }
            if let Some(b) = &s.button {
                y += 10.0;
                let id = if n == 1 { ID_STEP1 } else { ID_STEP2 };
                let w = k.measure(b, 12.0, SEMIBOLD);
                let (extra, back, ink) = if n == 2 { (24.0, BLUE, 0xFFFFFF) } else { (40.0, RAISED, BLUE) };
                let r = rect(TEXT_X, y, w + extra, 26.0);
                faded(k, if !s.disabled && k.is_hover(id) { 0.85 } else { 1.0 }, |k| {
                    k.fill_rgb(r, 8.0, back);
                    k.text(b, 12.0, SEMIBOLD, ink, rect(r.left + 12.0, y, w + 2.0, 26.0), 0);
                    if back == RAISED {
                        k.glyph('\u{E8A7}', 10.0, BLUE, rect(r.left + w + 16.0, y + 7.0, 12.0, 12.0));
                    }
                });
                if !s.disabled {
                    k.hit(r, id);
                }
                y += 26.0;
            }
            if let Some((text, color)) = &status {
                k.wrap(text, 12.5, REGULAR, *color, TEXT_X, y + 8.0, TEXT_W);
            }
        });
        h
    }

    fn draw_progress(&self, k: &Kit, stage: &Stage, y: f32) {
        let track = rect(TEXT_X, y, TEXT_W, 6.0);
        let clock = self.opened.elapsed().as_secs_f32();
        let (text, part) = match stage {
            Stage::Loading { file, total } => {
                let done = std::fs::metadata(file).map_or(0, |m| m.len()) as f32 / MB;
                match *total as f32 / MB {
                    0.0 => (tf("Downloading: {0} MB", &[&format!("{done:.0}")]), None),
                    all => (tf("Downloading: {0} of {1} MB", &[&format!("{done:.0}"), &format!("{all:.0}")]), Some(self.bar)),
                }
            }
            Stage::Finishing => (t("Downloaded. Checking and setting up…"), None),
            _ => (t("Connecting to the official server…"), None),
        };
        k.fill_rgb(track, 3.0, RAISED);
        k.push_clip(track, 3.0);
        if let Some(part) = part {
            let w = TEXT_W * part;
            k.fill_rgb(rect(TEXT_X, y, w, 6.0), 3.0, BLUE);
            k.push_clip(rect(TEXT_X, y, w, 6.0), 3.0);
            k.fill(rect(TEXT_X - 50.0 + (w + 50.0) * (clock / 1.6).fract(), y, 50.0, 6.0), 3.0, 0x40FFFFFF);
            k.pop_clip();
        } else {
            k.fill_rgb(rect(TEXT_X - 90.0 + (TEXT_W + 90.0) * (clock / 1.4).fract(), y, 90.0, 6.0), 3.0, BLUE);
        }
        k.pop_clip();
        let line = rect(TEXT_X, y + 12.0, TEXT_W, 16.0);
        k.text(&text, 12.5, REGULAR, SOFT, line, 0);
        if let Some(part) = part {
            k.text(&format!("{:.0}%", (part * 100.0).floor()), 11.5, SEMIBOLD, WHITE, line, 1);
        }
    }

    fn layout_height(&self, k: &Kit) -> f32 {
        let (s1, s2) = self.steps();
        let status = self.status();
        19.0 + 26.0 + 14.0 + self.step_height(k, &s1, None) + 10.0 + self.step_height(k, &s2, status.as_ref().map(|s| s.0.as_str())) + 12.0 + 30.0 + 18.0 + 3.0
    }
}

impl Panel for Wizard {
    fn kind(&self) -> PopupKind {
        PopupKind::Wizard
    }

    fn size(&self) -> (f32, f32) {
        (W, self.h)
    }

    fn max_size(&self) -> (f32, f32) {
        (W, 640.0)
    }

    fn paint(&mut self, k: &mut Kit) {
        self.job = getcli::stage(self.id).or(self.job.take());
        match &self.job {
            Some(Stage::Loading { file, total }) if *total > 0 => {
                let part = (std::fs::metadata(file).map_or(0, |m| m.len()) as f32 / *total as f32).min(1.0);
                self.bar += (part - self.bar) * if part < self.bar || super::kit::offscreen() { 1.0 } else { 0.12 };
            }
            _ => self.bar = 0.0,
        }
        self.follow_check();
        self.h = self.layout_height(k).min(640.0);
        k.sheet(W, self.h);
        let mut y = 19.0;
        k.provider_tile(self.id, X0, y, 26.0, 7.0);
        k.text(&tf("Connect {0}", &[&profile(self.id).name]), 15.0, SEMIBOLD, WHITE, rect(X0 + 36.0, y, INNER - 70.0, 26.0), 0);
        k.close_button(X0 + INNER - 22.0, y + 2.0);
        y += 26.0 + 14.0;
        let (s1, s2) = self.steps();
        y += self.draw_step(k, 1, &s1, y) + 10.0;
        y += self.draw_step(k, 2, &s2, y) + 12.0;
        self.draw_check(k, y);
        let ok = self.signed_in() && !self.needs_install();
        let label = t(if ok { "Done" } else { "Close" });
        k.end_button(X0 + INNER, y, (28.0, 30.0), &label, ok, ID_DONE);
    }

    fn click(&mut self, id: u32) -> Vec<Cmd> {
        match id {
            ID_DONE => self.close(),
            ID_RECHECK => {
                self.look();
                self.check = Check::Busy(Instant::now());
                self.cx.refreshing.push(self.id);
                vec![Cmd::Refresh(Some(self.id)), Cmd::Sync]
            }
            ID_STEP1 if !self.installed => vec![Cmd::Url(profile(self.id).site.into())],
            ID_STEP2 if self.id == ProviderId::DeepSeek => vec![Cmd::DeepSeekLogin, Cmd::Close(PopupKind::Wizard)],
            ID_STEP1 | ID_STEP2 => {
                self.login_started = true;
                vec![Cmd::Connect(self.id), Cmd::Sync]
            }
            ID_COPY => {
                self.copied = true;
                self.command().map(|c| Cmd::CopyText(c.into())).into_iter().collect()
            }
            ID_INSTALL => {
                getcli::start(self.id, profile(self.id).install, installed);
                self.look();
                vec![Cmd::Sync]
            }
            ID_STOP => {
                getcli::cancel(self.id);
                self.look();
                vec![Cmd::Sync]
            }
            _ => Vec::new(),
        }
    }

    fn animating(&self) -> bool {
        !super::kit::offscreen() && (self.running() || matches!(self.check, Check::Busy(_)))
    }

    fn tick_ms(&self) -> Option<u32> {
        Some(1500)
    }

    fn tick(&mut self) -> Vec<Cmd> {
        self.ticks += 1;
        let was = self.installed;
        self.look();
        if self.running() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if self.installed && !was || self.login_started && !self.signed_in() && self.ticks.is_multiple_of(3) {
            out.push(Cmd::Refresh(Some(self.id)));
        }
        out.push(Cmd::Sync);
        out
    }

    fn sync(&mut self, cx: &Ctx) {
        self.cx = cx.clone();
    }

    fn snap_name(&self) -> String {
        format!("wizard-{}", super::settings::key(self.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::settings::Settings;
    use crate::ui::system::Account;

    fn wiz(id: ProviderId, state: AcctState, installed: bool) -> Wizard {
        let mut cx = Ctx::for_tests(Settings::default());
        cx.accounts = vec![Account { id, state, stale: false, hidden: false }];
        let mut w = Wizard::new(id, cx);
        (w.installed, w.job) = (installed, None);
        w
    }

    #[test]
    fn a_status_shows_only_when_it_matters() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let says = |w: &Wizard| w.status().map_or(String::new(), |s| s.0);
        assert_eq!(says(&wiz(ProviderId::Claude, AcctState::SignIn, false)), "");
        assert_eq!(says(&wiz(ProviderId::Claude, AcctState::SignIn, true)), "");
        assert_eq!(says(&wiz(ProviderId::Claude, AcctState::SignedIn, true)), "");
        let mut w = wiz(ProviderId::Codex, AcctState::SignIn, true);
        w.login_started = true;
        assert!(says(&w).starts_with("Waiting for you"));
        w.cx.accounts[0].state = AcctState::SignedIn;
        assert_eq!(says(&w), "");
        w.cx.accounts[0].stale = true;
        assert_eq!(says(&w), "The last refresh failed");
        let (s1, s2) = wiz(ProviderId::Claude, AcctState::Checking, false).steps();
        assert!(s1.button.is_some() && s2.disabled);
    }

    #[test]
    fn installing_shows_progress_instead_of_the_command() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let mut w = wiz(ProviderId::Codex, AcctState::NotInstalled, false);
        let (s1, s2) = w.steps();
        assert!(s1.install && s1.text.is_empty() && !s1.running && s2.disabled);
        w.job = Some(Stage::Finishing);
        let (s1, s2) = w.steps();
        assert!(s1.running && !s1.install && s1.button.is_none() && s2.disabled);
        w.job = Some(Stage::Failed("no network".into()));
        let (s1, _) = w.steps();
        assert!(s1.failed && s1.install && s1.text == "no network");
    }

    #[test]
    fn checking_again_shows_that_it_works_and_what_it_found() {
        let ago = |ms| Instant::now() - Duration::from_millis(ms);
        let mut w = wiz(ProviderId::Codex, AcctState::NotSetUp, false);
        assert!(matches!(w.click(ID_RECHECK)[..], [Cmd::Refresh(Some(ProviderId::Codex)), Cmd::Sync]));
        w.follow_check();
        assert!(matches!(w.check, Check::Busy(_)), "it turns for a moment at least");
        w.check = Check::Busy(ago(900));
        w.follow_check();
        assert!(matches!(w.check, Check::Busy(_)), "the answer is not there yet");
        w.cx.refreshing.clear();
        w.follow_check();
        assert!(matches!(w.check, Check::Told(_)));
        w.installed = false;
        assert_eq!(w.result().0, "Not installed");
        w.installed = true;
        assert_eq!(w.result().0, "Not signed in");
        w.cx.accounts[0].state = AcctState::SignedIn;
        assert_eq!(w.result().0, "Signed in");
        w.check = Check::Told(ago(4100));
        w.follow_check();
        assert_eq!(w.check, Check::Idle);
        (w.check, w.cx.refreshing) = (Check::Busy(ago(20_100)), vec![ProviderId::Codex]);
        w.follow_check();
        assert!(matches!(w.check, Check::Told(_)), "it never turns for ever");
    }

    #[test]
    fn an_installed_deepseek_harness_keeps_its_two_steps() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let (s1, s2) = wiz(ProviderId::DeepSeek, AcctState::Harness, true).steps();
        assert!(s1.title == "Install DeepSeek Harness" && s1.done && s1.button.is_none() && !s1.install);
        assert!(s2.title == "Sign in to your DeepSeek account" && !s2.done && !s2.disabled);
    }

    #[test]
    fn every_ai_can_be_installed_or_looked_up() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        for id in ProviderId::ALL {
            let w = wiz(id, AcctState::NotInstalled, false);
            let (s1, _) = w.steps();
            assert!(s1.install && s1.button.is_some_and(|b| b.ends_with("website")), "{id:?}");
            assert_eq!(w.command().is_none(), matches!(id, ProviderId::Cursor | ProviderId::DeepSeek), "{id:?}");
            assert!(profile(id).site.starts_with("https://"), "{id:?}");
        }
    }

    #[test]
    fn deepseek_never_asks_for_a_key() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let w = wiz(ProviderId::DeepSeek, AcctState::NotInstalled, false);
        let (s1, s2) = w.steps();
        assert!(!s2.disabled && s2.button.as_deref() == Some("Sign in to DeepSeek"));
        for s in [&s1.text, &s2.text, &s1.title, &s2.title] {
            assert!(!s.to_lowercase().contains("paste"), "{s}");
        }
        let mut w = w;
        assert!(matches!(w.click(ID_STEP2)[..], [Cmd::DeepSeekLogin, Cmd::Close(PopupKind::Wizard)]), "the login window is not left under the wizard");
    }
}
