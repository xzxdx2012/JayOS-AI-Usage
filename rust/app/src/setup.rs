use std::io;
use std::path::{Path, PathBuf};

use jayos_core::model::{AgentKind, ProviderId};
use jayos_core::{files::patiently, open_process, process_image, wide};
use jayos_hooks::register::{self, HookFiles, Status};
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

use crate::autostart::RunKey;
use crate::i18n::{t, tf, Lang};
use crate::oldver::Places;
use crate::ui::settings::Settings;

const OLD_PREFIX: &str = "jayos.old-";

#[derive(Clone, Debug)]
pub struct Env {
    pub bin_dir: PathBuf,
    pub run_key: RunKey,
    pub uninstall_key: String,
    pub shortcut: PathBuf,
    pub hooks: HookFiles,
    pub old: Places,
    pub live: bool,
}

impl Env {
    pub fn real() -> Self {
        let shortcut = std::env::var_os("APPDATA")
            .map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\JayOS.lnk"))
            .unwrap_or_else(|| jayos_core::paths::app_data().join("JayOS.lnk"));
        Env {
            bin_dir: crate::install::bin_path().parent().map(Path::to_path_buf).unwrap_or_default(),
            run_key: RunKey::current(),
            uninstall_key: r"Software\Microsoft\Windows\CurrentVersion\Uninstall\JayOS".into(),
            shortcut,
            hooks: HookFiles::for_user(),
            old: Places::real(),
            live: true,
        }
    }

    pub fn sandbox(root: &Path, tag: &str) -> Self {
        Env {
            bin_dir: root.join("bin"),
            run_key: RunKey { subkey: format!(r"Software\JayOS-Test\{tag}\Run") },
            uninstall_key: format!(r"Software\JayOS-Test\{tag}\Uninstall\JayOS"),
            shortcut: root.join("JayOS.lnk"),
            hooks: HookFiles {
                claude_settings: root.join(r".claude\settings.json"),
                codex_hooks: root.join(r".codex\hooks.json"),
                antigravity_hooks: root.join(r".gemini\config\hooks.json"),
                dsh_patch: root.join(r".dsh\cordis.patch.yml"),
            },
            old: Places::sandbox(root, tag),
            live: false,
        }
    }

    pub fn exe(&self) -> PathBuf {
        self.bin_dir.join("jayos.exe")
    }

    pub fn installed(&self) -> bool {
        self.exe().is_file()
    }

    pub fn hook_status(&self, agent: AgentKind) -> Status {
        register::status(agent, &self.hooks, &self.exe())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Ok,
    Fail,
    Skip,
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub mark: Mark,
    pub text: &'static str,
    pub args: Vec<String>,
}

impl Line {
    pub fn new(mark: Mark, text: &'static str, args: &[&str]) -> Self {
        Line { mark, text, args: args.iter().map(|s| s.to_string()).collect() }
    }

