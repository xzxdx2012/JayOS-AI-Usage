use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;

use super::settings::Settings;
use super::{App, kit, system};
use crate::insights::{WM_APP_WSL, commands, events, privacy, status, unused, wsl};

pub const TIMER_CONFETTI: usize = 60;

#[derive(Default)]
struct Ins {
    tracker: events::Tracker,
    limiter: commands::Limiter,
    confetti: Option<Instant>,
    wsl_looked: Option<Instant>,
}

thread_local! {
    static INS: RefCell<Ins> = RefCell::default();
}

fn ins<T>(f: impl FnOnce(&mut Ins) -> T) -> T {
    INS.with(|i| f(&mut i.borrow_mut()))
}

pub fn confetti_t() -> Option<f32> {
    ins(|i| i.confetti.map(|s| s.elapsed().as_secs_f32()).filter(|t| *t < super::draw::confetti::DURATION))
}

pub fn confetti_flying() -> bool {
    let on = confetti_t().is_some();
    ins(|i| i.confetti = i.confetti.filter(|_| on));
    on
}

static WSL_FOUND: AtomicBool = AtomicBool::new(false);
const WSL_AGAIN: Duration = Duration::from_secs(300);

fn apply_wsl(on: bool, notch: HWND) {
    static LATEST: AtomicU32 = AtomicU32::new(0);
    ins(|i| i.wsl_looked = Some(Instant::now()));
    let (mine, notch) = (LATEST.fetch_add(1, Ordering::SeqCst) + 1, notch.0 as isize);
    std::thread::spawn(move || {
        let (claude, codex) = wsl::roots(on);
        if LATEST.load(Ordering::SeqCst) == mine {
            let found = !claude.is_empty() || !codex.is_empty();
            jayos_core::stats::set_extra_roots(claude, codex);
            if WSL_FOUND.swap(found, Ordering::SeqCst) || found {
                kit::tell(HWND(notch as *mut _), WM_APP_WSL, 0);
            }
        }
    });
}

impl App {
    pub(super) fn insights_start(&mut self) {
        privacy::set_hidden(self.settings.hide_personal);
        if kit::flag("JAYOS_DEMO_INCIDENT") {
            status::demo();
        } else {
            status::enable(self.settings.status_badges, self.hwnd.0 as isize, system::live());
        }
        if self.settings.wsl_logs && system::live() {
            apply_wsl(true, self.hwnd);
        }
    }

    pub(super) fn insights_settings(&mut self, old: &Settings) {
        let s = &self.settings;
        privacy::set_hidden(s.hide_personal);
        if old.status_badges != s.status_badges {
            status::enable(s.status_badges, self.hwnd.0 as isize, system::live());
        }
        if old.wsl_logs != s.wsl_logs {
            jayos_core::stats::count_wsl(s.wsl_logs);
            apply_wsl(s.wsl_logs && system::live(), self.hwnd);
        }
        if s.quota_commands && !old.quota_commands {
            commands::ensure_file();
        }
    }

    pub(super) fn insights_on_data(&mut self) {
        let snaps = self.shown_snapshots();
        let evs = ins(|i| i.tracker.feed(&snaps));
        let live = system::live();
        if self.settings.wsl_logs && live && !WSL_FOUND.load(Ordering::SeqCst) && ins(|i| i.wsl_looked.is_none_or(|t| t.elapsed() > WSL_AGAIN)) {
            apply_wsl(true, self.hwnd);
        }
        for e in &evs {
            if e.kind == events::Kind::Reset && jayos_core::pace::is_weekly(&e.window) && self.settings.weekly_confetti {
                self.start_confetti();
            }
            if self.settings.quota_commands && live && ins(|i| i.limiter.allow(e, Instant::now())) {
                commands::run(e);
            }
        }
        if self.settings.unused_alert && live && system::tray_ready() {
            let s = &mut self.settings;
            let (alerts, changed) = unused::check(&snaps, s.unused_alert_hours, s.unused_alert_left, &mut s.alert_state, chrono::Utc::now());
            self.sys_alerts(alerts, changed);
        }
    }

    fn start_confetti(&mut self) {
        if self.reduce_motion {
            return;
        }
        ins(|i| i.confetti = Some(Instant::now()));
        self.arm_timer(TIMER_CONFETTI, 16);
        if self.state.is_edge() {
            self.change(super::shell::Ev::ShowNotch, "confetti");
        }
    }

    pub(super) fn insights_holding(&self) -> bool {
        ins(|i| i.confetti.is_some())
    }

    pub(super) fn insights_status_changed(&mut self) {
        if self.rebuild_view() {
            self.shell_retarget();
        }
    }
}
