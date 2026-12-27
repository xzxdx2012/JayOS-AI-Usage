use std::path::{Path, PathBuf};

use jayos_hooks::register;

use crate::setup::{self, Env, Line};

const MARKER: &str = "unified-overlay.ps1";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\JayOS.AIUsage";

#[derive(Clone, Debug)]
pub struct Places {
    pub dirs: Vec<PathBuf>,
    pub key: String,
    pub links: Vec<PathBuf>,
}

impl Places {
    pub fn real() -> Self {
        use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_Startup};
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let link = |id, name: &str| known_folder(id).map(|d| d.join(name));
        Places {
            dirs: local.iter().flat_map(|l| [l.join("JayOS AI Usage"), l.join("AIUsageOverlay")]).collect(),
            key: UNINSTALL_KEY.into(),
            links: [
                link(&FOLDERID_Startup, "AIUsageOverlay.lnk"),
                link(&FOLDERID_Programs, "JayOS AI Usage.lnk"),
                link(&FOLDERID_Programs, "JayOS (old version).lnk"),
                link(&FOLDERID_Desktop, "JayOS AI Usage.lnk"),
            ]
            .into_iter()
            .flatten()
            .collect(),
        }
    }

    pub fn sandbox(root: &Path, tag: &str) -> Self {
        Places {
            dirs: vec![root.join("JayOS AI Usage"), root.join("AIUsageOverlay")],
            key: format!(r"Software\JayOS-Test\{tag}\Uninstall\JayOS.AIUsage"),
            links: vec![root.join("AIUsageOverlay.lnk"), root.join("JayOS AI Usage.lnk")],
        }
    }
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Old {
    pub version: String,
    pub dirs: Vec<PathBuf>,
}

fn is_install(dir: &Path) -> bool {
    dir.is_absolute() && dir.parent().is_some() && dir.join(MARKER).is_file() && !dir.join(".git").exists()
}

pub fn find(env: &Env) -> Option<Old> {
    let p = &env.old;
    let registered = setup::get_sz(&p.key, "InstallLocation");
    let mut dirs: Vec<PathBuf> = Vec::new();
    for d in registered.iter().map(|d| PathBuf::from(d.trim_end_matches(['\\', '/']))).chain(p.dirs.iter().cloned()) {
        if is_install(&d) && !dirs.iter().any(|x| setup::same_path(x, &d)) {
            dirs.push(d);
        }
    }
    let there = !dirs.is_empty() || registered.is_some() || p.links.iter().any(|l| l.exists()) || register::has_old_hooks(&env.hooks, &dirs);
    there.then(|| Old { version: setup::get_sz(&p.key, "DisplayVersion").unwrap_or_default(), dirs })
}

pub const DOING: [&str; 4] = ["Closing the old JayOS…", "Disconnecting it from Claude Code and Codex…", "Removing its shortcuts…", "Moving its files to the Recycle Bin…"];

pub const STEPS: [fn(&Env, &Old) -> Option<Line>; 4] = [
    |env, old| {
        if env.live {
            close_app(&old.dirs);
        }
        setup::outcome(Ok::<_, String>(()), "Closed the old JayOS", "")
    },
    |env, old| setup::outcome(register::remove_old_hooks(&env.hooks, &old.dirs), "Its hooks are removed from Claude Code and Codex", "Could not remove its hooks: {0}"),
    |env, _| {
        let r = env.old.links.iter().filter(|l| l.exists()).try_for_each(std::fs::remove_file);
        setup::outcome(r, "It no longer starts with Windows", "Could not remove its shortcuts: {0}")
    },
    |env, old| {
        let r = old.dirs.iter().try_for_each(|d| remove_dir(env, d)).inspect(|()| setup::delete_tree(&env.old.key));
        setup::outcome(r, "Its files are in the Recycle Bin", "Could not remove its folder: {0}")
    },
];

