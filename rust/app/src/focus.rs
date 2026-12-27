use jayos_core::model::AgentKind;

#[derive(Clone, Debug, PartialEq)]
pub struct WinProc {
    pub pid: u32,
    pub name: String,
    pub path: String,
    pub hwnd: isize,
}

fn app_of(agent: AgentKind) -> (&'static [&'static str], &'static [&'static str]) {
    match agent {
        AgentKind::Claude => (&["Claude"], &["anthropicclaude"]),
        AgentKind::Codex => (&["Codex", "ChatGPT"], &["openai.codex"]),
        AgentKind::DeepSeek => (&["DeepSeek Harness"], &["deepseek harness", "\\.dsh\\"]),
        AgentKind::Antigravity => (&["Antigravity"], &["\\antigravity\\"]),
        AgentKind::Other => (&[], &[]),
    }
}

fn is_app(agent: AgentKind, p: &WinProc) -> bool {
    let (names, hints) = app_of(agent);
    names.iter().any(|n| p.name.eq_ignore_ascii_case(n)) || hints.iter().any(|h| p.path.contains(h))
}

fn pick<'a>(chain: &[u32], agent: AgentKind, me: u32, procs: &'a [WinProc]) -> Option<&'a WinProc> {
    let others = || procs.iter().filter(|p| p.pid != me);
    chain
        .iter()
        .find_map(|pid| others().find(|p| p.pid == *pid && !p.name.eq_ignore_ascii_case("explorer")))
        .or_else(|| others().find(|p| is_app(agent, p)))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    link: Option<String>,
    session: Option<String>,
    window: Option<isize>,
}

fn is_editor(process: &str) -> bool {
    ["code", "code - insiders", "cursor"].iter().any(|e| process.eq_ignore_ascii_case(e))
}

pub fn titled(cwd: &str, windows: &[(isize, String)]) -> Option<isize> {
    let names = |title: &str, folder: &str| title.split(" - ").any(|part| part.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with(' ')));
    std::path::Path::new(cwd.trim())
        .ancestors()
        .filter_map(|dir| dir.file_name())
        .find_map(|folder| windows.iter().find(|(_, title)| names(&title.to_lowercase(), &folder.to_string_lossy().to_lowercase())).map(|w| w.0))
}

#[derive(Clone, Copy, Debug)]
pub struct Place<'a> {
    pub agent: AgentKind,
    pub chain: &'a [u32],
    pub app_session: &'a str,
    pub session: &'a str,
    pub cwd: &'a str,
}

fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

const CLAUDE: &str = "claude://claude.ai/epitaxy/";
const CODEX: &str = "codex://threads/";
const DSH: &str = "dsh://open";

fn link_of(p: &Place, in_app: bool) -> Option<String> {
    match p.agent {
        AgentKind::Claude | AgentKind::Other if p.app_session.starts_with("local_") && plain_id(p.app_session) => Some(format!("{CLAUDE}{}", p.app_session)),
        AgentKind::Codex if in_app && plain_id(p.session) => Some(format!("{CODEX}{}", p.session)),
        AgentKind::DeepSeek if in_app => Some(DSH.into()),
        _ => None,
    }
}

fn is_ours(link: &str) -> bool {
    link == DSH || [CLAUDE, CODEX].iter().any(|app| link.strip_prefix(app).is_some_and(plain_id))
}

pub fn open(link: &str) -> i32 {
    let ours = is_ours(link);
    if ours {
        sys::open_link(link, false);
    }
    i32::from(!ours)
}

pub fn plan_for(p: &Place, me: u32, procs: &[WinProc], in_app: bool) -> Plan {
    let window = pick(p.chain, p.agent, me, procs);
    Plan {
        link: link_of(p, in_app || window.is_some_and(|w| is_app(p.agent, w))),
        session: (p.agent == AgentKind::DeepSeek && plain_id(p.session)).then(|| p.session.into()),
        window: window.map(|w| w.hwnd),
    }
}

pub fn plan(p: &Place) -> Plan {
    let hints = app_of(p.agent).1;
    let in_app = p.agent == AgentKind::DeepSeek || p.chain.iter().map(|pid| sys::exe_path(*pid)).any(|exe| hints.iter().any(|h| exe.contains(h)));
    let procs = sys::windowed_processes();
    let mut plan = plan_for(p, std::process::id(), &procs, in_app);
    if plan.link.is_none()
        && let Some(editor) = procs.iter().find(|w| Some(w.hwnd) == plan.window && is_editor(&w.name))
    {
        plan.window = titled(p.cwd, &sys::titles_of(editor.pid)).or(plan.window);
    }
    plan
}

