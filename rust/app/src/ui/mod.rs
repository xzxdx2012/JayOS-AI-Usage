pub mod deck;
pub mod draw;
mod insights;
pub mod gfx;
mod glide;
mod guide;
mod lab;
mod memory;
#[cfg(feature = "perf")]
mod perf;
pub mod motion;
pub mod pages;
pub mod path;
pub mod request;
pub mod settings;
pub mod shell;
pub mod status;
pub mod strip;
mod textcache;
mod accounts;
pub mod agents;
mod choose;
pub mod kit;
pub mod look;
pub mod menu;
mod picker;
pub mod setup;
mod sheet;
pub mod system;
mod wizard;
mod picture;
mod portable;
mod mailbox;
pub(crate) mod mailsetup;
mod parts;
pub mod dslogin;
mod usage;

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Instant;

use windows::Win32::Foundation::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

use crate::state::{Action, Backend, WM_APP_DATA, WM_APP_SHOW};
use crate::view::View;
use draw::{Hit, HitAction, Res};
use gfx::Gfx;
use motion::{Engine, F, Nv};
use shell::{Force, State};
use request::RequestCard;

const CANVAS_W: f32 = 760.0;
const CANVAS_H: f32 = 720.0;
const CX: f32 = CANVAS_W / 2.0;

const TIMER_ANIM: usize = 1;
const TIMER_POLL: usize = 2;
const TIMER_PUMP: usize = 3;
const TIMER_TICK: usize = 4;
const TIMER_HOLD: usize = 5;
const TIMER_REMIND: usize = 7;
const TIMER_SHAKE: usize = 90;
const TIMER_STRIP: usize = 91;
const TIMER_RELAY: usize = 92;

const WM_APP_DPI: u32 = WM_APP + 0x40;

pub struct App {
    hwnd: HWND,
    gfx: Gfx,
    res: Res,
    backend: Box<dyn Backend>,
    view: View,
    version: u64,
    scale: f32,
    nv: Nv,
    motion: Option<Engine>,
    state: State,
    hero: usize,
    notch_w: f32,
    shell: shell::Shell,
    settings: settings::Settings,
    pages: pages::Pages,
    strip: strip::Strip,
    hits: Vec<Hit>,
    card: Option<RequestCard>,
    card_since: Instant,
    desk: crate::desk::Desk,
    force: Force,
    snapshot: Option<std::path::PathBuf>,
    snap_pending: bool,
    win_rect: (i32, i32, i32, i32),
    reduce_motion: bool,
    deck: deck::Deck,
    hover: Option<HitAction>,
    pressed: Option<HitAction>,
    header: status::Header,
    spin: Option<Instant>,
    poll_ms: u32,
    rested: bool,
    relay: draw::RelayMotion,
    place: shell::place::Place,
    look: look::Look,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

impl App {
    fn on_hit(&mut self, a: HitAction) {
        match a {
            HitAction::Pages(h) => self.on_pages_hit(h),
            HitAction::OpenApp(id) => self.backend.act(Action::OpenApp(id)),
            HitAction::Connect(jayos_core::model::ProviderId::DeepSeek) => dslogin::open(),
            HitAction::Connect(id) => self.backend.act(Action::Connect(id)),
            HitAction::SelectCard(i) => self.deck_select(i),
            HitAction::Refresh => {
                self.start_spin();
                self.backend.act(Action::Refresh(None));
                self.on_data();
            }
            HitAction::Accounts => system::post(system::Cmd::Open(system::Open::Accounts)),
            HitAction::Settings => system::post(system::Cmd::Open(system::Open::Sheet)),
            HitAction::Pin => self.set_pinned(!self.pinned()),
            HitAction::Update => self.sys_update_button(),
            HitAction::Collapse => self.change(shell::Ev::Fold, "the minus button"),
            HitAction::Usage(_) => system::post(system::Cmd::Open(system::Open::Usage)),
            HitAction::Request(i) => {
                let Some(c) = self.card.as_mut() else { return };
                if c.is_terminal(i) {
                    self.desk.note_terminal(c.key.clone(), Instant::now());
                }
                if c.presses.get(i) == Some(&request::Press::AutoOn) {
                    self.turn_on_auto_allow();
                    self.close_card("auto-allow turned on");
                    return;
                }
                match c.press(i) {
                    Some(a @ Action::CopyText(_)) => {
                        self.backend.act(a);
                        self.frame();
                    }
                    Some(a) => {
                        self.backend.act(a);
                        self.backend.pump();
                        self.close_card("request answered");
                    }
                    None if self.off_size() => {
                        self.hover = None;
                        self.shell_retarget();
                    }
                    None => self.frame(),
                }
            }
            HitAction::RequestScroll(_) => {}
            HitAction::OpenUrl(u) => self.open_url(u),
            HitAction::Session(key) => self.backend.act(Action::FocusSession { key }),
        }
    }

