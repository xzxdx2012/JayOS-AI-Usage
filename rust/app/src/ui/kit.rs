use std::cell::RefCell;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow, ScreenToClient};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

use super::draw::{Hit, Res, action_at, hit_at, rect};
use super::gfx::Gfx;
use super::shell::place::{cursor_px, dpi_of, info, monitor_at};
use super::system::{Cmd, Ctx, exec};
use super::textcache::Face;

pub type R = D2D_RECT_F;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupKind {
    Sheet,
    Accounts,
    Picker,
    Wizard,
    Providers,
    Usage,
    Mailbox,
    MailSetup,
    Setup,
    Lab,
}

pub trait Panel {
    fn kind(&self) -> PopupKind;
    fn size(&self) -> (f32, f32);
    fn max_size(&self) -> (f32, f32) {
        self.size()
    }
    fn paint(&mut self, k: &mut Kit);
    fn forget_device(&mut self) {}
    fn click(&mut self, _id: u32) -> Vec<Cmd> {
        Vec::new()
    }
    fn drag(&mut self, _id: u32, _x: f32, _y: f32) -> Vec<Cmd> {
        Vec::new()
    }
    fn hover(&mut self, _id: Option<u32>) -> Vec<Cmd> {
        Vec::new()
    }
    fn close(&mut self) -> Vec<Cmd> {
        vec![Cmd::Close(self.kind())]
    }
    fn key(&mut self, vk: u32) -> Vec<Cmd> {
        if vk == VK_ESC { self.close() } else { Vec::new() }
    }
    fn char(&mut self, _c: char) -> Vec<Cmd> {
        Vec::new()
    }
    fn wheel(&mut self, _delta: i32) -> Vec<Cmd> {
        Vec::new()
    }
    fn animating(&self) -> bool {
        false
    }
    fn tick_ms(&self) -> Option<u32> {
        None
    }
    fn tick(&mut self) -> Vec<Cmd> {
        Vec::new()
    }
    fn sync(&mut self, _cx: &Ctx) {}
    fn copy(&mut self, _owner: HWND) {}
    fn close_on_deactivate(&self) -> bool {
        false
    }
    fn takes_files(&self) -> bool {
        false
    }
    fn closing(&mut self) -> Vec<Cmd> {
        Vec::new()
    }
    fn can_close(&self) -> bool {
        true
    }
    fn snap_name(&self) -> String {
        format!("{:?}", self.kind()).to_lowercase()
    }
}

mod paint;
pub use paint::*;
const WM_MOUSELEAVE_: u32 = 0x02A3;
const MK_LBUTTON: usize = 1;
const TIMER_ANIM: usize = 1;
const TIMER_TICK: usize = 2;
const TIMER_DEACT: usize = 3;
const TIMER_OUTSIDE: usize = 4;
const WM_APP_DPI: u32 = WM_APP + 60;

thread_local! {
    static OUTSIDE_DOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static OUTSIDE_CLOSED: std::cell::Cell<Option<(PopupKind, std::time::Instant)>> = const { std::cell::Cell::new(None) };
}

pub fn just_closed_outside(kind: PopupKind) -> bool {
    OUTSIDE_CLOSED.with(|c| c.get()).is_some_and(|(k, at)| k == kind && at.elapsed().as_millis() < 400)
}

struct Host {
    hwnd: HWND,
    gfx: Gfx,
    res: Res,
    panel: Box<dyn Panel>,
    hits: Vec<Hit<u32>>,
    scale: f32,
    hover: Option<u32>,
    pressed: Option<u32>,
    dragging: Option<u32>,
    tracking: bool,
    size_px: (i32, i32),
    snapshot: Option<std::path::PathBuf>,
    saved: String,
    anim_on: bool,
}

thread_local! {
    static HOSTS: RefCell<Vec<Host>> = const { RefCell::new(Vec::new()) };
}

pub fn flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1")
}

pub fn offscreen() -> bool {
    flag("JAYOS_OFFSCREEN")
}

pub fn snapshot_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("JAYOS_SNAPSHOT").map(Into::into)
}

pub fn tell(hwnd: HWND, msg: u32, wp: usize) {
    if !hwnd.is_invalid() {
        let _ = unsafe { PostMessageW(Some(hwnd), msg, WPARAM(wp), LPARAM(0)) };
    }
}