    pub fn render(&self) -> String {
        let a: Vec<&dyn std::fmt::Display> = self.args.iter().map(|s| s as &dyn std::fmt::Display).collect();
        tf(self.text, &a)
    }
}

pub fn short(p: &Path) -> String {
    let full = p.display().to_string();
    match std::env::var("LOCALAPPDATA") {
        Ok(l) if !l.is_empty() && full.to_lowercase().starts_with(&l.to_lowercase()) => format!("%LOCALAPPDATA%{}", &full[l.len()..]),
        _ => full,
    }
}

pub fn agent_of(p: ProviderId) -> Option<AgentKind> {
    match p {
        ProviderId::Claude => Some(AgentKind::Claude),
        ProviderId::Codex => Some(AgentKind::Codex),
        ProviderId::DeepSeek => Some(AgentKind::DeepSeek),
        ProviderId::Antigravity => Some(AgentKind::Antigravity),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub agents: Vec<AgentKind>,
    pub autostart: bool,
    pub choices: Option<Choices>,
}

impl Plan {
    pub fn everything() -> Self {
        Plan { agents: register::MANAGED.to_vec(), autostart: true, choices: None }
    }

    pub fn as_it_is(env: &Env) -> Self {
        let connected = |a: &AgentKind| matches!(env.hook_status(*a), Status::Installed | Status::Outdated);
        Plan { agents: register::MANAGED.into_iter().filter(connected).collect(), autostart: env.run_key.enabled(), choices: None }
    }
}

#[derive(Clone, Debug)]
pub struct Choices {
    pub providers: Vec<ProviderId>,
    pub ai_requests: bool,
    pub language: Lang,
    pub mailbox: bool,
}

pub fn set_mailbox(on: bool) {
    use jayos_hooks::mailbox as mb;
    let cfg = mb::Config::load().unwrap_or_default();
    if cfg.enabled == on {
        return;
    }
    if on {
        let _ = jayos_hooks::mail::enable(&mb::config_path(), &crate::ui::mailsetup::default_dir(&cfg));
    } else {
        let _ = mb::Config::update(&mb::config_path(), |c| c.enabled = false);
    }
}

pub fn apply_choices(s: &mut Settings, c: &Choices) {
    s.show_only(&c.providers);
    s.ai_requests = c.ai_requests;
    s.language = c.language;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Stop,
    Copy,
    Hooks(AgentKind),
    Autostart,
    Shortcut,
    Entry,
    Settings,
}

impl Step {
    pub fn doing(self) -> String {
        t(match self {
            Step::Stop => "Preparing…",
            Step::Copy => "Copying JayOS…",
            Step::Hooks(agent) => return tf("Connecting {0}…", &[&agent.display_name()]),
            Step::Autostart => "Setting open at login…",
            Step::Shortcut => "Adding the Start menu shortcut…",
            Step::Entry => "Adding to Apps & Features…",
            Step::Settings => "Saving your choices…",
        })
    }
}

pub fn steps(plan: &Plan) -> Vec<Step> {
    let hooks = plan.agents.iter().map(|a| Step::Hooks(*a));
    let last = [Step::Autostart, Step::Shortcut, Step::Entry, Step::Settings];
    [Step::Stop, Step::Copy].into_iter().chain(hooks).chain(last).collect()
}

fn done(text: &'static str, args: &[&str]) -> Option<Line> {
    Some(Line::new(Mark::Ok, text, args))
}

pub fn outcome<E: std::fmt::Display>(r: Result<(), E>, ok: &'static str, fail: &'static str) -> Option<Line> {
    match r {
        Ok(()) => done(ok, &[]),
        Err(e) => Some(Line::new(Mark::Fail, fail, &[&e.to_string()])),
    }
}

pub fn run_step(env: &Env, plan: &Plan, step: Step, src: &Path, stamp: &str) -> Option<Line> {
    match step {
        Step::Stop => close_running(env),
        Step::Copy => match swap_exe(src, &env.exe(), stamp) {
            Ok(false) => done("JayOS is already up to date", &[]),
            other => outcome(other.map(drop), "JayOS is copied", "Could not copy JayOS: {0}"),
        },
        Step::Hooks(agent) => hooks_line(env, agent),
        Step::Autostart if plan.autostart => outcome(env.run_key.set(Some(&env.exe())).and_then(|()| env.run_key.approve()), "JayOS opens at login", "Could not set open at login: {0}"),
        Step::Autostart => {
            let _ = env.run_key.set(None);
            Some(Line::new(Mark::Skip, "Open at login is off", &[]))
        }
        Step::Shortcut => outcome(make_shortcut(&env.shortcut, &env.exe()), "Start menu shortcut added", "Could not add the Start menu shortcut: {0}"),
        Step::Entry => outcome(write_entry(env), "Added to Apps & Features", "Could not add to Apps & Features: {0}"),
        Step::Settings => {
            if env.live && let Some(c) = &plan.choices {
                let mut s = Settings::load();
                apply_choices(&mut s, c);
                s.save();
                set_mailbox(c.mailbox);
            }
            None
        }
    }
}

pub const CLOSED: &str = "Closed the running JayOS";

fn close_running(env: &Env) -> Option<Line> {
    if env.live && stop_notch(&env.exe()) { done(CLOSED, &[]) } else { None }
}

pub fn aborts<'a>(lines: impl IntoIterator<Item = &'a Line>) -> bool {
    lines.into_iter().any(|l| l.text.starts_with("Could not copy"))
}

pub fn install_all(env: &Env, plan: &Plan, src: &Path, stamp: &str) -> Vec<Line> {
    let mut out = Vec::new();
    for s in steps(plan) {
        out.extend(run_step(env, plan, s, src, stamp));
        if aborts(&out) {
            break;
        }
    }
    out.extend(notes(&out));
    out
}

fn hooks_line(env: &Env, agent: AgentKind) -> Option<Line> {
    let name = agent.display_name();
    if env.hook_status(agent) == Status::AgentMissing {
        return Some(Line::new(Mark::Skip, "{0} connects once it is installed", &[name]));
    }
    match register::install(agent, &env.hooks, &env.exe()) {
        Ok(true) => done("{0} is connected", &[name]),
        Ok(false) => done("{0} was already connected", &[name]),
        Err(e) => hooks_failed(agent, e),
    }
}

fn hooks_failed(agent: AgentKind, e: io::Error) -> Option<Line> {
    Some(Line::new(Mark::Fail, "Could not connect {0}: {1}", &[agent.display_name(), &e.to_string()]))
}

pub fn note(agent: AgentKind) -> Option<&'static str> {
    match agent {
        AgentKind::Codex => Some("Codex: run /hooks once to trust JayOS"),
        AgentKind::DeepSeek => Some("Restart DeepSeek Harness to load the JayOS plugin"),
        _ => None,
    }
}