    pub(crate) fn arm_timer(&self, id: usize, ms: u32) {
        kit::arm(self.hwnd, id, ms);
    }

    pub(crate) fn disarm_timer(&self, id: usize) {
        kit::disarm(self.hwnd, id);
    }

    fn open_url(&mut self, u: String) {
        if u == crate::view::MAILBOX_URL {
            system::post(system::Cmd::Open(system::Open::Mailbox));
            return;
        }
        self.backend.act(Action::OpenUrl(u));
    }

    fn on_wheel(&mut self, delta: i32) {
        if self.state == State::Card {
            self.scroll_card(delta);
        } else if !self.pages_wheel(delta) {
            self.deck_wheel(delta);
        }
    }

    fn scroll_card(&mut self, delta: i32) {
        let Some((x, y)) = self.cursor() else { return };
        let Some(c) = &mut self.card else { return };
        let ui = &mut c.ui;
        let max = |id: usize| draw::request_scroll_max(&self.gfx, ui, id);
        let id = draw::request_scroll_at(&self.hits, x, y).or_else(|| (0..ui.scroll.len()).find(|&i| max(i) > 0.0));
        let Some((id, end)) = id.map(|id| (id, max(id))) else { return };
        let Some(off) = ui.scroll.get_mut(id) else { return };
        let next = (*off - delta as f32 / 120.0 * 48.0).clamp(0.0, end);
        if (next - *off).abs() > 0.1 {
            *off = next;
            self.frame();
        }
    }

    fn strip_sync(&mut self) -> bool {
        let now = Instant::now();
        let st = self.backend.state();
        let changed = self.strip.sync(&st.sessions, now);
        self.disarm_timer(TIMER_STRIP);
        if let Some(d) = strip::next_expiry(&st.sessions, now) {
            self.arm_timer(TIMER_STRIP, d.as_millis() as u32 + 50);
        }
        if !self.strip.shaking.is_empty() {
            self.arm_timer(TIMER_SHAKE, 16);
        }
        changed
    }

    pub(crate) fn tick(&mut self, timer: usize, moving: bool) {
        if !moving {
            self.disarm_timer(timer);
        }
        self.redraw();
    }

    fn rebuild_view(&mut self) -> bool {
        let mut view = View::from_state(self.backend.state(), &self.settings, &crate::insights::status::current());
        if let Some(now) = view.only_known(&self.backend.state().snapshots, &self.settings.last_shown)
            && now != self.settings.last_shown
        {
            self.settings.last_shown = now;
            self.settings.save();
        }
        view.cards.retain(|c| !self.settings.hidden.contains(&c.id));
        view.relay = crate::mailwatch::line();
        let mut header = status::Header::from_snapshots(&self.backend.state().snapshots, &self.settings.hidden);
        if self.backend.state().refreshing.iter().any(|id| !self.settings.hidden.contains(id)) {
            header.chrome = status::Chrome::Syncing;
        }
        let changed = view != self.view || header != self.header;
        let shown = self.view.cards.get(self.hero).map(|c| c.id);
        self.header = header;
        self.view = view;
        self.notch_w = draw::notch_width(self);
        self.hero = deck::hero_index(&self.view, [shown, self.settings.last_card]);
        self.deck_sync();
        changed
    }

    fn on_data(&mut self) {
        let changed = self.backend.pump();
        let version = self.backend.state().version;
        if !changed && version == self.version && crate::mailwatch::line() == self.view.relay {
            return;
        }
        self.version = version;
        if kit::any_open() {
            system::post(system::Cmd::Sync);
        }
        crate::feed::on_data(self.backend.state(), &self.settings);
        let view_changed = self.strip_sync() | self.rebuild_view();
        self.insights_on_data();
        self.look_after_data();
        self.sync_spin();
        self.sync_relay();
        self.sync_requests();
        let st = self.backend.state();
        let has_req = !st.requests.is_empty();
        let card_gone = self.card.as_ref().is_some_and(|c| !st.requests.iter().any(|r| r.id == c.id));

        if card_gone {
            self.close_card("request answered elsewhere");
        } else if has_req && (self.card.is_none() || self.state == State::Card) {
            self.open_card();
        } else if view_changed && self.motion.is_none() {
            self.shell_retarget();
        }
    }