pub fn arm(hwnd: HWND, id: usize, ms: u32) {
    unsafe { SetTimer(Some(hwnd), id, ms, None) };
}

pub fn disarm(hwnd: HWND, id: usize) {
    let _ = unsafe { KillTimer(Some(hwnd), id) };
}

pub fn words(v: isize) -> (i32, i32) {
    (v as i16 as i32, (v >> 16) as i16 as i32)
}

fn with_host<T>(hwnd: HWND, f: impl FnOnce(&mut Host) -> T) -> Option<T> {
    HOSTS.with(|h| {
        let mut v = h.try_borrow_mut().ok()?;
        v.iter_mut().find(|x| x.hwnd == hwnd).map(f)
    })
}

fn hosts<T>(f: impl FnOnce(&[Host]) -> T) -> Option<T> {
    HOSTS.with(|h| h.try_borrow().ok().map(|v| f(&v)))
}

pub fn is_open(kind: PopupKind) -> bool {
    hwnd_of(kind).is_some()
}

pub fn any_open() -> bool {
    hosts(|v| !v.is_empty()) != Some(false)
}

pub fn hwnd_of(kind: PopupKind) -> Option<HWND> {
    hosts(|v| v.iter().find(|x| x.panel.kind() == kind).map(|x| x.hwnd))?
}

pub fn is_ours(hwnd: HWND) -> bool {
    hosts(|v| v.iter().any(|x| x.hwnd == hwnd)) == Some(true)
}

pub fn sync_all(cx: &Ctx) {
    for hwnd in hosts(|v| v.iter().map(|x| x.hwnd).collect::<Vec<_>>()).unwrap_or_default() {
        with_host(hwnd, |h| {
            h.panel.sync(cx);
            repaint(h);
        });
    }
}

pub fn update(kind: PopupKind, f: impl FnOnce(&mut dyn Panel)) {
    if let Some(hwnd) = hwnd_of(kind) {
        with_host(hwnd, |h| {
            f(h.panel.as_mut());
            repaint(h);
        });
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Place {
    TopRight(i32, i32),
    TopLeft(i32, i32),
    Center(i32, i32),
}

pub fn window(class: PCWSTR, proc: WNDPROC, ex: WINDOW_EX_STYLE, title: PCWSTR, style: WINDOW_STYLE, at: (i32, i32, i32, i32)) -> Option<HWND> {
    window_of(None, class, proc, ex, title, style, at)
}

fn window_of(module: Option<PCWSTR>, class: PCWSTR, proc: WNDPROC, ex: WINDOW_EX_STYLE, title: PCWSTR, style: WINDOW_STYLE, at: (i32, i32, i32, i32)) -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(module.unwrap_or(PCWSTR::null())).ok()?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: proc,
            hInstance: instance.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        CreateWindowExW(ex, class, title, style, at.0, at.1, at.2, at.3, None, None, Some(instance.into()), None).ok()
    }
}

fn popup(unsnapped: bool, ex: WINDOW_EX_STYLE, at: (i32, i32, i32, i32)) -> Option<HWND> {
    let (module, class) = if unsnapped { (Some(w!("kernel32.dll")), super::look::cover::UNSNAPPED_CLASS) } else { (None, w!("JayOSSheet")) };
    window_of(module, class, Some(wndproc), ex, w!("JayOS panel"), WS_POPUP, at)
}

