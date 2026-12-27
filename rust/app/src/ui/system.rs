use std::cell::RefCell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use jayos_core::model::{ProviderId, ProviderSnapshot, ProviderStatus};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

use super::kit::{self, Panel, Place, PopupKind};
use super::menu::{self, Id, Kind, PageId};
use super::portable::{ask_files, message};
use super::settings::Settings;
use super::shell::place::{cursor_px, info, monitor_at};
use super::{App, State, with_app};
use crate::i18n::{t, tf};
use crate::state::Action;
use crate::update::{Release, SetupFile};

mod types;
pub use types::*;
pub use crate::view::provider_name;

const WM_APP_TRAY: u32 = WM_APP + 40;
const WM_APP_CMD: u32 = WM_APP + 41;
const WM_APP_UPDATE: u32 = WM_APP + 42;
const T_DATA: usize = 1;
const T_UPDATE: usize = 2;
const T_NOTICE: usize = 3;
const T_TIDY: usize = 4;
const TRAY_ID: u32 = 1;

#[derive(Default)]
struct Sys {
    hwnd: Option<HWND>,
    tray: bool,
    taskbar_created: u32,
    tip: String,
    alerts: crate::alerts::Alerts,
    update: Option<Release>,
    checking: bool,
    manual: bool,
    loading: bool,
    notice: Option<(String, Option<Instant>)>,
    seen_version: u64,
    hotkeys_taken: Vec<String>,
    modal: bool,
    queue: Vec<Cmd>,
    skip_up: bool,
    tray_wait: u8,
}

thread_local! {
    static SYS: RefCell<Sys> = RefCell::default();
}

fn sys<T: Default>(f: impl FnOnce(&mut Sys) -> T) -> T {
    SYS.with(|s| s.try_borrow_mut().map(|mut s| f(&mut s)).unwrap_or_default())
}

static UPDATE_RESULT: Mutex<Option<std::result::Result<Option<Release>, String>>> = Mutex::new(None);

pub fn live() -> bool {
    !crate::demo::on() && !kit::offscreen()
}

pub fn update_available() -> Option<String> {
    sys(|s| s.update.as_ref().map(|r| r.version.clone()))
}

pub fn update_checking() -> bool {
    sys(|s| s.loading || s.checking && s.manual)
}

pub fn header_notice() -> Option<String> {
    sys(|s| s.notice.as_ref().map(|n| n.0.clone()))
}

pub fn modal_open() -> bool {
    sys(|s| s.modal)
}

fn main_hwnd() -> Option<HWND> {
    sys(|s| s.hwnd)
}

pub(super) fn modal<T>(f: impl FnOnce(Option<HWND>) -> T) -> T {
    sys(|s| s.modal = true);
    let r = f(kit::hwnd_of(PopupKind::Sheet).or_else(main_hwnd));
    sys(|s| s.modal = false);
    r
}

fn toggle_visible() {
    if with_app(|a| a.sys_toggle_visible()) == Some(true) && !modal_open() {
        for beside_the_notch in [PopupKind::Sheet, PopupKind::Accounts, PopupKind::Picker] {
            kit::close(beside_the_notch);
        }
    }
}

pub(super) fn notice(text: String, secs: u64) {
    sys(|s| s.notice = Some((text, (secs > 0).then(|| Instant::now() + Duration::from_secs(secs)))));
    if let Some(h) = main_hwnd() {
        kit::arm(h, T_NOTICE, 500);
    }
}

pub fn post(cmd: Cmd) {
    sys(|s| s.queue.push(cmd));
    if let Some(h) = main_hwnd() {
        kit::tell(h, WM_APP_CMD, 0);
    }
}