pub fn notes(lines: &[Line]) -> Vec<Line> {
    let registered = |a: &AgentKind| lines.iter().any(|l| l.text == "{0} is connected" && l.args == [a.display_name()]);
    register::MANAGED.into_iter().filter(registered).filter_map(note).map(|text| Line::new(Mark::Note, text, &[])).collect()
}

fn same_contents(a: &Path, b: &Path) -> bool {
    let size = |p: &Path| std::fs::metadata(p).ok().map(|m| m.len());
    size(a).is_some_and(|n| size(b) == Some(n)) && std::fs::read(a).ok() == std::fs::read(b).ok()
}

pub fn swap_exe(src: &Path, dest: &Path, stamp: &str) -> io::Result<bool> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if !dest.exists() {
        return std::fs::copy(src, dest).map(|_| true);
    }
    if src == dest || same_contents(src, dest) {
        return Ok(false);
    }
    let old = dest.with_file_name(format!("{OLD_PREFIX}{stamp}.exe"));
    let new = dest.with_file_name(format!("{OLD_PREFIX}{stamp}.new"));
    let swapped = std::fs::copy(src, &new).and_then(|_| std::fs::rename(dest, &old)).and_then(|()| {
        patiently(|| std::fs::rename(&new, dest)).inspect_err(|_| {
            let _ = std::fs::rename(&old, dest);
        })
    });
    if swapped.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    swapped.map(|()| true)
}

pub fn download_path(env: &Env, stamp: &str) -> PathBuf {
    env.bin_dir.join(format!("{OLD_PREFIX}setup-{stamp}.exe"))
}

pub fn cleanup_old(bin_dir: &Path) -> usize {
    let Ok(rd) = std::fs::read_dir(bin_dir) else { return 0 };
    rd.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(OLD_PREFIX))
        .filter(|e| std::fs::remove_file(e.path()).is_ok())
        .count()
}

fn reg(r: WIN32_ERROR) -> Result<(), String> {
    if r == ERROR_SUCCESS { Ok(()) } else { Err(format!("registry error {}", r.0)) }
}

