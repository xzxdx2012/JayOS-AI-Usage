use std::cell::Cell;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::{QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub const WM_APP_COVER: u32 = WM_APP + 130;
pub const UNSNAPPED_CLASS: PCWSTR = w!("MSO_BORDEREFFECT_WINDOW_CLASS");

#[derive(Clone, Copy, Debug, Default)]
struct Probe {
    shell: bool,
    visible: bool,
    rect: RECT,
    monitor: RECT,
    same_monitor: bool,
    maximized: bool,
    quns_full: bool,
}

impl Probe {
    fn full_screen(&self) -> bool {
        self.visible && !self.shell && self.same_monitor && !self.maximized && (covers(self.rect, self.monitor) || self.quns_full)
    }
}

const CAPTURE_TOOLS: [&str; 6] = ["screenclippinghost.exe", "snippingtool.exe", "snipaste.exe", "sharex.exe", "pixpin.exe", "screensketch.exe"];

fn is_capture_tool(pid: u32) -> bool {
    let name = jayos_core::process_image(pid).map(|p| p.to_lowercase());
    name.is_some_and(|n| CAPTURE_TOOLS.iter().any(|t| n.ends_with(t)))
}

fn front() -> (HWND, u32) {
    let mut pid = 0u32;
    unsafe {
        let fg = GetForegroundWindow();
        GetWindowThreadProcessId(fg, Some(&mut pid));
        (fg, pid)
    }
}

pub fn capture_tool_in_front() -> bool {
    thread_local!(static LAST: Cell<Option<(Instant, bool)>> = const { Cell::new(None) });
    if let Some((at, v)) = LAST.get()
        && at.elapsed() < Duration::from_millis(300)
    {
        return v;
    }
    let v = is_capture_tool(front().1);
    LAST.set(Some((Instant::now(), v)));
    v
}

pub fn capturing() -> bool {
    let (fg, pid) = front();
    is_capture_tool(pid) && !unsafe { IsZoomed(fg) }.as_bool() && covers(frame(fg), crate::ui::shell::place::info(unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) }).rcMonitor)
}

fn frame(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut rect as *mut _ as *mut _, size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(hwnd, &mut rect);
        }
    }
    rect
}

fn covers(r: RECT, m: RECT) -> bool {
    r.right > r.left && r.bottom > r.top && r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn is_shell_class(c: &str) -> bool {
    matches!(
        c,
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow" | "XamlExplorerHostIslandWindow" | "TopLevelWindowForOverflowXamlIsland" | "NotifyIconOverflowWindow"
    )
}

pub fn full_screen(notch_monitor: HMONITOR) -> Option<bool> {
    let (fg, pid) = front();
    if pid == std::process::id() || is_capture_tool(pid) {
        return None;
    }
    unsafe {
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let probe = Probe {
            shell: fg == GetShellWindow() || fg == GetDesktopWindow() || is_shell_class(&class_of(fg)),
            visible: IsWindowVisible(fg).as_bool() && !IsIconic(fg).as_bool(),
            rect: frame(fg),
            monitor: crate::ui::shell::place::info(mon).rcMonitor,
            same_monitor: mon == notch_monitor,
            maximized: IsZoomed(fg).as_bool(),
            quns_full: matches!(SHQueryUserNotificationState(), Ok(QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)),
        };
        Some(probe.full_screen())
    }
}

thread_local! {
    static TARGET: Cell<isize> = const { Cell::new(0) };
    static PENDING: Cell<bool> = const { Cell::new(false) };
}

pub fn handled() {
    PENDING.set(false);
}

pub fn pending() -> bool {
    PENDING.get()
}

fn notify() {
    if PENDING.replace(true) {
        return;
    }
    crate::ui::kit::tell(HWND(TARGET.get() as *mut _), WM_APP_COVER, 0);
}

unsafe extern "system" fn on_event(_hook: HWINEVENTHOOK, event: u32, hwnd: HWND, id_object: i32, id_child: i32, _thread: u32, _time: u32) {
    match event {
        EVENT_SYSTEM_FOREGROUND | EVENT_SYSTEM_MINIMIZEEND => notify(),
        EVENT_OBJECT_LOCATIONCHANGE if id_object == OBJID_WINDOW.0 && id_child == CHILDID_SELF as i32 && hwnd == unsafe { GetForegroundWindow() } => notify(),
        _ => {}
    }
}

struct Hook(HWINEVENTHOOK);

impl Hook {
    fn on(event: u32, pid: u32, flags: u32) -> Option<Hook> {
        let h = unsafe { SetWinEventHook(event, event, None, Some(on_event), pid, 0, WINEVENT_OUTOFCONTEXT | flags) };
        (!h.is_invalid()).then_some(Hook(h))
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
    }
}

#[derive(Default)]
pub struct Hooks {
    fg: Option<Hook>,
    _min: Option<Hook>,
    loc: Option<(Hook, u32)>,
}

impl Hooks {
    pub fn active(&self) -> bool {
        self.fg.is_some()
    }

    pub fn start(&mut self, notch: HWND) {
        TARGET.set(notch.0 as isize);
        self.fg = Hook::on(EVENT_SYSTEM_FOREGROUND, 0, WINEVENT_SKIPOWNPROCESS);
        self._min = Hook::on(EVENT_SYSTEM_MINIMIZEEND, 0, WINEVENT_SKIPOWNPROCESS);
        self.follow_foreground();
    }

    pub fn follow_foreground(&mut self) {
        let (_, pid) = front();
        if self.fg.is_none() || pid == 0 || pid == std::process::id() || self.loc.as_ref().is_some_and(|l| l.1 == pid) {
            return;
        }
        self.loc = None;
        self.loc = Hook::on(EVENT_OBJECT_LOCATIONCHANGE, pid, 0).map(|h| (h, pid));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    const MON: RECT = at(0, 0, 2560, 1440);

    #[test]
    fn only_a_window_over_the_whole_display_is_full_screen() {
        let p = |rect| Probe { visible: true, rect, monitor: MON, same_monitor: true, ..Default::default() };
        let window = p(at(200, 150, 1400, 900));
        for full in [
            p(MON),
            p(at(-8, -8, 2568, 1448)),
            Probe { monitor: at(-1920, 0, 0, 1080), ..p(at(-1920, 0, 0, 1080)) },
            Probe { quns_full: true, ..window },
        ] {
            assert!(full.full_screen(), "{full:?}");
        }
        for not in [
            window,
            p(at(0, 0, 2560, 1400)),
            Probe { maximized: true, ..p(at(0, 0, 2560, 1392)) },
            Probe { maximized: true, ..p(MON) },
            Probe { shell: true, ..p(MON) },
            Probe { same_monitor: false, ..p(MON) },
            Probe { visible: false, ..p(MON) },
        ] {
            assert!(!not.full_screen(), "{not:?}");
        }
        assert!(is_shell_class("Progman") && is_shell_class("Shell_TrayWnd") && !is_shell_class("Chrome_WidgetWin_1"));
    }
}