pub fn exec(cmds: Vec<Cmd>) {
    if cmds.is_empty() {
        return;
    }
    let preview_only = cmds.iter().all(|c| matches!(c, Cmd::Preview(_)));
    for c in cmds {
        match c {
            Cmd::Close(k) => kit::close(k),
            Cmd::Open(o) => open_window(o),
            Cmd::Restore => restore_defaults(),
            Cmd::AutoAllow => {
                if super::portable::agreed(&t(super::request::AUTO_TITLE), &t(super::request::AUTO_TEXT)) {
                    with_app(|a| a.turn_on_auto_allow());
                }
            }
            Cmd::SetBrand => set_brand(),
            Cmd::ExportSettings => super::portable::export_dialog(),
            Cmd::ImportSettings => super::portable::import_dialog(),
            Cmd::PlaySound(choice, urgent) => crate::sound::play(&choice, urgent),
            Cmd::AddSounds => crate::sound::import(&super::portable::wav_dialog(), &crate::sound::user_dir()),
            Cmd::ImportSounds(files) => crate::sound::import(&files, &crate::sound::user_dir()),
            Cmd::RemoveSound(name) => crate::sound::remove(&name, &crate::sound::user_dir()),
            Cmd::PickMailFolder => modal(|_| super::mailsetup::pick_folder(kit::hwnd_of(PopupKind::MailSetup))),
            Cmd::Quit => {
                kit::close_all();
                with_app(|a| a.backend.act(Action::Quit));
            }
            other => _ = with_app(|a| a.run_cmd(other)),
        }
    }
    if preview_only {
        return;
    }
    if let Some(cx) = with_app(|a| a.sys_ctx()) {
        kit::sync_all(&cx);
    }
}

struct Anchors {
    gear: Option<(i32, i32)>,
    accounts: Option<(i32, i32)>,
    panel: (i32, i32, i32),
    expanded: bool,
}

impl App {
    pub(super) fn sys_ctx(&self) -> Ctx {
        let st = self.backend.state();
        let (update, checking) = sys(|s| (s.update.clone(), s.checking));
        Ctx {
            settings: self.settings.clone(),
            autostart: crate::autostart::RunKey::current().enabled(),
            update,
            checking,
            accounts: accounts(&st.snapshots, &self.settings.hidden),
            refreshing: st.refreshing.clone(),
            hooks: super::agents::rows(&st.agents_seen),
            mailbox: jayos_hooks::mailbox::Config::load(),
            codex_session: st
                .sessions
                .iter()
                .filter(|s| s.agent == jayos_core::model::AgentKind::Codex)
                .max_by_key(|s| s.since)
                .and_then(|s| s.key.split_once('|').map(|(_, id)| id.to_string())),
            mail_queued: crate::mailwatch::queued(),
            sounds: crate::sound::library(),
            hotkeys_taken: sys(|s| s.hotkeys_taken.clone()),
        }
    }

    pub(super) fn popup_open(&self) -> bool {
        kit::any_open() || modal_open()
    }

    fn anchors(&self) -> Anchors {
        use super::draw::HitAction;
        let (left, top) = self.canvas_origin();
        let find = |a: HitAction| {
            let r = self.hits.iter().find(|h| h.action == a)?.rect;
            Some((left + (r.right * self.scale) as i32, top + (r.bottom * self.scale) as i32))
        };
        let half = (super::draw::panel_w(&self.view) / 2.0 * self.scale) as i32;
        let cx = left + (super::CX * self.scale) as i32;
        Anchors {
            gear: find(HitAction::Settings),
            accounts: find(HitAction::Accounts),
            panel: (cx - half, cx + half, top),
            expanded: matches!(self.state, State::Expanded | State::Expanding),
        }
    }