pub fn set_value(sub: &str, name: &str, kind: REG_VALUE_TYPE, bytes: &[u8]) -> Result<(), String> {
    reg(unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(sub), &HSTRING::from(name), kind.0, Some(bytes.as_ptr().cast()), bytes.len() as u32) })
}

pub fn set_sz(sub: &str, name: &str, val: &str) -> Result<(), String> {
    let v: Vec<u8> = wide(val).into_iter().flat_map(u16::to_le_bytes).collect();
    set_value(sub, name, REG_SZ, &v)
}

pub fn delete_value(sub: &str, name: &str) -> Result<(), String> {
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(sub), &HSTRING::from(name)) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        r => reg(r),
    }
}

pub fn get_sz(sub: &str, name: &str) -> Option<String> {
    jayos_core::providers::util::registry_string(HKEY_CURRENT_USER, sub, name)
}

pub fn delete_tree(sub: &str) {
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(sub));
    }
}

fn write_entry(env: &Env) -> Result<(), String> {
    let exe = env.exe();
    let texts = [
        ("DisplayName", "JayOS"),
        ("DisplayVersion", crate::update::current()),
        ("Publisher", "JayOS"),
        ("DisplayIcon", &exe.display().to_string()),
        ("InstallLocation", &env.bin_dir.display().to_string()),
        ("UninstallString", &format!("\"{}\" uninstall", exe.display())),
    ];
    let kb = std::fs::metadata(&exe).map_or(0, |m| (m.len() / 1024).max(1) as u32);
    let numbers = [("NoModify", 1), ("NoRepair", 1), ("EstimatedSize", kb)];
    texts.into_iter().try_for_each(|(name, v)| set_sz(&env.uninstall_key, name, v))?;
    numbers.into_iter().try_for_each(|(name, v)| set_value(&env.uninstall_key, name, REG_DWORD, &u32::to_le_bytes(v)))
}

fn make_shortcut(lnk: &Path, exe: &Path) -> windows::core::Result<()> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::Interface;
    if let Some(dir) = lnk.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe))?;
        if let Some(d) = exe.parent() {
            link.SetWorkingDirectory(&HSTRING::from(d))?;
        }
        link.SetDescription(w!("JayOS - AI usage in the notch"))?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(lnk), true)
    }
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

fn notch_window() -> Option<HWND> {
    unsafe { FindWindowW(crate::ui::look::cover::UNSNAPPED_CLASS, w!("JayOS")).or_else(|_| FindWindowW(w!("JayOSNotch"), None)).ok() }
}

pub fn show_running() {
    if let Some(hwnd) = notch_window() {
        crate::ui::kit::tell(hwnd, crate::state::WM_APP_SHOW, 0);
    }
}

pub fn stop_notch(exe: &Path) -> bool {
    use windows::Win32::System::Threading::*;
    unsafe {
        let Some(hwnd) = notch_window() else { return false };
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == std::process::id() || !process_image(pid).is_some_and(|p| same_path(Path::new(&p), exe)) {
            return false;
        }
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        if let Some(h) = open_process(pid, PROCESS_SYNCHRONIZE | PROCESS_TERMINATE)
            && WaitForSingleObject(*h, 3000) != WAIT_OBJECT_0
        {
            let _ = TerminateProcess(*h, 0);
            let _ = WaitForSingleObject(*h, 1000);
        }
    }
    true
}