fn close_app(dirs: &[PathBuf]) {
    use std::os::windows::process::CommandExt;
    const SCRIPT: &str = r#"
$dirs = @($env:JAYOS_OLD_DIRS -split '\|' | Where-Object { $_ } | ForEach-Object { $_ + '\' })
Get-CimInstance Win32_Process -Filter "Name='pwsh.exe' OR Name='powershell.exe'" | Where-Object {
    $c = [string]$_.CommandLine
    $_.ProcessId -ne $PID -and $c -like '* -File *' -and
    ($c -like '*unified-overlay.ps1*' -or @($dirs | Where-Object { $c.IndexOf($_, [StringComparison]::OrdinalIgnoreCase) -ge 0 }).Count)
} | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }"#;
    let list = dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join("|");
    let _ = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("JAYOS_OLD_DIRS", list)
        .creation_flags(0x0800_0000)
        .status();
}

fn remove_dir(env: &Env, dir: &Path) -> Result<(), String> {
    if !env.live {
        return std::fs::remove_dir_all(dir).map_err(|e| e.to_string());
    }
    for wait in [0, 400, 1200] {
        std::thread::sleep(std::time::Duration::from_millis(wait));
        crate::recycle::recycle(&[dir.to_path_buf()]);
        if !dir.exists() {
            return Ok(());
        }
    }
    Err(setup::short(dir))
}

pub fn plant(env: &Env) {
    assert!(!env.live);
    let dir = &env.old.dirs[0];
    let _ = std::fs::create_dir_all(dir.join("hooks"));
    let _ = std::fs::write(dir.join(MARKER), "# old");
    let _ = std::fs::write(&env.old.links[0], "lnk");
    let _ = setup::set_sz(&env.old.key, "DisplayVersion", "0.0.4 Beta");
    let _ = setup::set_sz(&env.old.key, "InstallLocation", &dir.display().to_string());
    let cmd = format!("C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe -NoProfile -File \"{}/hooks/ClaudeHook.ps1\"", dir.display().to_string().replace('\\', "/"));
    let doc = serde_json::json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": cmd}, {"type": "command", "command": "mine.exe"}]}]}});
    if let Some(d) = env.hooks.claude_settings.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&env.hooks.claude_settings, doc.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::{Mark, Sandbox};

    fn remove(env: &Env, old: &Old) {
        for step in STEPS {
            let line = step(env, old).unwrap();
            assert_eq!(line.mark, Mark::Ok, "{line:?}");
        }
        assert!(!old.dirs[0].exists());
    }

    #[test]
    fn removes_everything_of_the_old_version_and_nothing_else() {
        let Sandbox { env, .. } = &Sandbox::new("old-all");
        assert_eq!(find(env), None);
        plant(env);
        let old = find(env).unwrap();
        assert_eq!((old.version.as_str(), old.dirs.len()), ("0.0.4 Beta", 1), "registered and usual folder are one");
        remove(env, &old);
        assert_eq!(find(env), None);
        let left = std::fs::read_to_string(&env.hooks.claude_settings).unwrap();
        assert!(left.contains("mine.exe") && !left.contains("ClaudeHook"), "{left}");
    }

    #[test]
    #[ignore]
    fn closes_the_running_app_and_recycles_its_folder() {
        let mut s = Sandbox::new("old-live");
        plant(&s.env);
        s.env.live = true;
        let old = find(&s.env).unwrap();
        let script = old.dirs[0].join(MARKER);
        std::fs::write(&script, "Start-Sleep 60").unwrap();
        let start = |file: &Path| std::process::Command::new("powershell.exe").args(["-NoProfile", "-File"]).arg(file).current_dir(file.parent().unwrap()).spawn().unwrap();
        let (mut app, mut bystander) = (start(&script), start(&s.file("other.ps1", "Start-Sleep 60")));
        std::thread::sleep(std::time::Duration::from_secs(2));
        remove(&s.env, &old);
        assert!(app.try_wait().unwrap().is_some(), "closed");
        assert!(bystander.try_wait().unwrap().is_none(), "another script goes on");
        let _ = bystander.kill();
        let _ = bystander.wait();
    }

    #[test]
    fn unreadable_agent_settings_stop_it_before_the_files() {
        let Sandbox { env, .. } = &Sandbox::new("old-bad");
        plant(env);
        std::fs::write(&env.hooks.claude_settings, "{ broken").unwrap();
        let old = find(env).unwrap();
        assert_eq!(STEPS[1](env, &old).unwrap().mark, Mark::Fail);
        assert!(old.dirs[0].exists());
        assert_eq!(std::fs::read_to_string(&env.hooks.claude_settings).unwrap(), "{ broken");
    }

    #[test]
    fn a_source_checkout_or_a_foreign_folder_is_never_removed() {
        let s = Sandbox::new("old-git");
        s.dir("repo/.git");
        s.file("repo/unified-overlay.ps1", "");
        setup::set_sz(&s.env.old.key, "InstallLocation", &s.root.join("repo").display().to_string()).unwrap();
        assert_eq!(find(&s.env).unwrap().dirs, Vec::<PathBuf>::new());
        assert!(!is_install(Path::new(r"C:\")));
        assert!(!is_install(&s.root));
    }
}