    pub(super) fn run_cmd(&mut self, c: Cmd) {
        match c {
            Cmd::Settings(s) => self.apply_settings(s.keeping_live(&self.settings)),
            Cmd::Preview(c) => {
                self.res.panel_bg = c.unwrap_or(self.settings.panel_bg);
                self.look_install_palette();
                self.frame();
            }
            Cmd::Autostart(on) => {
                if let Err(e) = crate::autostart::set_enabled(on) {
                    self.say(tf("Could not set open at login: {0}", &[&e]), 8);
                }
            }
            Cmd::Refresh(id) => self.backend.act(Action::Refresh(id)),
            Cmd::Connect(id) => self.backend.act(Action::Connect(id)),
            Cmd::Url(u) => self.open_url(u),
            Cmd::DeepSeekLogin => super::dslogin::open(),
            Cmd::ResetBrand => {
                let own = jayos_core::paths::app_data().join("brand.png");
                if self.settings.brand_image.as_deref().is_some_and(|p| std::path::Path::new(p) == own) {
                    let _ = std::fs::remove_file(&own);
                }
                let mut s = self.settings.clone();
                s.brand_image = None;
                self.apply_settings(s);
            }
            Cmd::Hidden(hide) => self.set_hidden(hide),
            Cmd::Update => self.sys_update_button(),
            Cmd::CopyStats => {
                let text = crate::export::stats_text(&self.backend.state().snapshots, &self.settings.hidden, chrono::Utc::now());
                self.backend.act(Action::CopyText(text));
                self.say(t("Copied"), 3);
            }
            Cmd::CopyText(text) => self.backend.act(Action::CopyText(text)),
            Cmd::CopyPicture => {
                let owner = self.hwnd;
                kit::update(PopupKind::Usage, |p| p.copy(owner));
            }
            Cmd::TestAlert => self.sys_alert(crate::alerts::test_alert()),
            Cmd::DismissAlert => {
                let changed = crate::alerts::dismiss(&self.backend.state().snapshots, &mut self.settings.alert_state);
                self.sys_alerts(Vec::new(), changed);
            }
            Cmd::OpenPanel => self.change(super::shell::Ev::Open, "tray or hotkey"),
            Cmd::FoldPanel => self.change(super::shell::Ev::PanelLeave, "tray or hotkey"),
            Cmd::Hook(agent, on) => super::agents::set(agent, on),
            Cmd::ReinstallHooks => super::agents::reinstall(&self.backend.state().agents_seen),
            Cmd::CopyTheme => self.look_copy_theme(),
            Cmd::ImportTheme => self.look_import_theme(),
            _ => {}
        }
    }

    pub(super) fn apply_settings(&mut self, s: Settings) {
        let (pin_button, pinned) = (s.pin_button, s.pinned);
        let old = std::mem::replace(&mut self.settings, s);
        if old.pin_button != pin_button {
            self.set_pin_button(pin_button);
        }
        if old.pinned != pinned && self.settings.pinned == pinned && pin_button {
            self.settings.pinned = !pinned;
            self.set_pinned(pinned);
        }
        if old.language != self.settings.language {
            crate::i18n::set_lang(self.settings.language);
        }
        self.res.panel_bg = self.settings.panel_bg;
        self.look_apply(&old);
        if old.brand_image != self.settings.brand_image {
            self.sys_load_brand();
        }
        if old.toggle_hotkey != self.settings.toggle_hotkey || old.refresh_hotkey != self.settings.refresh_hotkey {
            register_hotkeys(&self.settings);
        }
        if old.auto_update_check != self.settings.auto_update_check {
            schedule_update_check();
        }
        if old.agent_prefs() != self.settings.agent_prefs() {
            self.backend.act(Action::AgentPrefs(self.settings.agent_prefs()));
        }
        self.insights_settings(&old);
        crate::feed::apply(self.backend.state(), &self.settings);
        self.settings.save();
        self.rebuild_view();
        self.shell_retarget();
        if old.language != self.settings.language || old.hide_personal != self.settings.hide_personal || old.hidden != self.settings.hidden {
            update_tray_tip(&self.shown_snapshots());
        }
    }

    pub(super) fn turn_on_auto_allow(&mut self) {
        self.apply_settings(Settings { auto_allow: true, ..self.settings.clone() });
        self.backend.pump();
    }

    pub(super) fn sys_load_brand(&mut self) {
        let path = self.settings.brand_image.as_deref().filter(|p| !p.is_empty());
        self.res.brand_img = path.and_then(|p| kit::load_bitmap(&self.gfx.dc, &std::fs::read(p).ok()?).ok());
    }

    pub(super) fn say(&mut self, text: String, secs: u64) {
        notice(text, secs);
        self.frame();
    }

