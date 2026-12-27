use std::cell::RefCell;
use std::path::{Path, PathBuf};

use jayos_hooks::mail::{self, SendArgs};
use jayos_hooks::mailbox::{self as mb, Config, Fate, Member, Sent};

use super::draw::rect;
use super::glide::Glide;
use super::kit::{Kit, Panel, PopupKind, REGULAR, SEMIBOLD};
use super::parts::*;
use super::system::Cmd;
use crate::i18n::{t, tf};

const W: f32 = 380.0;
const X0: f32 = 23.0;
const INNER: f32 = 334.0;
const ROW_H: f32 = 46.0;

const ID_BACK: u32 = 2;
const ID_NEXT: u32 = 3;
const ID_FOLDER: u32 = 4;
const ID_SEND: u32 = 6;

thread_local! {
    static PICKED: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

pub fn pick_folder(owner: Option<windows::Win32::Foundation::HWND>) {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
    use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
    let picked = unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        (|| -> windows::core::Result<PathBuf> {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetOptions(d.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            d.Show(owner)?;
            let name = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_string().map(PathBuf::from).unwrap_or_default();
            CoTaskMemFree(Some(name.0 as *const _));
            Ok(path)
        })()
    };
    if let Ok(p) = picked
        && !p.as_os_str().is_empty()
    {
        PICKED.with(|c| *c.borrow_mut() = Some(p));
    }
}

pub(super) fn mail_error(e: &str) -> String {
    if ["the mailbox folder does not exist", "mailbox.json cannot be read or written"].contains(&e) {
        t(e)
    } else if e.contains("inbox is full") {
        t("Their inbox is full. Wait until they have read some.")
    } else if e.contains("letters this hour") {
        t("Too many letters this hour. Try again later.")
    } else {
        e.to_string()
    }
}

pub fn default_dir(cfg: &Config) -> PathBuf {
    if cfg.dir.as_os_str().is_empty() { jayos_core::paths::home().join("JayOS Mailbox") } else { cfg.dir.clone() }
}

type Stage = (Fate, bool);

fn stage_of(letters: &[Sent], path: &Path) -> Option<Stage> {
    let set_aside = |l: &&Sent| l.fate == Fate::Expired && path.file_name().is_some_and(|n| n == l.name.as_str());
    let l = letters.iter().find(|l| l.path == path).or_else(|| letters.iter().find(set_aside))?;
    Some((l.fate, l.listening))
}

#[derive(Default)]
pub struct MailSetup {
    file: PathBuf,
    cfg: Config,
    dir: PathBuf,
    members: Vec<Member>,
    listening: Vec<String>,
    page: u8,
    was_on: bool,
    chosen: Vec<String>,
    target: Option<String>,
    scroll: Glide,
    letter: Option<PathBuf>,
    stage: Option<Stage>,
    error: String,
    h: f32,
}

impl MailSetup {
    pub fn new() -> Self {
        let mut w = Self::at(mb::config_path());
        if let Some(p) = std::env::var("JAYOS_MAILSETUP_PAGE").ok().and_then(|p| p.parse::<u8>().ok()) {
            w.page = p.clamp(1, 3);
        }
        w
    }

    fn at(file: PathBuf) -> Self {
        let mut w = MailSetup { file, page: 1, h: 400.0, ..MailSetup::default() };
        w.reload();
        w.dir = default_dir(&w.cfg);
        w.chosen = w.members.iter().filter(|m| m.on).map(|m| m.session.clone()).collect();
        w.was_on = w.is_on();
        if w.was_on {
            w.page = w.test_page();
        }
        w
    }

    fn test_page(&self) -> u8 {
        if self.pair().is_some() { 3 } else { 2 }
    }

    fn reload(&mut self) {
        self.cfg = Config::load_from(&self.file).unwrap_or_default();
        let known: Vec<String> = self.members.iter().map(|m| m.session.clone()).collect();
        let mut members: Vec<Member> = self.cfg.visible_members(chrono::Utc::now()).into_iter().map(|(_, m)| m.clone()).collect();
        for s in &self.chosen {
            if !members.iter().any(|m| &m.session == s)
                && let Some(m) = self.cfg.member_of(s)
            {
                members.push(m.clone());
            }
        }
        self.chosen.extend(members.iter().filter(|m| m.on && !known.contains(&m.session) && !self.chosen.contains(&m.session)).map(|m| m.session.clone()).collect::<Vec<_>>());
        members.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
        self.members = members;
        self.listening = mb::listening_sessions();
        if let Some(p) = &self.letter
            && let Some(s) = stage_of(&mb::timeline(&self.cfg).letters, p)
        {
            self.stage = Some(s);
        }
        self.scroll.limit(self.max_scroll());
    }

    fn is_on(&self) -> bool {
        self.cfg.enabled && self.cfg.dir.is_dir()
    }

    fn rows(&self) -> Vec<&Member> {
        self.members.iter().filter(|m| self.page != 3 || self.chosen.contains(&m.session)).collect()
    }

    fn pair(&self) -> Option<(&Member, &Member)> {
        let all: Vec<&Member> = self.members.iter().filter(|m| self.chosen.contains(&m.session)).collect();
        let to = all.iter().find(|m| Some(&m.session) == self.target.as_ref()).or(all.first())?;
        let others = || all.iter().filter(|m| m.session != to.session);
        Some((others().find(|m| m.agent != to.agent).or(others().next())?, to))
    }

    fn alone(&self) -> bool {
        self.members.len() < 2
    }

    fn can_go_on(&self) -> bool {
        self.page != 2 || self.alone() || self.pair().is_some()
    }

    fn pick(&mut self, i: usize) {
        let Some(s) = self.rows().get(i).map(|m| m.session.clone()) else { return };
        if self.page == 3 {
            self.target = Some(s);
        } else {
            super::menu::toggle(&mut self.chosen, s);
        }
        self.letter = None;
        self.stage = None;
    }

    fn next(&mut self) -> Vec<Cmd> {
        self.error.clear();
        let done = match self.page {
            1 => mail::enable(&self.file, &self.dir).map(|_| ()),
            2 if !self.alone() => {
                if self.pair().is_none() {
                    return Vec::new();
                }
                let all: Vec<(&str, bool)> = self.members.iter().map(|m| (m.session.as_str(), self.chosen.contains(&m.session))).collect();
                mail::take_part(&self.file, &all).map(|_| ())
            }
            _ => return self.close(),
        };
        match done {
            Ok(()) => {
                self.reload();
                self.page = if self.was_on && self.page == 1 { self.test_page() } else { self.page + 1 };
                self.scroll = Glide::default();
            }
            Err(e) => self.error = mail_error(&e),
        }
        vec![Cmd::Sync]
    }

    fn send_test(&mut self) {
        let Some((a, b)) = self.pair() else { return };
        let args = SendArgs {
            from: a.name.clone(),
            to: b.name.clone(),
            subject: t("Test"),
            body: t("This is a test letter from the JayOS setup. No reply is needed."),
            no_reply: true,
            ..SendArgs::default()
        };
        let to = b.session.clone();
        self.error.clear();
        match mail::send(&self.cfg, &args, chrono::Local::now()) {
            Ok((path, _)) => {
                self.target = Some(to);
                self.letter = Some(path);
                self.stage = Some((Fate::Queued, false));
                self.reload();
            }
            Err(e) => self.error = tf("Not sent: {0}", &[&mail_error(&e)]),
        }
    }

    fn para(&self, k: &Kit, s: &str, c: u32, y: f32) -> f32 {
        y + k.wrap(s, 13.0, REGULAR, c, X0, y, INNER) + 12.0
    }

    fn page_folder(&self, k: &mut Kit, y: f32) -> f32 {
        let path = self.dir.display().to_string();
        let (x, w) = (X0 + 12.0, INNER - 24.0);
        let ph = k.wrap_height(&path, 12.0, REGULAR, w);
        k.fill_rgb(rect(X0, y, INNER, ph + 74.0), 10.0, CARD);
        k.text(&t("Shared folder"), 13.0, SEMIBOLD, WHITE, rect(x, y + 10.0, w, 18.0), 0);
        k.wrap(&path, 12.0, REGULAR, SOFT, x, y + 34.0, w);
        link(k, &t("Choose another folder…"), x, y + ph + 42.0, 22.0, ID_FOLDER);
        let y = y + ph + 86.0;
        if self.is_on() && self.dir != self.cfg.dir {
            return self.para(k, &t("Letters already in the old folder stay there."), ORANGE, y);
        }
        y
    }

    fn max_scroll(&self) -> f32 {
        (self.rows().len() as f32 * ROW_H - self.list_h()).max(0.0)
    }

    fn list_h(&self) -> f32 {
        (self.rows().len() as f32).min(if self.page == 3 { 4.0 } else { 7.0 }) * ROW_H
    }

    fn page_members(&mut self, k: &mut Kit, mut y: f32) -> f32 {
        if self.alone() {
            for line in ["Send any AI a message and it joins", "Codex: run /hooks once to trust JayOS"] {
                y = self.para(k, &t(line), SOFT, y);
            }
        }
        self.list(k, y)
    }

    fn list(&mut self, k: &mut Kit, y: f32) -> f32 {
        let scroll = self.scroll.step();
        let all = self.rows();
        if all.is_empty() {
            return y;
        }
        let to = self.pair().map(|p| &p.1.session);
        let view = rect(X0, y, INNER, self.list_h());
        rows(k, view, 10.0, all.len(), ROW_H, scroll, |k, i, r| {
            let m = all[i];
            let picked = if self.page == 3 { to == Some(&m.session) } else { self.chosen.contains(&m.session) };
            tick(k, X0 + 12.0, r.top + 14.0, picked.then_some(BLUE));
            let x = X0 + 40.0;
            k.text(&m.shown(), 13.0, SEMIBOLD, WHITE, rect(x, r.top + 6.0, INNER - 52.0, 18.0), 0);
            let kind = mb::agent_label(&m.agent);
            let kw = k.measure(kind, 11.5, REGULAR);
            k.text(kind, 11.5, REGULAR, GREY, rect(x, r.top + 24.0, kw + 4.0, 16.0), 0);
            let listens = self.listening.contains(&m.session);
            if !m.on || listens {
                let (state, color) = if m.on { ("Listening", GREEN) } else { ("Off", ORANGE) };
                k.text(&format!("·  {}", t(state)), 11.5, REGULAR, color, rect(x + kw + 8.0, r.top + 24.0, INNER - 60.0 - kw, 16.0), 0);
            }
        });
        view.bottom + 12.0
    }

    fn page_test(&mut self, k: &mut Kit, mut y: f32) -> f32 {
        let Some(name) = self.pair().map(|p| p.1.shown()) else { return y };
        y = self.list(k, y);
        let label = t("Send test letter");
        k.button(rect(X0, y, button_w(k, &label) + 4.0, 30.0), &label, self.letter.is_none(), ID_SEND);
        y += 44.0;
        let Some(stage) = self.stage else { return y };
        let (at, text, color) = match stage {
            (Fate::Queued, false) => (0, "Send {0} a message and it gets the letter", SOFT),
            (Fate::Queued, true) => (1, "", SOFT),
            (Fate::Delivered | Fate::Replied, _) => (2, "", SOFT),
            (Fate::Paused, _) => (0, "Paused: say something to either one", ORANGE),
            (Fate::Expired, _) => (0, "Not delivered within 7 days", ORANGE),
        };
        k.fill_rgb(rect(X0, y, INNER, 106.0), 10.0, CARD);
        for (i, stop) in ["Waiting in line", "Arriving…", "Delivered"].iter().enumerate() {
            let top = y + 14.0 + i as f32 * 30.0;
            if i == at && at < 2 {
                dot(k, rect(X0 + 12.0, top, 18.0, 18.0), BLUE, "");
            } else {
                tick(k, X0 + 12.0, top, (i <= at).then_some(GREEN));
            }
            let (weight, ink) = if i == at { (SEMIBOLD, WHITE) } else { (REGULAR, if i < at { WHITE } else { GREY }) };
            k.text(&t(stop), 12.5, weight, ink, rect(X0 + 40.0, top, INNER - 52.0, 18.0), 0);
        }
        y += 118.0;
        if text.is_empty() { y } else { self.para(k, &tf(text, &[&name]), color, y) }
    }
}

impl Panel for MailSetup {
    fn kind(&self) -> PopupKind {
        PopupKind::MailSetup
    }

    fn size(&self) -> (f32, f32) {
        (W, self.h)
    }

    fn max_size(&self) -> (f32, f32) {
        (W, 640.0)
    }

    fn paint(&mut self, k: &mut Kit) {
        k.sheet(W, self.h);
        let title = t(match self.page {
            1 if self.was_on => "Mailbox folder",
            1 => "Turn on the mailbox",
            2 => "Who takes part",
            _ if self.was_on => "Send test letter",
            _ => "Try it",
        });
        k.text(&title, 15.0, SEMIBOLD, WHITE, rect(X0, 19.0, INNER - 34.0, 26.0), 0);
        k.close_button(X0 + INNER - 22.0, 21.0);
        let foot = self.h - 49.0;
        let mut y = match self.page {
            1 => self.page_folder(k, 60.0),
            2 => self.page_members(k, 60.0),
            _ => self.page_test(k, 60.0),
        };
        if !self.error.is_empty() {
            y = self.para(k, &self.error, RED, y);
        }
        self.h = y + 61.0;
        if self.page > 1 {
            link(k, &t(if self.was_on { "Mailbox folder" } else { "Back" }), X0, foot + 4.0, 22.0, ID_BACK);
        }
        let label = t(match self.page {
            1 if self.was_on && self.dir != self.cfg.dir => "Use this folder",
            1 if !self.is_on() || self.dir != self.cfg.dir => "Turn on and continue",
            2 if !self.alone() => "Continue",
            2 | 3 => "Done",
            _ => "Continue",
        });
        if self.can_go_on() {
            k.end_button(X0 + INNER, foot, (28.0, 30.0), &label, true, ID_NEXT);
        } else {
            let bw = button_w(k, &label);
            let r = rect(X0 + INNER - bw, foot, bw, 30.0);
            faded(k, 0.45, |k| {
                k.fill_rgb(r, 9.0, BLUE);
                k.text(&label, 12.5, SEMIBOLD, 0xFFFFFF, r, 2);
            });
        }
    }

    fn click(&mut self, id: u32) -> Vec<Cmd> {
        match id {
            ID_NEXT => return self.next(),
            ID_BACK => {
                self.page = if self.was_on { 1 } else { self.page.max(2) - 1 };
                self.scroll = Glide::default();
                self.error.clear();
            }
            ID_FOLDER => return vec![Cmd::PickMailFolder],
            ID_SEND => self.send_test(),
            _ => {
                if let Some(i) = row_of(id) {
                    self.pick(i);
                }
            }
        }
        Vec::new()
    }

    fn wheel(&mut self, delta: i32) -> Vec<Cmd> {
        if self.page > 1 {
            self.scroll.wheel(delta, self.max_scroll());
        }
        Vec::new()
    }

    fn animating(&self) -> bool {
        self.scroll.moving()
    }

    fn tick_ms(&self) -> Option<u32> {
        Some(1500)
    }

    fn tick(&mut self) -> Vec<Cmd> {
        self.reload();
        vec![Cmd::Sync]
    }

    fn sync(&mut self, _cx: &super::system::Ctx) {
        if let Some(p) = PICKED.with(|c| c.borrow_mut().take()) {
            self.dir = p;
        }
    }

    fn snap_name(&self) -> String {
        format!("mailsetup-{}", self.page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, set_test_lang};
    use jayos_core::files::Temp;

    fn wizard(d: &Path) -> MailSetup {
        let mut w = MailSetup::at(d.join("mailbox.json"));
        w.dir = d.join("box");
        w
    }

    #[test]
    fn walks_the_steps_and_follows_the_letter() {
        set_test_lang(Some(Lang::En));
        let d = Temp::new("mailsetup-steps");
        let mut w = wizard(&d);
        assert!(!w.is_on());
        w.next();
        assert!(w.page == 2 && w.is_on() && w.cfg.dir == d.join("box"));
        assert!(w.can_go_on() && matches!(w.next()[..], [Cmd::Close(_)]), "nobody yet: they join by themselves");

        for (agent, s) in [("claude", "s1"), ("claude", "s2"), ("codex", "s3"), ("deepseek", "s4")] {
            mail::register(&w.file, agent, s, r"C:\w\App", "", 0).unwrap();
        }
        w.reload();
        assert_eq!(w.chosen.len(), 4);
        let out = w.members.iter().position(|m| m.session == "s2").unwrap();
        w.pick(out);
        w.next();
        assert_eq!((w.page, w.rows().len()), (3, 3));
        assert!(w.cfg.members.iter().all(|m| m.on == (m.session != "s2")));

        let to = w.rows().iter().position(|m| m.session == "s3").unwrap();
        w.pick(to);
        let (from, to) = w.pair().unwrap();
        assert!(to.session == "s3" && from.agent != "codex");
        w.send_test();
        assert_eq!(w.error, "");
        assert_eq!(w.stage, Some((Fate::Queued, false)));
        let letter = w.letter.clone().unwrap();
        let to = w.pair().unwrap().1.clone();
        let mut tl = mb::timeline(&w.cfg);
        tl.letters.iter_mut().for_each(|l| l.listening = l.to.name == to.name);
        assert_eq!(stage_of(&tl.letters, &letter), Some((Fate::Queued, true)));

        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(10);
        assert!(mb::take_at(&w.cfg, &to, later).is_some());
        w.reload();
        assert_eq!(w.stage.map(|s| s.0), Some(Fate::Delivered));
    }

    #[test]
    fn mailbox_errors_are_shown_in_the_users_language() {
        let d = Temp::new("mailsetup-errors");
        let gone = mail::send(&Config { dir: d.join("gone"), ..Config::default() }, &SendArgs::default(), chrono::Local::now()).unwrap_err();
        let unreadable = mail::take_part(&d.join("none.json"), &[]).unwrap_err();
        let full = format!("Codex's inbox is full ({0} letters waiting, max {0}); wait until they have read some", mb::MAX_QUEUED);
        let busy = format!("A and B already exchanged {0} letters this hour (max {0}); try again later", mb::MAX_PER_HOUR);
        set_test_lang(Some(Lang::Zh));
        for e in [&gone, &unreadable, &full, &busy] {
            assert_ne!(&mail_error(e), e);
        }
        assert_eq!(mail_error("the letter is empty"), "the letter is empty");
        set_test_lang(None);
    }

    #[test]
    fn keeps_an_existing_folder() {
        let d = Temp::new("mailsetup-keep");
        mail::enable(&d.join("mailbox.json"), &d.join("mine")).unwrap();
        let w = MailSetup::at(d.join("mailbox.json"));
        assert_eq!(w.dir, d.join("mine"));
        assert!(w.was_on && w.page == 2, "on, with nobody to write to");
        for (agent, s) in [("claude", "s1"), ("codex", "s2")] {
            mail::register(&w.file, agent, s, r"C:\w\App", "", 0).unwrap();
        }
        let mut w = MailSetup::at(d.join("mailbox.json"));
        assert_eq!(w.page, 3);
        w.click(ID_BACK);
        assert_eq!(w.page, 1);
        w.dir = d.join("other");
        w.next();
        assert_eq!((w.page, w.cfg.dir.clone()), (3, d.join("other")));
        assert!(default_dir(&Config::default()).ends_with("JayOS Mailbox"));
    }
}