pub fn open(panel: Box<dyn Panel>, place: Place) -> bool {
    let kind = panel.kind();
    close(kind);
    let (Place::TopRight(x, y) | Place::TopLeft(x, y) | Place::Center(x, y)) = place;
    let monitor = monitor_at((x, y), MONITOR_DEFAULTTONEAREST);
    let (dpi, wa) = (dpi_of(monitor) as f32, info(monitor).rcWork);
    let scale = fitting(dpi / 96.0, panel.size().1, &wa);
    let dpi = scale * 96.0;
    let (wp, hp) = pixels(panel.size(), scale);
    let (mw, mh) = pixels(panel.max_size(), scale);
    let (mut x, mut y) = match place {
        Place::TopRight(..) => (x - wp, y),
        Place::TopLeft(..) => (x, y),
        Place::Center(..) => (wa.left + (wa.right - wa.left - wp) / 2, wa.top + (wa.bottom - wa.top - hp) / 2),
    };
    x = x.clamp(wa.left + 4, (wa.right - wp - 4).max(wa.left + 4));
    y = y.clamp(wa.top + 4, (wa.bottom - hp - 4).max(wa.top + 4));
    let off = offscreen();
    if off {
        (x, y) = (-32000, -32000);
    }
    unsafe {
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        let Some(hwnd) = popup(super::look::hides_from_capture(), ex, (x, y, wp, hp)) else { return false };
        super::look::exclude_from_capture(hwnd);
        let gfx = Gfx::new(hwnd, mw as u32, mh as u32, dpi);
        let Ok((gfx, res)) = gfx.and_then(|g| Res::new(&g, 0).map(|r| (g, r))) else {
            let _ = DestroyWindow(hwnd);
            return false;
        };
        let mut host = Host {
            hwnd,
            gfx,
            res,
            panel,
            hits: Vec::new(),
            scale,
            hover: None,
            pressed: None,
            dragging: None,
            tracking: false,
            size_px: (wp, hp),
            snapshot: snapshot_dir(),
            saved: String::new(),
            anim_on: false,
        };
        paint(&mut host);
        if let Some(ms) = host.panel.tick_ms() {
            arm(hwnd, TIMER_TICK, ms);
        }
        if host.panel.close_on_deactivate() && !off {
            OUTSIDE_DOWN.with(|c| c.set(true));
            arm(hwnd, TIMER_OUTSIDE, 50);
        }
        HOSTS.with(|h| h.borrow_mut().push(host));
        if kind == PopupKind::Sheet {
            let raw = hwnd.0 as isize;
            let takes = move || with_host(HWND(raw as *mut _), |h| h.panel.takes_files()).unwrap_or(false);
            crate::dragdrop::register_if(hwnd, takes, |ev| {
                if let crate::dragdrop::DropEvent::Drop(files) = ev {
                    exec(vec![Cmd::ImportSounds(files)]);
                }
            });
        }
        let _ = ShowWindow(hwnd, if off { SW_SHOWNOACTIVATE } else { SW_SHOW });
        if !off {
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }
    }
    true
}

pub fn close(kind: PopupKind) {
    close_where(|h| h.panel.kind() == kind);
}

pub fn hide_all(hide: bool) {
    let all: Vec<HWND> = HOSTS.with(|h| h.try_borrow().map(|v| v.iter().map(|h| h.hwnd).collect()).unwrap_or_default());
    for hwnd in all {
        unsafe {
            let _ = ShowWindow(hwnd, if hide { SW_HIDE } else { SW_SHOWNA });
        }
    }
}

pub fn close_all() {
    close_where(|_| true);
}

fn close_where(pred: impl Fn(&Host) -> bool) {
    let gone: Vec<Host> = HOSTS.with(|h| {
        let Ok(mut v) = h.try_borrow_mut() else { return Vec::new() };
        let (out, keep): (Vec<Host>, Vec<Host>) = v.drain(..).partition(pred);
        *v = keep;
        out
    });
    if gone.is_empty() {
        return;
    }
    let mut cmds = Vec::new();
    for mut h in gone {
        cmds.extend(h.panel.closing());
        unsafe {
            let _ = windows::Win32::System::Ole::RevokeDragDrop(h.hwnd);
            let _ = DestroyWindow(h.hwnd);
        }
    }
    exec(cmds);
}

fn pixels((w, h): (f32, f32), scale: f32) -> (i32, i32) {
    ((w * scale).ceil() as i32, (h * scale).ceil() as i32)
}

fn repaint(h: &mut Host) {
    if !h.anim_on {
        paint(h);
    }
}

fn fitting(scale: f32, height: f32, wa: &RECT) -> f32 {
    scale.min((wa.bottom - wa.top - 8) as f32 / height)
}

fn rescale(h: &mut Host, dpi: f32) {
    let wa = info(unsafe { MonitorFromWindow(h.hwnd, MONITOR_DEFAULTTONEAREST) }).rcWork;
    let scale = fitting(dpi / 96.0, h.panel.size().1, &wa);
    let (mw, mh) = pixels(h.panel.max_size(), scale);
    if scale != h.scale && h.gfx.resize(mw as u32, mh as u32, scale * 96.0).is_ok() {
        h.scale = scale;
        h.size_px = (0, 0);
        paint(h);
    }
}