    pub(super) fn sys_update_button(&mut self) {
        let (update, loading) = sys(|s| (s.update.clone(), s.loading));
        match update {
            _ if loading => self.frame(),
            Some(Release { setup: Some(file), .. }) if live() => {
                let mb = format!("{:.1}", file.size as f64 / 1e6);
                start_update(file);
                self.say(tf("Downloading: {0} MB", &[&mb]), 0);
            }
            Some(r) => self.backend.act(Action::OpenUrl(r.page)),
            None if start_update_check(true) => self.say(t("Checking for updates…"), 0),
            None => self.frame(),
        }
    }

    fn sys_toggle_visible(&mut self) -> bool {
        let hide = !self.shell.win.user_hidden && self.shell.win.shown;
        self.set_hidden(hide);
        hide
    }

    pub(super) fn sys_alert(&mut self, a: crate::alerts::Alert) {
        if !balloon(&a.title, &a.body, a.critical) {
            self.say(a.body, 4);
        }
    }

    pub(super) fn sys_alerts(&mut self, alerts: Vec<crate::alerts::Alert>, changed: bool) {
        if changed {
            self.settings.save();
        }
        for a in alerts {
            self.sys_alert(a);
        }
    }

    pub(super) fn shown_snapshots(&self) -> Vec<ProviderSnapshot> {
        self.backend.state().snapshots.iter().filter(|s| !self.settings.hidden.contains(&s.id)).cloned().collect()
    }

    fn sys_data_tick(&mut self) {
        self.adopt_agents();
        let st = self.backend.state();
        if !sys(|s| std::mem::replace(&mut s.seen_version, st.version) != st.version) {
            return;
        }
        update_tray_tip(&self.shown_snapshots());
        let enabled = self.settings.show_alerts && tray_ready();
        let (mut alerts, mut changed) = (Vec::new(), false);
        for snap in self.shown_snapshots() {
            let (a, c) = sys(|s| s.alerts.check(&snap, enabled, &mut self.settings.alert_state, chrono::Utc::now()));
            alerts.extend(a);
            changed |= c;
        }
        self.sys_alerts(alerts, changed);
    }

    fn adopt_agents(&mut self) {
        let (met, new) = super::agents::adopt(&self.settings.agents_met, &self.settings.hidden);
        if let Some(note) = new.into_iter().find_map(crate::setup::note) {
            self.say(t(note), 300);
        }
        if met != self.settings.agents_met {
            self.settings.agents_met = met;
            self.settings.save();
        }
    }

    fn sys_restore_defaults(&mut self) -> bool {
        let dir = jayos_core::paths::app_data();
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        for name in ["ui-state.json", "brand.png"] {
            let p = dir.join(name);
            if p.is_file() && std::fs::copy(&p, dir.join(format!("{name}.before-defaults-{stamp}.bak"))).is_err() {
                return false;
            }
        }
        self.apply_settings(self.settings.defaults());
        true
    }
}

fn toggled_off(kind: PopupKind) -> bool {
    if kit::is_open(kind) {
        kit::close(kind);
        return true;
    }
    kit::just_closed_outside(kind)
}