pub fn uninstall_all(env: &Env, keep_settings: bool) -> Vec<Line> {
    let mut out: Vec<Line> = close_running(env).into_iter().collect();
    for agent in register::MANAGED {
        out.extend(match register::uninstall(agent, &env.hooks) {
            Ok(true) => done("{0} hooks removed", &[agent.display_name()]),
            Ok(false) => None,
            Err(e) => hooks_failed(agent, e),
        });
    }
    out.extend(outcome(env.run_key.set(None), "Open at login removed", "Could not set open at login: {0}"));
    if std::fs::remove_file(&env.shortcut).is_ok() {
        out.extend(done("Start menu shortcut removed", &[]));
    }
    delete_tree(&env.uninstall_key);
    out.extend(done("Removed from Apps & Features", &[]));
    if env.live {
        for session in jayos_hooks::mailbox::listening_sessions() {
            jayos_hooks::mailbox::clear_listening(&session);
        }
        let _ = std::fs::rename(env.exe(), env.bin_dir.join(format!("{OLD_PREFIX}{}.exe", crate::install::stamp())));
        let scheduled = run_when_closed(&delete_command(env, keep_settings, &jayos_core::paths::app_data())).map(std::mem::forget);
        out.extend(outcome(scheduled, "The program file is deleted once this window closes", "Could not schedule deleting the program file: {0}"));
    }
    out
}

pub fn delete_command(env: &Env, keep_settings: bool, data_dir: &Path) -> String {
    let bin = env.bin_dir.display();
    let exe = env.exe();
    let mut c = String::from("set /p closed=");
    for ours in [Some(format!("\"{bin}\\{OLD_PREFIX}*\"")), exe.exists().then(|| format!("\"{}\"", exe.display()))].into_iter().flatten() {
        c.push_str(&format!(" & (for /l %i in (1,1,120) do @if exist {ours} (del /f /q {ours} >nul 2>&1 & if exist {ours} ping -n 2 127.0.0.1 >nul))"));
    }
    c.push_str(&format!(" & rmdir \"{bin}\""));
    if !keep_settings {
        c.push_str(&format!(" & if not exist \"{}\" rd /s /q \"{}\"", exe.display(), data_dir.display()));
    }
    c
}

fn run_when_closed(cmd: &str) -> io::Result<Option<std::process::ChildStdin>> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut child = Command::new("cmd")
        .creation_flags(0x0800_0000)
        .raw_arg(format!("/s /c \"{cmd}\""))
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(child.stdin.take())
}

pub fn launch(env: &Env) {
    use std::os::windows::process::CommandExt;
    if env.live {
        let _ = std::process::Command::new(env.exe()).creation_flags(0x0000_0008).spawn();
    }
}

#[cfg(test)]
pub struct Sandbox {
    pub env: Env,
    pub root: jayos_core::files::Temp,
}

#[cfg(test)]
impl Sandbox {
    pub fn new(name: &str) -> Self {
        let root = jayos_core::files::Temp::new(&format!("setup-{name}"));
        Sandbox { env: Env::sandbox(&root, &format!("{name}-{}", std::process::id())), root }
    }