fn revive(h: &mut Host) {
    let (w, t) = pixels(h.panel.max_size(), h.scale);
    if h.gfx.rebuild(h.hwnd, w as u32, t as u32, h.scale * 96.0).is_ok()
        && let Ok(res) = Res::new(&h.gfx, 0)
    {
        h.res = res;
        h.panel.forget_device();
        h.anim_on = true;
        arm(h.hwnd, TIMER_ANIM, super::shell::window::FRAME_MS);
    }
}

fn draw(h: &mut Host) -> windows::core::Result<()> {
    let mut hits = Vec::new();
    let drawn = h.gfx.draw(|| {
        let mut k = Kit::new(&h.gfx, &h.res, Face::Popup, 1.0, &mut hits);
        (k.hover, k.pressed) = (h.hover, h.pressed);
        h.panel.paint(&mut k);
        #[cfg(feature = "perf")]
        super::perf::frames(h.snapshot.as_deref(), "popup", || h.panel.paint(&mut k));
    });
    h.hits = hits;
    drawn
}

fn paint(h: &mut Host) {
    let mut drawn = draw(h);
    let want = pixels(h.panel.size(), h.scale);
    if want != h.size_px {
        h.size_px = want;
        unsafe {
            let _ = SetWindowPos(h.hwnd, None, 0, 0, want.0, want.1, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        drawn = draw(h);
    }
    let animating = h.panel.animating();
    if let Some(dir) = &h.snapshot
        && !animating
    {
        let name = h.panel.snap_name();
        if name != h.saved {
            h.saved = name.clone();
            let _ = h.gfx.save_bmp(&dir.join(format!("{name}.bmp")));
        }
    }
    let shown = h.gfx.present();
    if (drawn.is_err() || shown.is_err()) && h.gfx.lost() {
        return revive(h);
    }
    if animating && !h.anim_on {
        h.anim_on = true;
        arm(h.hwnd, TIMER_ANIM, super::shell::window::FRAME_MS);
    } else if !animating && h.anim_on {
        h.anim_on = false;
        disarm(h.hwnd, TIMER_ANIM);
        h.gfx.trim();
    }
}

fn feed(hwnd: HWND, f: impl FnOnce(&mut Host) -> Vec<Cmd>) -> Vec<Cmd> {
    with_host(hwnd, |h| {
        let out = f(h);
        repaint(h);
        out
    })
    .unwrap_or_default()
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (lx, ly) = words(lp.0);
    let mut cmds: Vec<Cmd> = Vec::new();
    let mut close_me = false;
    let mut answer = Some(LRESULT(0));
    match msg {
        WM_NCHITTEST => {
            let mut pt = POINT { x: lx, y: ly };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut pt);
            }
            let on_hit = with_host(hwnd, |h| hit_at(&h.hits, pt.x as f32 / h.scale, pt.y as f32 / h.scale).is_some()).unwrap_or(true);
            answer = Some(LRESULT(if on_hit { HTCLIENT } else { HTCAPTION } as isize));
        }
        WM_MOUSEMOVE | WM_NCMOUSEMOVE => {
            let client = msg == WM_MOUSEMOVE;
            with_host(hwnd, |h| {
                let (x, y) = (lx as f32 / h.scale, ly as f32 / h.scale);
                h.dragging = h.dragging.filter(|_| client && wp.0 & MK_LBUTTON != 0);
                if let Some(d) = h.dragging {
                    cmds = h.panel.drag(d, x, y);
                    repaint(h);
                    return;
                }
                let id = action_at(&h.hits, x, y).filter(|_| client);
                if client && !h.tracking {
                    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    h.tracking = true;
                }
                if id != h.hover {
                    h.hover = id;
                    h.pressed = h.pressed.filter(|_| h.pressed == id);
                    cmds = h.panel.hover(id);
                    repaint(h);
                }
            });
            answer = client.then_some(LRESULT(0));
        }
        WM_MOUSELEAVE_ => {
            with_host(hwnd, |h| {
                h.tracking = false;
                if h.dragging.is_none() && (h.hover.take().is_some() | h.pressed.take().is_some()) {
                    cmds = h.panel.hover(None);
                    repaint(h);
                }
            });
        }
        WM_LBUTTONDOWN => {
            cmds = feed(hwnd, |h| {
                let (x, y) = (lx as f32 / h.scale, ly as f32 / h.scale);
                let Some(t) = hit_at(&h.hits, x, y).cloned() else { return Vec::new() };
                h.pressed = Some(t.action);
                if !t.drag {
                    return Vec::new();
                }
                h.dragging = Some(t.action);
                unsafe { SetCapture(hwnd) };
                h.panel.drag(t.action, x, y)
            });
        }
        WM_LBUTTONUP => {
            cmds = feed(hwnd, |h| {
                let was = h.pressed.take();
                if h.dragging.take().is_some() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    return Vec::new();
                }
                match action_at(&h.hits, lx as f32 / h.scale, ly as f32 / h.scale) {
                    Some(ID_CLOSE) if was == Some(ID_CLOSE) => h.panel.close(),
                    Some(id) if was == Some(id) => h.panel.click(id),
                    _ => Vec::new(),
                }
            });
        }
        WM_MOUSEWHEEL => {
            cmds = feed(hwnd, |h| h.panel.wheel(words(wp.0 as isize).1));
        }
        WM_KEYDOWN => {
            cmds = feed(hwnd, |h| h.panel.key(wp.0 as u32));
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wp.0 as u32) {
                cmds = feed(hwnd, |h| h.panel.char(c));
            }
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                arm(hwnd, TIMER_DEACT, 60);
            }
            answer = None;
        }
        WM_TIMER => {
            let wants = || with_host(hwnd, |h| h.panel.close_on_deactivate()) == Some(true);
            match wp.0 {
                TIMER_ANIM => {
                    with_host(hwnd, paint);
                }
                TIMER_TICK => {
                    with_host(hwnd, |h| {
                        cmds = h.panel.tick();
                        paint(h);
                    });
                }
                TIMER_OUTSIDE => unsafe {
                    let down = GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0;
                    let was = OUTSIDE_DOWN.with(|c| c.replace(down));
                    if down && !was && !super::system::modal_open() {
                        let (x, y) = cursor_px().unwrap_or_default();
                        let under = GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT);
                        if wants() && !is_ours(under) {
                            if let Some(kind) = with_host(hwnd, |h| h.panel.kind()) {
                                OUTSIDE_CLOSED.with(|c| c.set(Some((kind, std::time::Instant::now()))));
                            }
                            close_me = true;
                        }
                    }
                },
                TIMER_DEACT => unsafe {
                    disarm(hwnd, TIMER_DEACT);
                    let fg = GetForegroundWindow();
                    if wants() && fg != hwnd && !is_ours(fg) && !super::system::modal_open() {
                        close_me = true;
                    }
                },
                _ => {}
            }
        }
        WM_DPICHANGED => {
            unsafe {
                let to = *(lp.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, to.left, to.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
            tell(hwnd, WM_APP_DPI, wp.0);
        }
        WM_APP_DPI => {
            with_host(hwnd, |h| rescale(h, (wp.0 & 0xFFFF) as f32));
        }
        WM_CLOSE => {
            close_me = with_host(hwnd, |h| h.panel.can_close()).unwrap_or(true);
        }
        _ => answer = None,
    }
    exec(cmds);
    if close_me {
        close_where(|h| h.hwnd == hwnd);
    }
    answer.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}

pub const VK_ESC: u32 = VK_ESCAPE.0 as u32;
pub const VK_ENTER: u32 = VK_RETURN.0 as u32;
pub const VK_BACKSPACE: u32 = VK_BACK.0 as u32;

#[cfg(test)]
mod tests {
    use super::*;

    extern "system" fn plain(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }

    #[test]
    fn popups_open_beside_the_notch_with_either_class() {
        let at = (-32000, -32000, 4, 4);
        let notch = window(super::super::look::cover::UNSNAPPED_CLASS, Some(plain), WS_EX_TOOLWINDOW, w!("JayOS"), WS_POPUP, at);
        let all = [notch, popup(true, WS_EX_TOOLWINDOW, at), popup(false, WS_EX_TOOLWINDOW, at)];
        let proc = |h: HWND| unsafe { GetWindowLongPtrW(h, GWLP_WNDPROC) };
        let procs = all.map(|h| proc(h.expect("a window")));
        assert!(procs[0] != procs[1] && procs[1] == procs[2]);
        for h in all.into_iter().flatten() {
            let _ = unsafe { DestroyWindow(h) };
        }
    }
}
