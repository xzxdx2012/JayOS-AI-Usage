pub mod cover;
pub mod fonts;
pub mod theme;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use jayos_core::model::ProviderId;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::settings::{Choice, Settings};
use super::shell::{Ev, Force, State};
use super::{App, draw};
use crate::i18n::{t, tf};

pub const TIMER_NOTICE: usize = 130;
const NOTICE_MS: u32 = 5000;
const CAPTURE_REST: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Readout {
    #[default]
    Auto,
    Tags,
    Rings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FsMode {
    Off,
    #[default]
    Hide,
}

impl Choice for Readout {
    const ALL: &'static [(Self, &'static str, &'static str)] =
        &[(Readout::Auto, "auto", "Rings while music plays"), (Readout::Tags, "figures", "Text tags"), (Readout::Rings, "rings", "Rings")];
}

impl Choice for FsMode {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[(FsMode::Off, "off", "Keep showing"), (FsMode::Hide, "hide", "Hide")];
}

pub const SIZES: [u32; 6] = [80, 90, 100, 110, 120, 130];
pub const TEXT_SCALES: [u32; 5] = [90, 100, 110, 115, 125];

impl Settings {
    pub fn palette(&self) -> (theme::Palette, String) {
        if self.theme == "custom"
            && let Some(t) = theme::import(&self.theme_custom)
        {
            return t;
        }
        let (_, name, p) = theme::THEMES.iter().find(|t| t.0 == self.theme).copied().unwrap_or(theme::THEMES[0]);
        (p, name.to_string())
    }

    pub fn size_factor(&self) -> f32 {
        self.size_pct as f32 / 100.0
    }
}

static HIDE_CAPTURE: AtomicBool = AtomicBool::new(false);

pub fn hides_from_capture() -> bool {
    HIDE_CAPTURE.load(Ordering::Relaxed)
}

pub fn exclude_from_capture(hwnd: HWND) {
    if hides_from_capture() {
        set_affinity(hwnd, true);
    }
}

fn set_affinity(hwnd: HWND, hide: bool) {
    let mode = if hide { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
    unsafe {
        let _ = SetWindowDisplayAffinity(hwnd, mode);
    }
}

fn set_capture_all(hide: bool) {
    HIDE_CAPTURE.store(hide, Ordering::Relaxed);
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> windows::core::BOOL {
        set_affinity(hwnd, lp.0 != 0);
        windows::core::BOOL(1)
    }
    unsafe {
        let _ = EnumThreadWindows(windows::Win32::System::Threading::GetCurrentThreadId(), Some(each), LPARAM(hide as isize));
    }
}

fn crossed(prev: Option<u8>, used: f32) -> (u8, bool) {
    let now = [90u8, 70].into_iter().find(|l| used >= f32::from(*l)).unwrap_or(0);
    (now, prev.is_some_and(|p| now > p))
}

#[derive(Default)]
pub struct Look {
    hooks: cover::Hooks,
    covered: bool,
    pub(super) capturing: bool,
    captured: Option<Instant>,
    levels: HashMap<ProviderId, u8>,
    pub(super) notice: Option<(ProviderId, u8)>,
    peek: bool,
    album: Option<(String, Option<u32>)>,
}

impl Look {
    pub fn peeking(&self) -> bool {
        self.peek && self.notice.is_some()
    }
}

impl App {
    pub(super) fn look_covered(&self) -> bool {
        self.look.covered && self.settings.fullscreen == FsMode::Hide
    }

    pub(super) fn look_quiet(&self) -> bool {
        self.look_covered() && !self.settings.fullscreen_requests
    }

    pub(super) fn look_hidden(&self) -> bool {
        self.look.capturing || self.look_covered() && !(self.card.is_some() && self.settings.fullscreen_requests)
    }

    pub(super) fn look_start(&mut self) {
        let s = &self.settings;
        fonts::set(&s.font, s.text_pct);
        set_capture_all(s.hide_capture);
        self.look_install_palette();
        self.look_sync_hooks();
    }

    pub(super) fn look_apply(&mut self, o: &Settings) {
        let n = self.settings.clone();
        self.look_install_palette();
        if fonts::set(&n.font, n.text_pct) {
            super::textcache::forget();
            self.pages.layout = None;
        }
        if o.hide_capture != n.hide_capture {
            set_capture_all(n.hide_capture);
        }
        if o.size_pct != n.size_pct {
            self.shell_set_size(n.size_factor());
        }
        if (o.fullscreen, o.hide_capture) != (n.fullscreen, n.hide_capture) {
            self.look_sync_hooks();
            self.look_cover_changed();
        }
        if o.readout != n.readout || !n.usage_notice {
            self.look_end_notice();
        }
        self.look_refresh_hidden();
    }

    pub(super) fn look_install_palette(&mut self) {
        let s = &self.settings;
        let mut pal = if self.res.panel_bg == s.panel_bg { s.palette().0 } else { theme::DARK };
        let mut bg = if pal == theme::DARK { None } else { Some(pal.bg) };
        if s.accent_windows
            && let Some(a) = theme::windows_accent()
        {
            pal = pal.with_accent(theme::readable_accent(a, pal.light));
        }
        let cover = self.pages.track.as_ref().and_then(|t| t.art.as_ref()).filter(|_| s.accent_album);
        self.look.album = cover.map(|art| (art.key.clone(), theme::cover_accent(&art.pixels)));
        if let Some((_, Some(a))) = self.look.album {
            pal = pal.with_accent(theme::readable_accent(a, pal.light));
            let base = bg.unwrap_or(self.res.panel_bg);
            bg = Some(theme::mix(base, a, if pal.light { 0.16 } else { 0.22 }));
        }
        theme::set(pal, bg);
    }

    pub(super) fn look_accent_changed(&mut self) {
        if self.settings.accent_windows {
            self.look_install_palette();
            self.frame();
        }
    }

    fn look_sync_hooks(&mut self) {
        let s = &self.settings;
        let need = (s.fullscreen == FsMode::Hide || s.hide_capture) && !super::kit::offscreen();
        if !need {
            self.look.hooks = Default::default();
        } else if !self.look.hooks.active() {
            self.look.hooks.start(self.hwnd);
        }
    }

    pub(super) fn look_cover_changed(&mut self) {
        cover::handled();
        self.look.hooks.follow_foreground();
        let on = self.look.hooks.active();
        if on && self.settings.hide_capture && cover::capturing() {
            self.look.captured = Some(Instant::now());
        }
        let capturing = self.look.captured.is_some_and(|t| t.elapsed() < CAPTURE_REST);
        if std::mem::replace(&mut self.look.capturing, capturing) != capturing {
            super::kit::hide_all(capturing);
        }
        let covered = if on { cover::full_screen(self.place.monitor) } else { Some(false) };
        let Some(covered) = covered else { return self.look_refresh_hidden() };
        self.look.covered = covered;
        if self.force == Force::None && self.look_covered() && !(self.state == State::Notch && self.cursor_in_notch()) {
            self.change(Ev::Fold, "full-screen app");
        }
        self.look_refresh_hidden();
        if self.force == Force::None {
            self.show_if_pinned("left full screen");
        }
    }

    pub(super) fn look_follow_cover(&mut self) {
        let cover = self.pages.track.as_ref().and_then(|t| t.art.as_ref()).filter(|_| self.settings.accent_album);
        if cover.map(|a| &a.key) != self.look.album.as_ref().map(|a| &a.0) {
            self.look_install_palette();
        }
    }

    pub(super) fn look_rings(&self) -> bool {
        match self.settings.readout {
            Readout::Rings => true,
            Readout::Auto if self.pages.pill_width(&self.settings) > 0.0 => true,
            Readout::Auto | Readout::Tags => !draw::tags_fit(self),
        }
    }

    pub(super) fn look_after_data(&mut self) {
        let mut fired = None;
        for c in &self.view.cards {
            let used = c.metrics.iter().filter_map(|m| draw::rings::pct(&m.1)).fold(c.main_pct, |m, p| Some(m.map_or(p, |m: f32| m.max(p))));
            let Some(used) = used else { continue };
            let (lv, fire) = crossed(self.look.levels.get(&c.id).copied(), used);
            self.look.levels.insert(c.id, lv);
            if fire && fired.is_none() {
                fired = Some((c.id, lv));
            }
        }
        if fired.is_none() || !self.settings.usage_notice || !self.look_rings() || self.look_hidden() || !matches!(self.force, Force::None | Force::Notch) {
            return;
        }
        self.look.notice = fired;
        self.arm_timer(TIMER_NOTICE, NOTICE_MS);
        self.rebuild_view();
        if self.state.is_edge() {
            self.look.peek = true;
            self.change(Ev::ShowNotch, "usage notice");
        } else {
            self.shell_retarget();
        }
    }

    pub(super) fn look_end_notice(&mut self) {
        self.disarm_timer(TIMER_NOTICE);
        let peek = std::mem::take(&mut self.look.peek);
        if self.look.notice.take().is_none() {
            return;
        }
        self.rebuild_view();
        if peek && self.state == State::Notch && !self.cursor_in_notch() && !self.pinned() {
            self.change(Ev::NotchLeave, "usage notice ended");
        } else {
            self.shell_retarget();
        }
    }

    pub(super) fn look_copy_theme(&mut self) {
        let (pal, name) = self.settings.palette();
        let ok = crate::clipboard::copy(self.hwnd, &theme::export(&pal, &name));
        self.say(t(if ok { "Theme copied" } else { "Could not copy" }), 3);
    }

    pub(super) fn look_import_theme(&mut self) {
        let Some((pal, name)) = crate::clipboard::read_text(self.hwnd).and_then(|t| theme::import(&t)) else {
            return self.say(t("No theme line on the clipboard"), 4);
        };
        let mut s = self.settings.clone();
        s.theme = "custom".into();
        s.theme_custom = theme::export(&pal, &name);
        self.apply_settings(s);
        self.say(tf("Theme “{0}” applied", &[&name]), 3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_keep_todays_look() {
        let s = Settings::default();
        assert_eq!(s.palette().0, theme::DARK);
        assert_eq!(s.readout, Readout::Auto);
        assert_eq!(s.size_factor(), 0.9, "a little smaller than the old app by default");
        assert_eq!(s.text_pct, 100);
        assert_eq!(s.fullscreen, FsMode::Hide);
        assert!(!s.hide_capture);
    }

    #[test]
    fn settings_round_trip() {
        let s = Settings {
            theme: "nord".into(),
            readout: Readout::Rings,
            rings_nested: true,
            fullscreen: FsMode::Off,
            size_pct: 120,
            font: "Microsoft YaHei UI".into(),
            text_pct: 110,
            ..Default::default()
        };
        assert_eq!(Settings::parse(&s.to_json()), s);
        let mut c = Settings::parse(&json!({ "NotchSize": 500, "TextScale": 10 }));
        assert_eq!((c.size_pct, c.text_pct), (130, 90));
        c.apply(&json!({ "Theme": "Graphite" }));
        assert_eq!(c.palette().0, theme::DARK);
        assert_eq!(c.theme, "dark");
        for (saved, want) in [("tags", Readout::Auto), ("figures", Readout::Tags), ("rings", Readout::Rings), ("auto", Readout::Auto)] {
            c.apply(&json!({ "NotchReadout": saved }));
            assert_eq!(c.readout, want);
            c.apply(&c.to_json());
            assert_eq!(c.readout, want, "written and read back");
        }
        c.apply(&json!({ "FullscreenMode": "line" }));
        assert_eq!(c.fullscreen, FsMode::Hide);
    }

    #[test]
    fn size_scaling() {
        for (pct, f) in [(10, 0.8), (80, 0.8), (100, 1.0), (130, 1.3)] {
            assert!((Settings::parse(&json!({ "NotchSize": pct })).size_factor() - f).abs() < 1e-6);
        }
    }

    #[test]
    fn usage_levels() {
        assert_eq!(crossed(None, 95.0), (90, false), "the first reading never fires");
        assert_eq!(crossed(Some(0), 71.0), (70, true));
        assert_eq!(crossed(Some(70), 75.0), (70, false));
        assert_eq!(crossed(Some(70), 90.0), (90, true));
        assert_eq!(crossed(Some(90), 40.0), (0, false), "going down is quiet");
        assert_eq!(crossed(Some(0), 92.0), (90, true));
    }
}