    pub fn dir(&self, name: &str) -> PathBuf {
        let d = self.root.join(name);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    pub fn file(&self, name: &str, body: &str) -> PathBuf {
        let p = self.root.join(name);
        std::fs::write(&p, body).unwrap();
        p
    }
}

#[cfg(test)]
impl Drop for Sandbox {
    fn drop(&mut self) {
        delete_tree(self.env.uninstall_key.rsplit_once(r"\Uninstall").unwrap().0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jayos_core::providers::util::registry_dword;
    use std::time::Duration;

    fn plan(agents: &[AgentKind]) -> Plan {
        Plan { agents: agents.to_vec(), ..Plan::everything() }
    }

    fn has(lines: &[Line], text: &str, name: &str) -> bool {
        lines.iter().any(|l| l.text == text && l.args[0] == name)
    }

    fn files_in(d: &Path) -> usize {
        std::fs::read_dir(d).unwrap().count()
    }

    fn until(ok: impl Fn() -> bool) {
        for _ in 0..200 {
            if ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("it did not happen");
    }

    #[test]
    fn swap_fresh_unchanged_and_replaced() {
        let s = Sandbox::new("swap");
        let (a, b) = (s.file("a.exe", "one"), s.file("b.exe", "two!"));
        let (bin, dest) = (&s.env.bin_dir, s.env.exe());
        assert!(swap_exe(&a, &dest, "1").unwrap());
        assert!(!swap_exe(&a, &dest, "2").unwrap());
        assert!(swap_exe(&b, &dest, "3").unwrap());
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "two!");
        assert_eq!(std::fs::read_to_string(bin.join("jayos.old-3.exe")).unwrap(), "one");
        assert_eq!(cleanup_old(bin), 1);
        assert_eq!(files_in(bin), 1, "only the new exe is left");
    }

    #[test]
    fn failed_copy_puts_the_old_exe_back() {
        let s = Sandbox::new("swapfail");
        let dest = s.file("jayos.exe", "old");
        assert!(swap_exe(&s.root.join("missing.exe"), &dest, "9").is_err());
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "old");
        assert_eq!(files_in(&s.root), 1, "no half-made copy stays");
    }

    #[test]
    fn install_writes_run_entry_shortcut_and_hooks() {
        let s = Sandbox::new("full");
        let e = &s.env;
        s.dir(".claude");
        let lines = install_all(e, &plan(&[AgentKind::Claude, AgentKind::Codex]), &s.file("src.exe", "exe v1"), "t");
        assert!(has(&lines, "{0} is connected", "Claude Code"), "{lines:?}");
        assert!(has(&lines, "{0} connects once it is installed", "Codex"));
        assert!(!lines.iter().any(|l| l.mark == Mark::Fail), "{lines:?}");
        assert!(e.exe().is_file());
        let quoted = format!("\"{}\"", e.exe().display());
        assert_eq!(e.run_key.get(), Some(quoted.clone()));
        for (name, value) in [("DisplayName", "JayOS"), ("DisplayVersion", env!("CARGO_PKG_VERSION")), ("UninstallString", &format!("{quoted} uninstall"))] {
            assert_eq!(get_sz(&e.uninstall_key, name).as_deref(), Some(value));
        }
        let number = |name| registry_dword(HKEY_CURRENT_USER, &e.uninstall_key, name);
        assert_eq!(number("NoModify"), Some(1));
        assert!(number("EstimatedSize").unwrap() >= 1);
        assert!(e.shortcut.is_file());
        assert!(std::fs::read_to_string(&e.hooks.claude_settings).unwrap().contains("jayos"));
    }

    #[test]
    fn upgrade_keeps_hooks_untouched_and_swaps_the_exe() {
        let s = Sandbox::new("upgrade");
        let e = &s.env;
        s.dir(".codex");
        let p = plan(&[AgentKind::Codex]);
        let first = install_all(e, &p, &s.file("v1.exe", "exe v1"), "a");
        assert!(first.iter().any(|l| l.mark == Mark::Note && l.text.starts_with("Codex")), "first install asks for trust");
        let before = std::fs::read_to_string(&e.hooks.codex_hooks).unwrap();
        let second = install_all(e, &p, &s.file("v2.exe", "exe v2 longer"), "b");
        assert_eq!(std::fs::read_to_string(e.exe()).unwrap(), "exe v2 longer");
        assert!(e.bin_dir.join("jayos.old-b.exe").is_file());
        assert!(has(&second, "{0} was already connected", "Codex"), "{second:?}");
        assert!(!second.iter().any(|l| l.mark == Mark::Note), "no new Codex trust needed");
        assert_eq!(std::fs::read_to_string(&e.hooks.codex_hooks).unwrap(), before);
    }

    #[test]
    fn an_update_changes_no_choice() {
        let s = Sandbox::new("asis");
        let e = &s.env;
        s.dir(".claude");
        s.dir(".codex");
        install_all(e, &Plan { autostart: false, ..plan(&[AgentKind::Codex]) }, &s.file("v1.exe", "exe v1"), "a");
        let file = download_path(e, "b");
        std::fs::write(&file, "exe v2 longer").unwrap();
        let lines = install_all(e, &Plan::as_it_is(e), &file, "b");
        assert!(!lines.iter().any(|l| l.mark == Mark::Fail), "{lines:?}");
        assert_eq!(std::fs::read_to_string(e.exe()).unwrap(), "exe v2 longer");
        assert_eq!(e.hook_status(AgentKind::Codex), Status::Installed);
        assert_eq!(e.hook_status(AgentKind::Claude), Status::NotInstalled, "hooks switched off by hand stay off");
        assert!(e.run_key.get().is_none());
        assert_eq!(cleanup_old(&e.bin_dir), 2, "the old program and the downloaded setup");
    }

    #[test]
    fn failed_copy_stops_the_install() {
        let s = Sandbox::new("abort");
        assert!(aborts(&install_all(&s.env, &plan(&[]), &s.root.join("nope.exe"), "t")));
        assert!(s.env.run_key.get().is_none());
        assert!(get_sz(&s.env.uninstall_key, "DisplayName").is_none());
    }

    #[test]
    fn uninstall_removes_everything_it_made() {
        let s = Sandbox::new("remove");
        let e = &s.env;
        s.dir(".claude");
        install_all(e, &plan(&[AgentKind::Claude]), &s.file("src.exe", "x"), "t");
        assert!(has(&uninstall_all(e, true)[..1], "{0} hooks removed", "Claude Code"));
        assert!(e.run_key.get().is_none());
        assert!(!e.shortcut.exists());
        assert!(get_sz(&e.uninstall_key, "DisplayName").is_none());
        assert!(e.exe().is_file(), "the exe is only deleted by a live run");
    }

    #[test]
    fn delete_command_keeps_or_wipes_settings() {
        let s = Sandbox::new("cmd");
        let keep = delete_command(&s.env, true, &s.root);
        assert!(keep.contains("del /f /q") && !keep.contains("rd /s"));
        assert!(delete_command(&s.env, false, &s.root).contains("rd /s /q"));
    }

    #[test]
    fn the_program_file_goes_once_the_window_and_its_users_are_gone() {
        use std::os::windows::fs::OpenOptionsExt;
        let s = Sandbox::new("gone");
        let e = &s.env;
        let (bin, data) = (s.dir("bin"), s.dir("data"));
        s.file(r"bin\jayos.exe", "x");
        let old = s.file(r"bin\jayos.old-1.exe", "x");
        let in_use = std::fs::OpenOptions::new().read(true).share_mode(0).open(e.exe()).unwrap();
        let window = run_when_closed(&delete_command(e, false, &data)).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        assert!(old.is_file(), "nothing is deleted while the window is open");
        drop(window);
        std::thread::sleep(Duration::from_millis(2500));
        assert!(e.exe().is_file() && data.is_dir(), "it waits for the file to be free");
        drop(in_use);
        until(|| !bin.exists() && !data.exists());
    }

    #[test]
    fn a_new_install_survives_the_old_uninstall() {
        let s = Sandbox::new("again");
        s.dir("bin");
        let data = s.dir("data");
        let old = s.file(r"bin\jayos.old-1.exe", "x");
        let window = run_when_closed(&delete_command(&s.env, false, &data)).unwrap();
        s.file(r"bin\jayos.exe", "new");
        drop(window);
        until(|| !old.exists());
        std::thread::sleep(Duration::from_millis(500));
        assert!(s.env.exe().is_file() && data.is_dir());
    }

    #[test]
    fn choices_land_in_settings() {
        let mut s = Settings::default();
        apply_choices(&mut s, &Choices { providers: vec![ProviderId::Claude], ai_requests: false, language: Lang::Zh, mailbox: false });
        assert!(s.providers_chosen && !s.ai_requests && s.language == Lang::Zh);
        assert_eq!(s.hidden.len(), ProviderId::ALL.len() - 1);
        apply_choices(&mut s, &Choices { providers: vec![], ai_requests: true, language: Lang::En, mailbox: false });
        assert!(!s.hidden.contains(&ProviderId::Codex));
    }
}
