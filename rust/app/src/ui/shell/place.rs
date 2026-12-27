use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::super::kit::offscreen;
use super::super::motion::F;
use super::super::{App, CANVAS_H, CANVAS_W, ui_trace};
use super::rules::{self, EDGE_ZONE_Y, State};

const TOPMOST_EVERY: Duration = Duration::from_millis(1500);
const TOPMOST_KICK: Duration = Duration::from_secs(90);

pub(in crate::ui) struct Place {
    pub monitor: HMONITOR,
    pub dpi: u32,
    pub home: (i32, i32),
    pub size: f32,
    pub(super) topmost_at: Instant,
    pub(super) kick_until: Instant,
}

pub(in crate::ui) fn canvas_px(scale: f32) -> (i32, i32) {
    ((CANVAS_W * scale).ceil() as i32, (CANVAS_H * scale).ceil() as i32)
}

pub(in crate::ui) fn home_in(work: &RECT, canvas_w_px: i32) -> (i32, i32) {
    (work.left + (work.right - work.left - canvas_w_px) / 2, work.top)
}

pub(in crate::ui) fn at_top_edge(y: i32, monitor_top: i32, work_top: i32, scale: f32) -> bool {
    y >= monitor_top && y <= work_top + (EDGE_ZONE_Y * scale).round() as i32
}

pub fn cursor_px() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    unsafe { GetCursorPos(&mut pt) }.ok()?;
    Some((pt.x, pt.y))
}

pub(in crate::ui) fn monitor_at((x, y): (i32, i32), or: MONITOR_FROM_FLAGS) -> HMONITOR {
    unsafe { MonitorFromPoint(POINT { x, y }, or) }
}

pub(in crate::ui) fn info(mon: HMONITOR) -> MONITORINFO {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetMonitorInfoW(mon, &mut mi) };
    mi
}

pub(in crate::ui) fn dpi_of(mon: HMONITOR) -> u32 {
    let (mut dx, mut dy) = (96u32, 96u32);
    let _ = unsafe { GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
    dx.max(48)
}

fn pick(follow: bool) -> HMONITOR {
    let at = if follow { cursor_px().unwrap_or_default() } else { (0, 0) };
    monitor_at(at, MONITOR_DEFAULTTOPRIMARY)
}

impl Place {
    pub fn new(follow: bool, size: f32) -> Self {
        let (monitor, now) = (pick(follow), Instant::now());
        let mut p = Place { monitor, dpi: dpi_of(monitor), home: (0, 0), size, topmost_at: now, kick_until: now + TOPMOST_KICK };
        p.rehome();
        p
    }

    pub fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0 * self.size
    }

    fn work(&self) -> RECT {
        info(self.monitor).rcWork
    }

    fn rehome(&mut self) {
        let (w, _) = canvas_px(self.scale());
        self.home = if offscreen() { (-32000, -32000) } else { home_in(&self.work(), w) };
    }
}

impl App {
    pub(in crate::ui) fn docked(&self) -> bool {
        rules::is_docked(self.nv[F::WinY], self.scale)
    }

    pub(in crate::ui) fn canvas_origin(&self) -> (i32, i32) {
        (self.place.home.0 + (self.nv[F::WinX] * self.scale).round() as i32, self.place.home.1 + (self.nv[F::WinY] * self.scale).round() as i32)
    }

    fn placed(&mut self) {
        let scale = self.place.scale();
        if scale != self.scale {
            self.scale = scale;
            let (w, h) = canvas_px(scale);
            let _ = self.gfx.resize(w as u32, h as u32, scale * 96.0);
        }
        self.place.rehome();
        self.win_rect = (0, 0, 0, 0);
        (self.nv[F::WinX], self.nv[F::WinY]) = self.in_reach(self.nv[F::WinX], self.nv[F::WinY]);
        self.sync_dock();
        self.rebuild_view();
        self.frame();
    }

    pub(super) fn in_reach(&self, x: f32, y: f32) -> (f32, f32) {
        let (work, s) = (self.place.work(), self.scale);
        rules::clamp_drag(x, y, (work.right - work.left) as f32 / s, (work.bottom - work.top) as f32 / s)
    }

    fn rehome_on(&mut self, monitor: HMONITOR, cause: &str) {
        self.place.monitor = monitor;
        self.place.dpi = dpi_of(monitor);
        ui_trace(&format!("re-home ({cause}): dpi {} state={:?}", self.place.dpi, self.state));
        self.placed();
        self.look_cover_changed();
    }

    pub(in crate::ui) fn shell_set_size(&mut self, size: f32) {
        ui_trace(&format!("size {size:.2}"));
        self.place.size = size;
        self.placed();
    }

    pub(in crate::ui) fn on_dpi_changed(&mut self, dpi: u32) {
        if dpi == 0 || dpi == self.place.dpi {
            return;
        }
        ui_trace(&format!("dpi changed {} -> {dpi}", self.place.dpi));
        self.place.dpi = dpi;
        self.placed();
    }

    pub(in crate::ui) fn on_display_change(&mut self) {
        self.rehome_on(pick(self.settings.follow_monitor), "display change");
    }

    pub(super) fn follow_active_monitor(&mut self) {
        if self.state != State::Edge || offscreen() || !self.settings.follow_monitor {
            return;
        }
        let Some(at) = cursor_px() else { return };
        let mon = monitor_at(at, MONITOR_DEFAULTTONULL);
        if mon.is_invalid() || mon == self.place.monitor {
            return;
        }
        let mi = info(mon);
        if at_top_edge(at.1, mi.rcMonitor.top, mi.rcWork.top, dpi_of(mon) as f32 / 96.0) {
            self.rehome_on(mon, "pointer at another display's top edge");
        }
    }

    pub(in crate::ui) fn assert_topmost(&mut self, force: bool) {
        let now = Instant::now();
        if !force && now < self.place.topmost_at {
            return;
        }
        self.place.topmost_at = now + TOPMOST_EVERY;
        if self.popup_open() {
            return;
        }
        unsafe {
            let ex = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32;
            let lost = ex & WS_EX_TOPMOST.0 == 0;
            if lost || force || now < self.place.kick_until {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_is_the_top_centre_of_the_work_area() {
        let work = RECT { left: 0, top: 0, right: 2560, bottom: 1400 };
        let (w, h) = canvas_px(1.25);
        assert_eq!((w, h), (950, 900));
        assert_eq!(home_in(&work, w), (805, 0));
        let work = RECT { left: -1920, top: 40, right: 0, bottom: 1080 };
        assert_eq!(home_in(&work, 760), (-1340, 40));
    }

    #[test]
    fn top_edge_band() {
        assert!(at_top_edge(0, 0, 0, 1.0));
        assert!(at_top_edge(9, 0, 0, 1.0));
        assert!(!at_top_edge(10, 0, 0, 1.0));
        assert!(at_top_edge(11, 0, 0, 1.25));
        assert!(at_top_edge(45, 0, 40, 1.0), "top taskbar: band starts below it");
        assert!(!at_top_edge(-1, 0, 0, 1.0));
    }
}
