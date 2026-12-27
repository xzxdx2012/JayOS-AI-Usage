use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use jayos_core::model::ProviderId;
use jayos_core::providers::util::{registry_string, tool_dirs, which};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PWSTR};

const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
const LOCAL: &str = "LOCALAPPDATA";
const PROGRAMS: &str = "ProgramFiles";

struct App {
    packages: &'static [&'static str],
    exes: &'static [(&'static str, &'static str)],
    cli: Option<(&'static str, &'static str)>,
    website: &'static str,
}

fn app(id: ProviderId) -> App {
    match id {
        ProviderId::Claude => App {
            packages: &["Claude", "AnthropicPBC", "Anthropic"],
            exes: &[(LOCAL, r"AnthropicClaude\claude.exe"), (LOCAL, r"Programs\Claude\Claude.exe"), (PROGRAMS, r"Claude\Claude.exe"), (LOCAL, r"Claude\Claude.exe")],
            cli: Some(("claude", "auth login")),
            website: "https://claude.ai/",
        },
        ProviderId::Codex => App {
            packages: &["OpenAI.Codex"],
            exes: &[(LOCAL, r"Programs\Codex\Codex.exe"), (PROGRAMS, r"Codex\Codex.exe")],
            cli: Some(("codex", "login")),
            website: "https://chatgpt.com/codex",
        },
        ProviderId::Cursor => App {
            packages: &["Anysphere", "Cursor"],
            exes: &[(LOCAL, r"Programs\cursor\Cursor.exe"), (PROGRAMS, r"Cursor\Cursor.exe")],
            cli: None,
            website: "https://cursor.com/",
        },
        ProviderId::Grok => App {
            packages: &["XAI", "xAI", "Grok"],
            exes: &[(LOCAL, r"Programs\Grok Bot\Grok Bot.exe"), (LOCAL, r"Programs\Grok\Grok.exe"), (PROGRAMS, r"Grok\Grok.exe")],
            cli: Some(("grok", "login")),
            website: "https://grok.com/",
        },
        ProviderId::DeepSeek => App {
            packages: &["DeepSeek"],
            exes: &[(LOCAL, r"Programs\DeepSeek Harness\DeepSeek Harness.exe")],
            cli: None,
            website: "https://chat.deepseek.com/",
        },
        ProviderId::Antigravity => App { packages: &[], exes: &[], cli: Some(("agy", "login")), website: "https://antigravity.google" },
    }
}

fn package_family(packages: &[&str], full: &str) -> Option<String> {
    packages.iter().find(|p| full.strip_prefix(**p).is_some_and(|r| r.starts_with(['.', '_'])))?;
    let (name, rest) = full.split_once('_')?;
    Some(format!("{name}_{}", rest.rsplit('_').next()?))
}

pub fn manifest_app_id(xml: &str) -> Option<String> {
    let i = xml.find("<Application ")?;
    let tag = &xml[i..i + xml[i..].find('>')?];
    let j = tag.find(" Id=\"")? + 5;
    let end = tag[j..].find('"')?;
    Some(tag[j..j + end].to_string())
}

fn package_aumid(packages: &[&str]) -> Option<String> {
    let mut key = HKEY::default();
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(PACKAGES), Some(0), KEY_READ, &mut key) } != ERROR_SUCCESS {
        return None;
    }
    let mut names = (0..).map_while(|index| {
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let read = unsafe { RegEnumKeyExW(key, index, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) };
        (read == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    });
    let found = names.find_map(|name| package_family(packages, &name).map(|family| (name, family)));
    unsafe {
        let _ = RegCloseKey(key);
    }
    let (name, family) = found?;
    let folder = registry_string(HKEY_CURRENT_USER, &format!(r"{PACKAGES}\{name}"), "PackageRootFolder");
    let manifest = folder.and_then(|f| std::fs::read_to_string(Path::new(&f).join("AppxManifest.xml")).ok());
    let app = manifest.as_deref().and_then(manifest_app_id).unwrap_or_else(|| "App".into());
    Some(format!("{family}!{app}"))
}

pub fn desktop_exe(id: ProviderId) -> Option<PathBuf> {
    app(id).exes.iter().map(|(root, rest)| PathBuf::from(std::env::var_os(root).unwrap_or_default()).join(rest)).find(|p| p.is_file())
}

pub fn installed(id: ProviderId) -> bool {
    app(id).cli.map_or_else(|| desktop_exe(id).is_some(), |(tool, _)| which(tool).is_some())
}

pub fn explore(what: impl AsRef<OsStr>) -> bool {
    Command::new("explorer.exe").arg(what).spawn().is_ok()
}

fn console(program: &str) -> Command {
    let mut cmd = Command::new(program);
    if let Ok(path) = std::env::join_paths(tool_dirs()) {
        cmd.env("PATH", path);
    }
    cmd.creation_flags(CREATE_NEW_CONSOLE);
    cmd
}

fn start_desktop(id: ProviderId) -> bool {
    desktop_exe(id).is_some_and(|exe| Command::new(exe).spawn().is_ok())
}

pub fn open_app(id: ProviderId) {
    let app = app(id);
    if let Some(aumid) = package_aumid(app.packages) {
        explore(format!("shell:AppsFolder\\{aumid}"));
    } else if !start_desktop(id) {
        if let Some(path) = app.cli.and_then(|(tool, _)| which(tool)) {
            let _ = console("cmd.exe").raw_arg(format!("/k \"\"{}\"\"", path.display())).spawn();
        } else {
            explore(app.website);
        }
    }
}

pub fn connect(id: ProviderId) -> Option<Child> {
    let Some((tool, args)) = app(id).cli else {
        if !start_desktop(id) {
            if id == ProviderId::DeepSeek {
                explore("https://platform.deepseek.com/sign_in");
            } else {
                open_app(id);
            }
        }
        return None;
    };
    let exe = which(tool).map_or(tool.to_string(), |p| format!("\"{}\"", p.display()));
    console("cmd.exe").raw_arg(format!("/c title Sign in - {tool} {args} & {exe} {args} || pause")).spawn().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_names_and_manifest() {
        let family = |id, full| package_family(app(id).packages, full);
        assert_eq!(family(ProviderId::Claude, "Claude_1.0.0.0_x64__pzs8sxrjxfjjc").as_deref(), Some("Claude_pzs8sxrjxfjjc"));
        assert_eq!(family(ProviderId::Codex, "OpenAI.Codex_2.1.0.0_x64__abc").as_deref(), Some("OpenAI.Codex_abc"));
        assert_eq!(family(ProviderId::Claude, "ClaudeLike.Other_1_x64__p"), None);
        assert_eq!(family(ProviderId::Cursor, "Microsoft.Cursor_1_x64__p"), None);
        let xml = r#"<Package><Applications><Application Id="ClaudeApp" Executable="claude.exe"></Application></Applications></Package>"#;
        assert_eq!(manifest_app_id(xml).as_deref(), Some("ClaudeApp"));
    }
}