    fn sync_requests(&mut self) {
        let prefs = crate::desk::NoticePrefs {
            ai_requests: self.settings.ai_requests,
            notify_done: self.settings.notify_done,
            notify_attention: self.settings.notify_attention,
        };
        let st = self.backend.state();
        self.desk.sync(&st.requests);
        let shown = self.card.as_ref().map(|c| c.id);
        let drop = self.desk.unwanted(&st.requests, shown, prefs, Instant::now());
        if drop.is_empty() {
            return;
        }
        for id in drop {
            self.backend.act(Action::Dismiss { id });
        }
        self.backend.pump();
    }

    fn notice_sound(&self, urgent: bool) {
        if self.look_quiet() {
            return;
        }
        let choice = if urgent { &self.settings.sound_ask } else { &self.settings.sound_done };
        crate::sound::play(choice, urgent);
    }

    fn rest(&mut self) {
        let tight = memory::tight();
        if tight {
            memory::hold(true);
        }
        let quiet = !tight && matches!(self.state, State::Edge | State::Notch) && self.motion.is_none() && !kit::any_open();
        if !std::mem::replace(&mut self.rested, quiet) && quiet {
            memory::hold(false);
            self.gfx.rest();
            textcache::forget();
            memory::give_back();
        }
    }

    fn on_tick(&mut self) {
        self.rest();
        if matches!(self.state, State::Notch | State::Expanded) && self.motion.is_none() {
            self.rebuild_view();
            self.shell_retarget();
        }
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = kit::words(lp.0);
    let turned = kit::words(wp.0 as isize).1;
    let handled = match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => {
            if with_app(|a| a.set_cursor()).is_some() {
                return LRESULT(1);
            }
            None
        }
        WM_LBUTTONDOWN => with_app(|a| {
            a.pages_press(x, y);
            a.on_press(x, y);
        }),
        WM_MOUSEMOVE => with_app(|a| {
            a.pages_mouse_move(x, y, wp.0 & 0x0001 != 0);
            a.on_move(x, y);
        }).map(|_| pages::drag_pending(hwnd)),
        WM_MOUSEHWHEEL => with_app(|a| a.pages_hwheel(turned)),
        WM_CLIPBOARDUPDATE => with_app(|a| a.pages_clipboard()),
        pages::WM_APP_PAGES => with_app(|a| a.on_pages_msg(wp.0)),
        look::cover::WM_APP_COVER => with_app(|a| a.look_cover_changed()),
        WM_DWMCOLORIZATIONCOLORCHANGED => with_app(|a| a.look_accent_changed()),
        WM_CAPTURECHANGED => with_app(|a| a.on_capture_lost()),
        WM_LBUTTONUP => with_app(|a| a.on_release(x, y)),
        WM_DPICHANGED => {
            kit::tell(hwnd, WM_APP_DPI, wp.0);
            Some(())
        }
        WM_APP_DPI => with_app(|a| a.on_dpi_changed((wp.0 & 0xFFFF) as u32)),
        WM_DISPLAYCHANGE => with_app(|a| a.on_display_change()),
        WM_SETTINGCHANGE if wp.0 as u32 == SPI_SETWORKAREA.0 => with_app(|a| a.on_display_change()),
        WM_SETTINGCHANGE if wp.0 as u32 == SPI_SETCLIENTAREAANIMATION.0 => with_app(|a| a.reduce_motion = reduce_motion()),
        WM_MOUSEWHEEL => with_app(|a| a.on_wheel(turned)),
        WM_TIMER => with_app(|a| match wp.0 {
            TIMER_ANIM => a.tick_anim(),
            TIMER_POLL => a.poll(),
            TIMER_PUMP => {
                if a.needs_device() {
                    a.frame();
                }
                a.on_data()
            }
            TIMER_TICK => a.on_tick(),
            deck::TIMER_DECK => a.tick(deck::TIMER_DECK, a.deck.animating(Instant::now())),
            insights::TIMER_CONFETTI => a.tick(insights::TIMER_CONFETTI, insights::confetti_flying()),
            look::TIMER_NOTICE => a.look_end_notice(),
            TIMER_SHAKE => {
                let shaking = a.strip.shaking_now(Instant::now());
                a.tick(TIMER_SHAKE, shaking);
            }
            TIMER_RELAY => a.tick_relay(),
            TIMER_STRIP => {
                if a.strip_sync() {
                    a.shell_retarget();
                }
            }
            TIMER_REMIND => {
                if a.card.as_ref().is_some_and(|c| c.waits) {
                    a.notice_sound(true);
                }
            }
            TIMER_HOLD => {
                a.disarm_timer(TIMER_HOLD);
                a.hold_ended();
            }
            t => a.pages_timer(t),
        }),
        WM_APP_DATA => with_app(|a| a.on_data()),
        WM_APP_SHOW => with_app(|a| a.set_hidden(false)),
        crate::insights::WM_APP_WSL => with_app(|a| a.backend.act(Action::Refresh(None))),
        crate::insights::WM_APP_STATUS => with_app(|a| a.insights_status_changed()),
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            Some(())
        }
        _ => None,
    };
    if handled.is_some() && msg != WM_DESTROY {
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn reduce_motion() -> bool {
    let mut on = BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    !on.as_bool()
}

pub fn run(mut backend: Box<dyn Backend>, hwnd_out: Arc<AtomicIsize>) -> Result<i32> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut settings = settings::Settings::load();
        if let Ok(p) = std::env::var("JAYOS_PIN") {
            settings.pinned = p == "1";
        }
        let size = settings.size_factor();
        let place = shell::place::Place::new(settings.follow_monitor, size);
        let scale = place.scale();
        let (w, h) = shell::place::canvas_px(scale);
        let (x, y) = place.home;

        let hwnd = kit::window(
            look::cover::UNSNAPPED_CLASS,
            Some(wndproc),
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("JayOS"),
            WS_POPUP,
            (x, y, 1, 1),
        )
        .ok_or_else(Error::from_thread)?;
        hwnd_out.store(hwnd.0 as isize, Ordering::Release);

        crate::i18n::set_lang(settings.language);
        let gfx = Gfx::new(hwnd, w as u32, h as u32, scale * 96.0)?;
        let res = Res::new(&gfx, settings.panel_bg)?;
        let pages = pages::Pages::new(hwnd, &settings);
        backend.act(Action::AgentPrefs(settings.agent_prefs()));
        backend.pump();
        let force = Force::from_env();
        let mut nv = Nv::default();
        (nv[F::W], nv[F::H], nv[F::Rb], nv[F::Sh]) = draw::EDGE;
        (nv[F::NotchDy], nv[F::BodyDy], nv[F::Dock]) = (-3.0, -10.0, 1.0);
        let mut app = App {
            hwnd,
            gfx,
            res,
            backend,
            view: View::default(),
            version: 0,
            scale,
            nv,
            motion: None,
            state: State::Edge,
            hero: 0,
            notch_w: draw::NOTCH_MIN_W,
            shell: shell::Shell::default(),
            settings,
            pages,
            strip: strip::Strip::default(),
            hits: Vec::new(),
            card: None,
            card_since: Instant::now(),
            desk: crate::desk::Desk::default(),
            force,
            snapshot: kit::snapshot_dir(),
            snap_pending: false,
            win_rect: (0, 0, 0, 0),
            reduce_motion: reduce_motion(),
            deck: deck::Deck::default(),
            hover: None,
            pressed: None,
            header: status::Header::from_snapshots(&[], &[]),
            spin: None,
            poll_ms: shell::rules::POLL_MS,
            rested: false,
            relay: Default::default(),
            place,
            look: look::Look::default(),
        };
        app.insights_start();
        app.look_start();
        app.strip_sync();
        app.rebuild_view();
        app.look_after_data();
        app.pages_start();
        if let Some(i) = std::env::var("JAYOS_HERO").ok().and_then(|v| v.parse::<usize>().ok()) {
            app.hero = i.min(app.view.cards.len().saturating_sub(1));
            app.deck_sync();
        }
        app.version = app.backend.state().version;
        app.sync_requests();
        app.frame();
        let has_req = !app.backend.state().requests.is_empty();
        match force {
            Force::Notch => app.change(shell::Ev::ShowNotch, "JAYOS_FORCE=notch"),
            Force::Expanded | Force::Floating => app.change(shell::Ev::Open, "JAYOS_FORCE=expanded"),
            Force::Request => app.open_card(),
            Force::None if has_req => app.open_card(),
            Force::None if app.show_if_pinned("pinned at start") => {}
            Force::None | Force::Edge => app.idle(),
        }
        app.assert_topmost(true);
        app.arm_timer(TIMER_POLL, shell::rules::POLL_MS);
        app.arm_timer(TIMER_PUMP, 2000);
        app.arm_timer(TIMER_TICK, 30_000);
        APP.with(|a| *a.borrow_mut() = Some(app));
        system::start();

        memory::first_in_line();
        let mut msg = MSG::default();
        let code = loop {
            let r = GetMessageW(&mut msg, None, 0, 0);
            if r.0 == 0 {
                break msg.wParam.0 as i32;
            }
            if r.0 == -1 {
                break 1;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        };
        system::stop();
        APP.with(|a| *a.borrow_mut() = None);
        let _ = DestroyWindow(hwnd);
        Ok(code)
    }
}

pub(crate) fn ui_trace(msg: &str) {
    jayos_core::files::log_line("ui-trace.log", 64 * 1024, &format!("{} {msg}", chrono::Local::now().format("%H:%M:%S%.3f")));
}