pub fn run(plan: Plan) {
    if let Some(session) = &plan.session {
        jayos_hooks::dsh::show(&jayos_hooks::register::HookFiles::for_user(), session);
    }
    let shown = plan.window.is_some_and(|h| sys::bring_forward(h, plan.link.is_none()));
    let what = match &plan {
        Plan { link: Some(link), .. } => {
            let above = plan.window.is_some_and(sys::is_above_us);
            sys::open_link(link, above && sys::may_rise());
            if above { "its app above us, by link" } else { "its app, by link" }
        }
        Plan { window: Some(_), .. } => "its window",
        _ => "no window found",
    };
    crate::ui::ui_trace(&format!("jump: {what}, window in front: {shown}"));
}

pub fn title_of(h: windows::Win32::Foundation::HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

mod sys {
    use super::WinProc;
    use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
    use windows::Win32::Graphics::Dwm::{DWM_CLOAKED_SHELL, DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::Security::TOKEN_QUERY;
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::BOOL;

    pub struct Found {
        pub pid: u32,
        pub hwnd: isize,
        pub away: bool,
    }

    pub fn note(out: &mut Vec<Found>, w: Found) {
        match out.iter_mut().find(|o| o.pid == w.pid) {
            None => out.push(w),
            Some(o) if o.away && !w.away => *o = w,
            Some(_) => {}
        }
    }

    unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> BOOL {
        let out = unsafe { &mut *(lp.0 as *mut Vec<Found>) };
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
                return BOOL(1);
            }
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOOLWINDOW.0 != 0 {
                return BOOL(1);
            }
            let mut cloaked = 0u32;
            if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4).is_err() {
                cloaked = 0;
            }
            if cloaked != 0 && cloaked != DWM_CLOAKED_SHELL {
                return BOOL(1);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != 0 {
                out.push(Found { pid, hwnd: hwnd.0 as isize, away: cloaked != 0 });
            }
        }
        BOOL(1)
    }

    pub fn exe_path(pid: u32) -> String {
        jayos_core::process_image(pid).unwrap_or_default().to_lowercase()
    }

    fn windows() -> Vec<Found> {
        let mut all: Vec<Found> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize));
        }
        all
    }

    pub fn titles_of(pid: u32) -> Vec<(isize, String)> {
        windows().into_iter().filter(|w| w.pid == pid).map(|w| (w.hwnd, super::title_of(HWND(w.hwnd as *mut _)))).collect()
    }

    pub fn windowed_processes() -> Vec<WinProc> {
        let mut found: Vec<Found> = Vec::new();
        windows().into_iter().for_each(|w| note(&mut found, w));
        found
            .into_iter()
            .map(|Found { pid, hwnd, .. }| {
                let path = exe_path(pid);
                let name = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                WinProc { pid, name, path, hwnd }
            })
            .collect()
    }

    pub fn is_above_us(hwnd: isize) -> bool {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut pid)) };
        let mut token = windows::core::Owned::<HANDLE>::default();
        jayos_core::open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION).is_none_or(|p| unsafe { OpenProcessToken(*p, TOKEN_QUERY, &mut *token) }.is_err())
    }

    pub fn may_rise() -> bool {
        jayos_core::providers::util::registry_dword(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System", "ConsentPromptBehaviorAdmin") == Some(0)
    }

    pub fn open_link(link: &str, rise: bool) {
        use windows::Win32::System::Com::*;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::core::{HSTRING, PCWSTR, w};
        let (verb, file, args) =
            if rise { (w!("runas"), HSTRING::from(crate::install::bin_path().as_path()), HSTRING::from(format!("open {link}"))) } else { (w!("open"), HSTRING::from(link), HSTRING::new()) };
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            ShellExecuteW(None, verb, &file, &args, PCWSTR::null(), SW_SHOWNORMAL);
            CoUninitialize();
        }
    }

    fn soon(tries: u32, there: impl Fn() -> bool) -> bool {
        (0..tries).any(|_| {
            there() || {
                std::thread::sleep(std::time::Duration::from_millis(10));
                false
            }
        })
    }

    fn in_front(h: HWND) -> bool {
        soon(8, || unsafe { GetForegroundWindow() == h && !IsIconic(h).as_bool() })
    }

    pub fn restore(h: HWND) {
        unsafe {
            if !IsIconic(h).as_bool() {
                return;
            }
            let _ = ShowWindow(h, SW_RESTORE);
            if IsIconic(h).as_bool() {
                let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0));
                soon(40, || !IsIconic(h).as_bool());
            }
        }
    }

    pub fn bring_forward(hwnd: isize, flash: bool) -> bool {
        let h = HWND(hwnd as *mut _);
        unsafe {
            if !IsWindow(Some(h)).as_bool() {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            restore(h);
            let fg = GetForegroundWindow();
            let fg_thread = if fg.is_invalid() { 0 } else { GetWindowThreadProcessId(fg, None) };
            let me = GetCurrentThreadId();
            let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
            let _ = BringWindowToTop(h);
            let ok = SetForegroundWindow(h).as_bool();
            if attached {
                let _ = AttachThreadInput(me, fg_thread, false);
            }
            let mut shown = ok && in_front(h);
            if !shown {
                SwitchToThisWindow(h, true);
                shown = in_front(h);
            }
            if !shown && flash {
                let _ = ShowWindow(h, SW_MINIMIZE);
                restore(h);
                let _ = SetForegroundWindow(h);
                shown = in_front(h);
                if !shown {
                    let info = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd: h, dwFlags: FLASHW_ALL | FLASHW_TIMERNOFG, uCount: 3, dwTimeout: 0 };
                    let _ = FlashWindowEx(&info);
                }
            }
            shown
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, name: &str, path: &str, hwnd: isize) -> WinProc {
        WinProc { pid, name: name.into(), path: path.to_lowercase(), hwnd }
    }

    fn pick(chain: &[u32], agent: AgentKind, me: u32, procs: &[WinProc]) -> Option<isize> {
        super::pick(chain, agent, me, procs).map(|w| w.hwnd)
    }

    fn table() -> Vec<WinProc> {
        vec![
            p(10, "WindowsTerminal", r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal\WindowsTerminal.exe", 0x100),
            p(20, "Code", r"C:\Users\u\AppData\Local\Programs\Microsoft VS Code\Code.exe", 0x200),
            p(30, "claude", r"C:\Users\u\AppData\Local\AnthropicClaude\app-1.0\claude.exe", 0x300),
            p(40, "ChatGPT", r"C:\Program Files\WindowsApps\OpenAI.ChatGPT\ChatGPT.exe", 0x400),
            p(50, "DeepSeek Harness", r"C:\Users\u\AppData\Local\Programs\DeepSeek Harness\DeepSeek Harness.exe", 0x500),
            p(60, "jayos", r"C:\Users\u\AppData\Local\JayOS\bin\jayos.exe", 0x600),
        ]
    }

    #[test]
    fn nearest_windowed_ancestor_wins() {
        assert_eq!(pick(&[7, 8, 10, 1], AgentKind::Claude, 60, &table()), Some(0x100));
        assert_eq!(pick(&[7, 9, 20, 10], AgentKind::Codex, 60, &table()), Some(0x200));
        assert_eq!(pick(&[60, 10], AgentKind::Claude, 60, &table()), Some(0x100));
    }

    #[test]
    fn a_window_on_another_desktop_counts() {
        let mut out = Vec::new();
        sys::note(&mut out, sys::Found { pid: 1, hwnd: 10, away: true });
        sys::note(&mut out, sys::Found { pid: 2, hwnd: 20, away: true });
        sys::note(&mut out, sys::Found { pid: 1, hwnd: 11, away: false });
        sys::note(&mut out, sys::Found { pid: 1, hwnd: 12, away: false });
        let all: Vec<_> = out.iter().map(|f| (f.pid, f.hwnd)).collect();
        assert_eq!(all, [(1, 11), (2, 20)], "this desktop's window first, else the other's");
    }

    #[test]
    fn falls_back_to_the_agent_app() {
        assert_eq!(pick(&[7, 8], AgentKind::Claude, 60, &table()), Some(0x300), "matched by name, case-insensitive");
        assert_eq!(pick(&[], AgentKind::Codex, 60, &table()), Some(0x400));
        assert_eq!(pick(&[], AgentKind::DeepSeek, 60, &table()), Some(0x500));
        let by_path = vec![p(70, "app", r"C:\Program Files\WindowsApps\OpenAI.Codex_1.0\app\Codex Desktop.exe", 0x700)];
        assert_eq!(pick(&[], AgentKind::Codex, 60, &by_path), Some(0x700), "matched by the install path");
    }

    #[test]
    fn nothing_when_no_window_fits() {
        assert_eq!(pick(&[7, 8], AgentKind::Antigravity, 60, &table()), None);
        assert_eq!(pick(&[], AgentKind::Claude, 60, &[]), None);
        let only_me = vec![p(60, "Claude", "", 0x600)];
        assert_eq!(pick(&[], AgentKind::Claude, 60, &only_me), None);
    }

    fn at<'a>(agent: AgentKind, chain: &'a [u32], cwd: &'a str) -> Place<'a> {
        Place { agent, chain, app_session: "", session: "0b7f-1", cwd }
    }

    fn goes(link: &str, window: isize) -> Plan {
        Plan { link: (!link.is_empty()).then(|| link.into()), session: link.starts_with("dsh:").then(|| "0b7f-1".into()), window: (window != 0).then_some(window) }
    }

    #[test]
    fn editor_sessions_raise_the_window_of_their_folder() {
        let procs = table();
        let go = |chain: &[u32], cwd: &str| plan_for(&at(AgentKind::Claude, chain, cwd), 60, &procs, false);
        assert_eq!(go(&[7, 9, 20, 10], r"C:\work\api"), goes("", 0x200), "the folder is never handed to the editor");
        assert_eq!(go(&[7, 10], r"C:\work\api"), goes("", 0x100));
        assert!(is_editor("Cursor") && is_editor("code - insiders") && !is_editor("Notepad"));
        let open = [(1, "notes.md - blog - Visual Studio Code".to_string()), (2, "main.rs - API (Workspace) - Visual Studio Code".to_string()), (3, "api.md - docs - Cursor".to_string())];
        assert_eq!(titled(r"C:\work\api\rust", &open), Some(2), "the nearest folder a window names");
        assert_eq!(titled(r"C:\work\docs", &open), Some(3));
        assert_eq!(titled(r"C:\work\other", &open), None);
        assert_eq!(titled("", &open), None);
    }

    #[test]
    fn a_shell_started_from_explorer_does_not_raise_a_folder() {
        let procs = [p(5, "explorer", r"C:\Windows\explorer.exe", 0x50), p(30, "claude", r"C:\Users\u\AppData\Local\AnthropicClaude\claude.exe", 0x300)];
        assert_eq!(pick(&[7, 5], AgentKind::Claude, 60, &procs), Some(0x300));
        assert_eq!(pick(&[7, 5], AgentKind::Codex, 60, &procs), None);
    }

    #[test]
    fn desktop_apps_open_the_very_session() {
        let procs = table();
        let claude = Place { app_session: "local_e8d4-1", ..at(AgentKind::Claude, &[7, 30], r"C:\work") };
        assert_eq!(plan_for(&claude, 60, &procs, false), goes("claude://claude.ai/epitaxy/local_e8d4-1", 0x300));
        assert_eq!(plan_for(&claude, 60, &[], false), goes("claude://claude.ai/epitaxy/local_e8d4-1", 0));
        let odd = Place { app_session: "local_1/../x?y=1", ..claude };
        assert_eq!(plan_for(&odd, 60, &procs, false), goes("", 0x300));
        assert_eq!(plan_for(&at(AgentKind::Codex, &[7, 40], ""), 60, &procs, true), goes("codex://threads/0b7f-1", 0x400));
        assert_eq!(plan_for(&at(AgentKind::Codex, &[7], ""), 60, &procs, false), goes("codex://threads/0b7f-1", 0x400), "the way back is lost, the app is there");
        assert_eq!(plan_for(&at(AgentKind::Codex, &[7, 10], ""), 60, &procs, false), goes("", 0x100));
        assert_eq!(plan_for(&at(AgentKind::DeepSeek, &[], ""), 60, &procs, true), goes("dsh://open", 0x500));
        assert_eq!(plan_for(&at(AgentKind::Antigravity, &[], ""), 60, &[], false), goes("", 0));
    }

    #[test]
    fn only_links_to_a_session_are_opened() {
        for link in ["claude://claude.ai/epitaxy/local_e8d4-1", "codex://threads/0b7f-1", "dsh://open"] {
            assert!(is_ours(link), "{link}");
        }
        for link in ["", "https://example.com", "claude://claude.ai/epitaxy/", "claude://claude.ai/epitaxy/a/../b", "codex://threads/x?y=1", "dsh://open/x", "calc.exe"] {
            assert!(!is_ours(link), "{link}");
        }
    }

    #[test]
    #[ignore = "brings a real window forward"]
    fn live_jump() {
        let Ok(to) = std::env::var("JAYOS_JUMP") else { return };
        let (agent, id) = to.split_once(' ').expect("agent and id");
        let place = match agent {
            "codex" => Place { session: id, ..at(AgentKind::Codex, &[], "") },
            "deepseek" => Place { session: id, ..at(AgentKind::DeepSeek, &[], "") },
            _ => Place { app_session: id, ..at(AgentKind::Claude, &[], "") },
        };
        run(plan_for(&place, std::process::id(), &sys::windowed_processes(), true));
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
}