fn open_window(o: Open) {
    let Some((cx, an)) = with_app(|a| (a.sys_ctx(), a.anchors())) else { return };
    let mid = ((an.panel.0 + an.panel.1) / 2, an.panel.2 + 60);
    let center = Place::Center(mid.0, mid.1);
    let (panel, place): (Box<dyn Panel>, Place) = match o {
        Open::Sheet => {
            if toggled_off(PopupKind::Sheet) {
                return;
            }
            let (r, b) = an.gear.unwrap_or((mid.0 + 125, an.panel.2 + 36));
            let page = std::env::var("JAYOS_SHEET_PAGE").ok();
            (Box::new(super::sheet::Sheet::new(cx, page.as_deref())), Place::TopRight(r + 24, b + 4))
        }
        Open::MailSettings => {
            kit::close(PopupKind::Mailbox);
            kit::close(PopupKind::Sheet);
            (Box::new(super::sheet::Sheet::new(cx, Some("mailbox"))), center)
        }
        Open::Accounts => {
            if toggled_off(PopupKind::Accounts) {
                return;
            }
            let (r, b) = an.accounts.unwrap_or((mid.0 + 120, an.panel.2 + 34));
            (Box::new(super::accounts::Accounts::new(cx)), Place::TopRight(r, b + 6))
        }
        Open::Picker => {
            let size = super::picker::SIZE;
            let wa = info(monitor_at(mid, MONITOR_DEFAULTTONEAREST)).rcWork;
            let place = if !an.expanded {
                center
            } else if an.panel.1 + 4 + (size.0 * 1.5) as i32 <= wa.right {
                Place::TopLeft(an.panel.1 + 4, an.panel.2)
            } else {
                Place::TopRight(an.panel.0 - 4, an.panel.2)
            };
            (Box::new(super::picker::Picker::new(cx)), place)
        }
        Open::Wizard(id) => {
            kit::close(PopupKind::Accounts);
            (Box::new(super::wizard::Wizard::new(id, cx)), center)
        }
        Open::Providers => (Box::new(super::choose::Choose::new(cx)), center),
        Open::Mailbox => (Box::new(super::mailbox::Mailbox::new()), center),
        Open::Lab => {
            if kit::is_open(PopupKind::Lab) {
                return;
            }
            (Box::new(super::lab::Lab::new()), Place::Center(mid.0 - 430, mid.1))
        }
        Open::MailSetup => {
            kit::close(PopupKind::Mailbox);
            (Box::new(super::mailsetup::MailSetup::new()), center)
        }
        Open::Usage => {
            let Some(data) = with_app(|a| crate::usage::collect(&a.backend.state().snapshots, &a.settings.hidden)) else { return };
            (Box::new(super::usage::Usage::new(data)), center)
        }
    };
    kit::open(panel, place);
}

fn restore_defaults() {
    let title = t("Restore default settings");
    let ask = t("Restore app preferences to defaults? Accounts, usage history and Windows startup options will be kept.");
    if !message(&title, &ask, true) {
        return;
    }
    if with_app(|a| a.sys_restore_defaults()) == Some(false) {
        message(&title, &t("Default settings could not be restored. Your previous settings backup has been kept."), false);
    }
}

fn set_brand() {
    use windows::Win32::UI::Controls::Dialogs::OPEN_FILENAME_FLAGS;
    let filter = format!("{} (*.png)\0*.png\0{} (*.*)\0*.*\0\0", t("PNG image"), t("All files"));
    let Some(src) = ask_files(false, &t("Set footer brand…"), &filter, OPEN_FILENAME_FLAGS(0), PCWSTR::null()).pop() else { return };
    let dest = jayos_core::paths::app_data().join("brand.png");
    let Ok(picture) = std::fs::read(&src) else { return };
    if with_app(|a| kit::load_bitmap(&a.gfx.dc, &picture).is_err()) == Some(true) {
        return notice(t("This file is not a picture."), 5);
    }
    if std::fs::write(&dest, picture).is_err() {
        return;
    }
    with_app(|a| {
        let mut s = a.settings.clone();
        s.brand_image = Some(dest.display().to_string());
        a.settings.brand_image = None;
        a.apply_settings(s);
    });
}

mod update;
use update::*;

mod tray;
pub use tray::*;

mod hotkeys;
use hotkeys::*;

pub fn start() {
    let Some(hwnd) = kit::window(w!("JayOSSys"), Some(sys_wndproc), WS_EX_TOOLWINDOW, w!("JayOS"), WS_POPUP, (0, 0, 0, 0)) else { return };
    let tc = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    sys(|s| {
        s.hwnd = Some(hwnd);
        s.taskbar_created = tc;
    });
    let first_run = with_app(|a| {
        a.sys_load_brand();
        if a.res.brand_img.is_some() {
            a.frame();
        }
        !a.settings.providers_chosen
    })
    .unwrap_or(false);
    if live() {
        with_app(|a| update_tray_tip(&a.shown_snapshots()));
        tray_add();
        kit::arm(hwnd, T_DATA, 5000);
        kit::arm(hwnd, T_TIDY, crate::mailtidy::FIRST_SECS * 1000);
        if let Some(s) = with_app(|a| a.settings.clone()) {
            register_hotkeys(&s);
            if s.start_hidden {
                with_app(|a| a.set_hidden(true));
            }
        }
    }
    schedule_update_check();
    with_app(|a| crate::feed::apply(a.backend.state(), &a.settings));
    let force = std::env::var("JAYOS_FORCE").unwrap_or_default();
    let forced = match force.as_str() {
        "settings" | "sheet" => Some(Open::Sheet),
        "accounts" => Some(Open::Accounts),
        "picker" | "colour" | "color" => Some(Open::Picker),
        "providers" | "choose" => Some(Open::Providers),
        "usage" => Some(Open::Usage),
        "mailbox" => Some(Open::Mailbox),
        "lab" => Some(Open::Lab),
        "mailsetup" => Some(Open::MailSetup),
        "mailsettings" => Some(Open::MailSettings),
        "wizard" => super::settings::provider(&std::env::var("JAYOS_WIZARD").unwrap_or_else(|_| "claude".into())).map(Open::Wizard),
        _ => None,
    };
    if force == "dslogin" {
        post(Cmd::DeepSeekLogin);
    }
    if let Some(o) = forced.or((first_run && live()).then_some(Open::Providers)) {
        post(Cmd::Open(o));
    }
    if kit::flag("JAYOS_UPDATE_NOW") {
        start_update_check(true);
    }
}

pub fn stop() {
    crate::feed::shutdown();
    kit::close_all();
    tray_remove();
    if let Some(h) = sys(|s| s.hwnd.take()) {
        crate::hotkeys::unregister(h);
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::window;

    #[test]
    fn tray_tip_matches_the_old_text() {
        let mut c = ProviderSnapshot::new(ProviderId::Claude, ProviderStatus::Ok);
        c.account = Some("me@example.com".into());
        c.windows = vec![window("5h", 14.6, 2), window("Week", 65.2, 60)];
        assert_eq!(tray_tip(&[c.clone()]), "AI  me@example.com  5h 15%  Wk 65%");
        c.windows.remove(0);
        assert_eq!(tray_tip(&[c]), "AI  me@example.com  Wk 65%");
    }

    #[test]
    fn a_missing_tray_icon_is_retried_every_sixth_tick() {
        let mut s = Sys::default();
        let due: Vec<bool> = (0..12).map(|_| tray_retry_due(&mut s)).collect();
        assert_eq!(due.iter().filter(|d| **d).count(), 2);
        assert!(due[5] && due[11]);
        s.tray = true;
        assert!(!(0..12).any(|_| tray_retry_due(&mut s)));
    }

    #[test]
    fn the_tray_menu_shows_ampersands() {
        let it = menu::action(Id::Mailbox, "Usage & spend".into()).value("A&B");
        assert_eq!(menu_text(&it), "Usage && spend\tA&&B");
    }

    #[test]
    fn account_states() {
        let mut s = ProviderSnapshot::new(ProviderId::Codex, ProviderStatus::SignedOut);
        assert_eq!(account_state(&s), (AcctState::SignIn, false));
        s.status = ProviderStatus::Error("x".into());
        assert_eq!(account_state(&s).0, AcctState::Error);
        s.windows = vec![window("Week", 1.0, 1)];
        assert_eq!(account_state(&s), (AcctState::SignedIn, true));
        s.status = ProviderStatus::NotInstalled;
        assert_eq!(account_state(&s).0, AcctState::NotSetUp);
        let a = accounts(&[], &[ProviderId::Grok]);
        assert_eq!(a.len(), ProviderId::ALL.len());
        assert!(a.iter().find(|x| x.id == ProviderId::Grok).unwrap().hidden);
        assert_eq!(a[0].state, AcctState::Checking);
    }
}
