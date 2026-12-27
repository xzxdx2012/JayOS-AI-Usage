use std::io;
use std::path::{Path, PathBuf};

use jayos_core::files::{beside, strip_bom, write_atomic};
use jayos_core::model::AgentKind;
use serde_json::{Value, json};

use crate::dsh;
use crate::text::{list, s};

pub const PERMISSION_TIMEOUT_SECS: u64 = 1800;
const STOP_TIMEOUT_SECS: u64 = 120;
const CODEX_STOP_TIMEOUT_SECS: u64 = 720;
pub const CLAUDE_LISTEN_TIMEOUT_SECS: u64 = 14 * 86400;
const NOTICE_TIMEOUT_SECS: u64 = 10;
const ANTIGRAVITY_HOOK_NAME: &str = "jayos-ai-usage";
const CODEX_STATUS_MESSAGE: &str = "Waiting for your answer in the JayOS notch";
const CLAUDE_ACTIVITY_EVENTS: [&str; 8] =
    ["SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "PostToolUseFailure", "SubagentStart", "SubagentStop", "SessionEnd"];

#[derive(Clone, Debug)]
pub struct HookFiles {
    pub claude_settings: PathBuf,
    pub codex_hooks: PathBuf,
    pub antigravity_hooks: PathBuf,
    pub dsh_patch: PathBuf,
}

impl HookFiles {
    pub fn for_user() -> Self {
        Self {
            claude_settings: jayos_core::paths::claude_dir().join("settings.json"),
            codex_hooks: jayos_core::paths::codex_dir().join("hooks.json"),
            antigravity_hooks: jayos_core::paths::gemini_dir().join("config").join("hooks.json"),
            dsh_patch: jayos_core::paths::dsh_dir().join("cordis.patch.yml"),
        }
    }

    fn path(&self, agent: AgentKind) -> &Path {
        match agent {
            AgentKind::Claude | AgentKind::Other => &self.claude_settings,
            AgentKind::Codex => &self.codex_hooks,
            AgentKind::Antigravity => &self.antigravity_hooks,
            AgentKind::DeepSeek => &self.dsh_patch,
        }
    }

    pub fn dsh_plugin(&self) -> PathBuf {
        self.dsh_file(&dsh::USAGE)
    }

    pub(crate) fn dsh_file(&self, p: &dsh::Plugin) -> PathBuf {
        if p.beside.is_empty() { self.dsh_patch.with_file_name(format!("{}.mjs", p.id)) } else { self.dsh_patch.with_file_name(p.id).join("index.mjs") }
    }

    fn dsh_texts(&self, p: &dsh::Plugin, exe: &Path) -> Vec<(PathBuf, String)> {
        let main = self.dsh_file(p);
        let mut all = vec![(main.clone(), dsh::plugin_text(p, &exe.to_string_lossy()))];
        all.extend(p.beside.iter().map(|(name, text)| (main.with_file_name(name), text.replace("\r\n", "\n"))));
        all
    }

    pub fn agent_present(&self, agent: AgentKind) -> bool {
        let depth = if agent == AgentKind::Antigravity { 2 } else { 1 };
        agent != AgentKind::Other && self.path(agent).ancestors().nth(depth).is_some_and(Path::exists)
    }
}

pub const MANAGED: [AgentKind; 4] = [AgentKind::Claude, AgentKind::Codex, AgentKind::DeepSeek, AgentKind::Antigravity];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    AgentMissing,
    NotInstalled,
    Installed,
    Outdated,
}

fn powershell_command(exe: &Path) -> String {
    format!("& '{}' hook codex", exe.to_string_lossy().replace('\'', "''"))
}

fn cmd_command(exe: &Path) -> String {
    let needs_quotes = |s: &str| s.chars().any(|c| c.is_whitespace() || "&()[]{}^=;!'+,`~%<>|\"".contains(c));
    let full = exe.to_string_lossy().into_owned();
    if !needs_quotes(&full) {
        return format!("{full} hook antigravity");
    }
    match short_path(exe).filter(|s| !needs_quotes(s)) {
        Some(short) => format!("{short} hook antigravity"),
        None => format!("\"{full}\" hook antigravity"),
    }
}

pub(crate) fn short_path(path: &Path) -> Option<String> {
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;
    let wide = jayos_core::wide(&path.as_os_str().to_string_lossy());
    let mut buf = vec![0u16; 1024];
    let n = unsafe { GetShortPathNameW(windows::core::PCWSTR(wide.as_ptr()), Some(&mut buf)) } as usize;
    (n > 0 && n < buf.len()).then(|| String::from_utf16_lossy(&buf[..n]))
}

fn wanted(agent: AgentKind, exe: &Path) -> Vec<(&'static str, Option<&'static str>, Value)> {
    let path = exe.to_string_lossy();
    if agent == AgentKind::Codex {
        let cmd = powershell_command(exe);
        let run = |timeout: u64| json!({ "type": "command", "command": cmd, "commandWindows": cmd, "timeout": timeout });
        let mut ask = run(PERMISSION_TIMEOUT_SECS);
        ask["statusMessage"] = CODEX_STATUS_MESSAGE.into();
        return vec![
            ("PermissionRequest", None, ask),
            ("Stop", None, run(CODEX_STOP_TIMEOUT_SECS)),
            ("SessionStart", None, run(NOTICE_TIMEOUT_SECS)),
            ("UserPromptSubmit", None, run(NOTICE_TIMEOUT_SECS)),
        ];
    }
    let run = |timeout: u64| json!({ "type": "command", "command": path, "args": ["hook", "claude"], "timeout": timeout });
    let listener = json!({ "type": "command", "command": path, "args": ["hook", "claude-mail"], "asyncRewake": true, "timeout": CLAUDE_LISTEN_TIMEOUT_SECS });
    let mut notice = run(NOTICE_TIMEOUT_SECS);
    notice["async"] = true.into();
    let mut all = vec![
        ("PermissionRequest", Some("*"), run(PERMISSION_TIMEOUT_SECS)),
        ("Stop", None, run(STOP_TIMEOUT_SECS)),
        ("Stop", None, listener),
        ("Notification", None, notice.clone()),
    ];
    all.extend(CLAUDE_ACTIVITY_EVENTS.map(|e| (e, e.contains("ToolUse").then_some("*"), notice.clone())));
    all
}

fn antigravity_entry(exe: &Path) -> Value {
    json!({ "Stop": [{ "type": "command", "command": cmd_command(exe), "timeout": NOTICE_TIMEOUT_SECS }] })
}

fn is_ours(agent: AgentKind, handler: &Value) -> bool {
    let cmd = s(handler, "command").replace('/', "\\").to_lowercase();
    match agent {
        AgentKind::Claude => Path::new(&cmd).file_name().is_some_and(|n| n == "jayos.exe") && handler["args"][0] == "hook",
        _ => cmd.contains("jayos.exe") && cmd.contains(" hook codex"),
    }
}

fn remove_handlers(root: &mut Value, ours: impl Fn(&Value) -> bool) -> usize {
    let mut removed = 0;
    let Some(events) = root.get_mut("hooks").and_then(Value::as_object_mut) else { return 0 };
    events.retain(|_, groups| {
        let Some(groups) = groups.as_array_mut() else { return true };
        let before = removed;
        groups.retain_mut(|g| {
            let Some(handlers) = g.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
            let all = handlers.len();
            handlers.retain(|h| !ours(h));
            removed += all - handlers.len();
            handlers.len() == all || !handlers.is_empty()
        });
        removed == before || !groups.is_empty()
    });
    removed
}

fn find_handlers(root: &Value, ours: impl Fn(&Value) -> bool) -> Vec<(&str, Option<&str>, &Value)> {
    let mut found = Vec::new();
    for (event, groups) in root["hooks"].as_object().into_iter().flatten() {
        for g in groups.as_array().into_iter().flatten() {
            found.extend(list(g, "hooks").filter(|h| ours(h)).map(|h| (event.as_str(), g["matcher"].as_str(), h)));
        }
    }
    found
}

fn invalid(message: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn read_text(path: &Path) -> io::Result<Option<String>> {
    match std::fs::read(path) {
        Ok(b) => String::from_utf8(strip_bom(&b).to_vec()).map(Some).map_err(invalid),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn load(path: &Path) -> io::Result<Value> {
    let text = read_text(path)?.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "{}".into());
    let v: Value = serde_json::from_str(&text).map_err(invalid)?;
    if v.is_object() { Ok(v) } else { Err(invalid("settings file is not a JSON object")) }
}

fn save(path: &Path, value: &Value) -> io::Result<()> {
    save_text(path, &format!("{value:#}\n"))
}

fn backup_path(path: &Path) -> PathBuf {
    beside(path, ".jayos-backup")
}

fn save_text(path: &Path, text: &str) -> io::Result<()> {
    let backup = backup_path(path);
    if path.exists() && !backup.exists() {
        std::fs::copy(path, &backup)?;
    }
    let real = if path.is_symlink() { std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()) } else { path.to_path_buf() };
    write_atomic(&real, text.as_bytes())
}

pub fn install(agent: AgentKind, files: &HookFiles, exe: &Path) -> io::Result<bool> {
    if !files.agent_present(agent) {
        return Ok(false);
    }
    if agent == AgentKind::DeepSeek {
        return install_dsh(files, exe);
    }
    let path = files.path(agent);
    let original = load(path)?;
    let mut doc = original.clone();
    if agent == AgentKind::Antigravity {
        doc[ANTIGRAVITY_HOOK_NAME] = antigravity_entry(exe);
    } else {
        remove_handlers(&mut doc, |h| is_ours(agent, h));
        if doc.get("hooks").is_none() {
            doc["hooks"] = json!({});
        }
        let events = doc["hooks"].as_object_mut().ok_or_else(|| invalid("\"hooks\" is not an object"))?;
        for (event, matcher, handler) in wanted(agent, exe) {
            let groups = events.entry(event).or_insert_with(|| json!([])).as_array_mut();
            groups.ok_or_else(|| invalid(format!("hooks.{event} is not an array")))?.push(match matcher {
                Some(m) => json!({ "matcher": m, "hooks": [handler] }),
                None => json!({ "hooks": [handler] }),
            });
        }
    }
    let changed = doc != original;
    if changed {
        save(path, &doc)?;
    }
    Ok(changed)
}

pub fn uninstall(agent: AgentKind, files: &HookFiles) -> io::Result<bool> {
    if agent == AgentKind::DeepSeek {
        return uninstall_dsh(files);
    }
    let path = files.path(agent);
    let mut doc = load(path)?;
    let changed = match agent {
        AgentKind::Antigravity => doc.as_object_mut().is_some_and(|d| d.shift_remove(ANTIGRAVITY_HOOK_NAME).is_some()),
        _ => remove_handlers(&mut doc, |h| is_ours(agent, h)) > 0,
    };
    if changed {
        save(path, &doc)?;
    }
    Ok(changed)
}

fn is_old(handler: &Value, dirs: &[PathBuf]) -> bool {
    let plain = |s: &str| s.replace('\\', "/").to_lowercase();
    ["command", "commandWindows"].iter().map(|k| plain(s(handler, k))).any(|c| {
        ["/aiusageoverlay", "/jayos ai usage"].iter().any(|d| c.contains(&format!("{d}/hooks/claudehook.ps1")))
            || dirs.iter().any(|d| c.contains(&format!("{}/hooks/claudehook.ps1", plain(&d.to_string_lossy()))))
    })
}

const OLD_HOOKS: [AgentKind; 2] = [AgentKind::Claude, AgentKind::Codex];

pub fn has_old_hooks(files: &HookFiles, dirs: &[PathBuf]) -> bool {
    OLD_HOOKS.iter().any(|a| load(files.path(*a)).is_ok_and(|doc| !find_handlers(&doc, |h| is_old(h, dirs)).is_empty()))
}

pub fn remove_old_hooks(files: &HookFiles, dirs: &[PathBuf]) -> io::Result<()> {
    for agent in OLD_HOOKS {
        let mut doc = load(files.path(agent))?;
        if remove_handlers(&mut doc, |h| is_old(h, dirs)) > 0 {
            save(files.path(agent), &doc)?;
        }
    }
    Ok(())
}

pub fn status(agent: AgentKind, files: &HookFiles, exe: &Path) -> Status {
    if !files.agent_present(agent) {
        return Status::AgentMissing;
    }
    if agent == AgentKind::DeepSeek {
        return status_dsh(files, exe);
    }
    let Ok(doc) = load(files.path(agent)) else { return Status::NotInstalled };
    let (missing, same) = if agent == AgentKind::Antigravity {
        (doc.get(ANTIGRAVITY_HOOK_NAME).is_none(), doc[ANTIGRAVITY_HOOK_NAME] == antigravity_entry(exe))
    } else {
        let ours = find_handlers(&doc, |h| is_ours(agent, h));
        let wanted = wanted(agent, exe);
        (ours.is_empty(), wanted.len() == ours.len() && wanted.iter().all(|(event, matcher, handler)| ours.contains(&(*event, *matcher, handler))))
    };
    match (missing, same) {
        (true, _) => Status::NotInstalled,
        (_, true) => Status::Installed,
        _ => Status::Outdated,
    }
}

fn install_dsh(files: &HookFiles, exe: &Path) -> io::Result<bool> {
    let old = read_text(&files.dsh_patch)?.unwrap_or_default();
    let mut patch = old.clone();
    let mut writes = Vec::new();
    for p in dsh::PLUGINS {
        let path = files.dsh_file(p);
        if read_text(&path)?.is_some_and(|c| !c.starts_with(p.marker)) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "a file of another app has the plugin's name"));
        }
        patch = dsh::registered(p, &patch, &path.to_string_lossy()).ok_or_else(|| invalid("cordis.patch.yml is not a list JayOS can add a row to"))?;
        for (path, text) in files.dsh_texts(p, exe) {
            if read_text(&path)?.as_ref() != Some(&text) {
                writes.push((path, text));
            }
        }
    }
    for (path, text) in &writes {
        write_atomic(path, text.as_bytes())?;
    }
    if patch != old {
        save_text(&files.dsh_patch, &patch)?;
    }
    Ok(patch != old || !writes.is_empty())
}

fn uninstall_dsh(files: &HookFiles) -> io::Result<bool> {
    let old = read_text(&files.dsh_patch)?.unwrap_or_default();
    let patch = dsh::PLUGINS.iter().fold(old.clone(), |text, p| dsh::unregistered(p, &text).unwrap_or(text));
    let mut changed = patch != old;
    if changed && patch.is_empty() {
        std::fs::remove_file(&files.dsh_patch)?;
    } else if changed {
        save_text(&files.dsh_patch, &patch)?;
    }
    for p in dsh::PLUGINS {
        let path = files.dsh_file(p);
        if read_text(&path)?.is_some_and(|t| t.starts_with(p.marker)) {
            match path.parent().filter(|_| !p.beside.is_empty()) {
                Some(folder) => std::fs::remove_dir_all(folder)?,
                None => std::fs::remove_file(&path)?,
            }
            changed = true;
        }
    }
    Ok(changed)
}

fn status_dsh(files: &HookFiles, exe: &Path) -> Status {
    let read = |path: &Path| read_text(path).ok().flatten();
    let patch = read(&files.dsh_patch).unwrap_or_default();
    let each = dsh::PLUGINS.map(|p| {
        let path = files.dsh_file(p);
        match (dsh::row_state(p, &patch, &path.to_string_lossy()), read(&path)) {
            (Status::NotInstalled, None) => Status::NotInstalled,
            (Status::Installed, _) if files.dsh_texts(p, exe).iter().all(|(path, text)| read(path).as_ref() == Some(text)) => Status::Installed,
            _ => Status::Outdated,
        }
    });
    if each.iter().all(|s| *s == each[0]) { each[0] } else { Status::Outdated }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mailbox::tests::tmp;
    use AgentKind::*;

    struct Fixture {
        dir: jayos_core::files::Temp,
        files: HookFiles,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let dir = tmp(&format!("hooks-{name}"));
            for d in [".claude", ".codex", ".gemini/config", ".dsh"] {
                std::fs::create_dir_all(dir.join(d)).unwrap();
            }
            let files = HookFiles {
                claude_settings: dir.join(".claude/settings.json"),
                codex_hooks: dir.join(".codex/hooks.json"),
                antigravity_hooks: dir.join(".gemini/config/hooks.json"),
                dsh_patch: dir.join(".dsh/cordis.patch.yml"),
            };
            Self { dir, files }
        }
        fn read(&self, agent: AgentKind) -> Value {
            serde_json::from_slice(&std::fs::read(self.files.path(agent)).unwrap()).unwrap()
        }
        fn status(&self, agent: AgentKind, exe: &Path) -> Status {
            status(agent, &self.files, exe)
        }
        fn install(&self, agent: AgentKind, exe: &Path) -> bool {
            install(agent, &self.files, exe).unwrap()
        }
        fn uninstall(&self, agent: AgentKind) -> bool {
            uninstall(agent, &self.files).unwrap()
        }
        fn write(&self, agent: AgentKind, v: &Value) {
            std::fs::write(self.files.path(agent), serde_json::to_vec_pretty(v).unwrap()).unwrap();
        }
    }

    fn text(path: impl AsRef<Path>) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    fn exe() -> PathBuf {
        PathBuf::from(r"C:\Users\Jay O'Neil\AppData\Local\JayOS\jayos.exe")
    }

    #[test]
    fn powershell_quoting() {
        assert_eq!(
            powershell_command(Path::new(r"C:\Users\Jay O'Neil\jayos.exe")),
            r"& 'C:\Users\Jay O''Neil\jayos.exe' hook codex"
        );
    }

    #[test]
    fn cmd_quoting() {
        assert_eq!(cmd_command(Path::new(r"C:\Users\jay\AppData\Local\JayOS\jayos.exe")), r"C:\Users\jay\AppData\Local\JayOS\jayos.exe hook antigravity");
        assert_eq!(cmd_command(Path::new(r"C:\No Such Dir\jayos.exe")), "\"C:\\No Such Dir\\jayos.exe\" hook antigravity");
    }

    #[test]
    fn claude_install_keeps_foreign_hooks_and_is_idempotent() {
        let f = Fixture::new("claude");
        let foreign = json!({
            "model": "opus",
            "hooks": {
                "Stop": [ { "hooks": [ { "type": "command", "command": "node my-stop.js" } ] } ],
                "SessionStart": [ { "hooks": [ { "type": "command", "command": "echo hi" } ] } ]
            },
            "zzz": 1
        });
        f.write(Claude, &foreign);
        assert_eq!(f.status(Claude, &exe()), Status::NotInstalled);

        assert!(f.install(Claude, &exe()));
        let doc = f.read(Claude);
        assert_eq!(doc["model"], "opus");
        assert_eq!(doc["hooks"]["SessionStart"][0]["hooks"][0]["command"], "echo hi");
        assert_eq!(doc["hooks"]["SessionStart"].as_array().unwrap().len(), 2, "foreign SessionStart kept + ours");
        assert!(!doc["hooks"]["SessionStart"].to_string().contains("claude-mail"), "a listener there holds up the start of the session");
        assert!(doc["hooks"]["Stop"][2]["hooks"][0]["timeout"].as_u64().unwrap() < i32::MAX as u64 / 1000, "fits a timer in milliseconds");
        let stops = doc["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stops.len(), 3, "foreign Stop kept + ours");
        assert_eq!(stops[1]["hooks"][0]["args"], json!(["hook", "claude"]));
        assert_eq!(stops[1]["hooks"][0]["command"], exe().to_string_lossy().as_ref());
        assert!(stops[1]["hooks"][0].get("shell").is_none(), "exec form, no shell");
        assert_eq!(doc["hooks"]["PermissionRequest"][0]["matcher"], "*");
        assert_eq!(doc["hooks"]["Notification"][0]["hooks"][0]["async"], true);
        for e in CLAUDE_ACTIVITY_EVENTS {
            let last = doc["hooks"][e].as_array().unwrap().last().unwrap();
            assert_eq!(last["hooks"][0]["async"], true, "{e} runs in the background");
        }
        assert_eq!(doc["hooks"]["PreToolUse"][0]["matcher"], "*");
        assert!(doc["hooks"]["SessionEnd"][0].get("matcher").is_none());
        let keys: Vec<&String> = doc.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["model", "hooks", "zzz"]);
        assert!(backup_path(&f.files.claude_settings).exists());
        assert_eq!(f.status(Claude, &exe()), Status::Installed);

        assert!(!f.install(Claude, &exe()));

        let other = PathBuf::from(r"D:\JayOS\jayos.exe");
        assert_eq!(f.status(Claude, &other), Status::Outdated);
        f.install(Claude, &other);
        let doc = f.read(Claude);
        assert_eq!(doc["hooks"]["Stop"].as_array().unwrap().len(), 3);
        assert_eq!(f.status(Claude, &other), Status::Installed);

        assert!(f.uninstall(Claude));
        let doc = f.read(Claude);
        assert_eq!(doc["hooks"], foreign["hooks"]);
        assert_eq!(f.status(Claude, &exe()), Status::NotInstalled);
    }

    #[test]
    fn a_linked_settings_file_stays_a_link() {
        let f = Fixture::new("link");
        let real = f.dir.join("dotfiles-settings.json");
        std::fs::write(&real, "{}").unwrap();
        if std::os::windows::fs::symlink_file(&real, &f.files.claude_settings).is_err() {
            return;
        }
        f.install(Claude, &exe());
        assert!(f.files.claude_settings.is_symlink());
        assert!(text(&real).contains("claude-mail"));
        assert_eq!(f.status(Claude, &exe()), Status::Installed);
    }

    #[test]
    fn codex_install_keeps_foreign_hooks_and_drops_emptied_events() {
        let f = Fixture::new("codex");
        let foreign = json!({ "hooks": { "Stop": [ { "hooks": [ { "type": "command", "command": "notify.exe" } ] } ] } });
        f.write(Codex, &foreign);
        assert_eq!(f.status(Codex, &exe()), Status::NotInstalled);

        assert!(f.install(Codex, &exe()));
        assert_eq!(f.status(Codex, &exe()), Status::Installed);
        let doc = f.read(Codex);
        let pr = &doc["hooks"]["PermissionRequest"];
        assert_eq!(pr[0]["hooks"][0]["command"], r"& 'C:\Users\Jay O''Neil\AppData\Local\JayOS\jayos.exe' hook codex");
        assert_eq!(pr[0]["hooks"][0]["statusMessage"], CODEX_STATUS_MESSAGE);

        assert!(f.uninstall(Codex));
        assert_eq!(f.read(Codex), foreign, "only ours go, with the events they leave empty");
    }

    #[test]
    fn antigravity_round_trip() {
        let f = Fixture::new("agy");
        f.write(Antigravity, &json!({ "my-linter": { "PostToolUse": [ { "matcher": "run_command", "hooks": [ { "command": "lint" } ] } ] } }));
        let o = PathBuf::from(r"C:\JayOS\jayos.exe");
        f.install(Antigravity, &o);
        let doc = f.read(Antigravity);
        assert_eq!(doc["my-linter"]["PostToolUse"][0]["hooks"][0]["command"], "lint");
        assert_eq!(doc[ANTIGRAVITY_HOOK_NAME]["Stop"][0]["command"], r"C:\JayOS\jayos.exe hook antigravity");
        assert_eq!(f.status(Antigravity, &o), Status::Installed);
        assert_eq!(f.status(Antigravity, &exe()), Status::Outdated);
        assert!(f.uninstall(Antigravity));
        assert!(f.read(Antigravity).get(ANTIGRAVITY_HOOK_NAME).is_none());
        assert!(f.read(Antigravity).get("my-linter").is_some());
    }

    #[test]
    fn entries_of_the_previous_version_are_outdated_not_broken() {
        let f = Fixture::new("claude-v1");
        let mut old = json!({ "hooks": {} });
        for (event, _, handler) in wanted(Claude, &exe()).into_iter().filter(|(e, _, h)| !CLAUDE_ACTIVITY_EVENTS.contains(e) && h["asyncRewake"].is_null()) {
            old["hooks"][event] = json!([{ "hooks": [handler] }]);
        }
        f.write(Claude, &old);
        assert_eq!(f.status(Claude, &exe()), Status::Outdated);
        f.install(Claude, &exe());
        assert_eq!(f.status(Claude, &exe()), Status::Installed);
        assert_eq!(f.read(Claude)["hooks"]["Stop"].as_array().unwrap().len(), 2, "replaced, not doubled");
    }

    #[test]
    fn dsh_plugin_round_trip_in_a_temp_home() {
        let f = Fixture::new("dsh");
        let o = PathBuf::from(r"C:\JayOS\bin\jayos.exe");
        assert_eq!(f.status(DeepSeek, &o), Status::NotInstalled);
        std::fs::write(&f.files.dsh_patch, "# my layer\n- remove:\n    - id: telemetry\n").unwrap();
        assert!(f.install(DeepSeek, &o));
        let plugin = text(f.files.dsh_plugin());
        assert!(plugin.starts_with(dsh::USAGE.marker) && plugin.contains(r#""C:\\JayOS\\bin\\jayos.exe""#));
        let patch = text(&f.files.dsh_patch);
        assert!(patch.starts_with("# my layer\n- remove:\n    - id: telemetry\n\n# JayOS"));
        assert!(patch.contains(&format!("name: '{}'", f.files.dsh_plugin().display())));
        assert!(backup_path(&f.files.dsh_patch).exists());
        assert!(text(f.files.dsh_file(&dsh::MAILBOX)).starts_with(dsh::MAILBOX.marker));
        let opener = f.files.dsh_file(&dsh::OPEN);
        assert!(opener.ends_with("jayos-open/index.mjs") && text(&opener).starts_with(dsh::OPEN.marker));
        assert!(patch.contains(&format!("name: '{}'", opener.display())));
        dsh::show(&f.files, "session-1");
        let asked: Value = serde_json::from_str(&text(opener.with_file_name("request.json"))).unwrap();
        assert!(asked["session"] == "session-1" && asked["at"].is_i64());
        assert_eq!(f.status(DeepSeek, &o), Status::Installed);
        assert!(!f.install(DeepSeek, &o), "idempotent");
        std::fs::write(opener.with_file_name("client.js"), "old").unwrap();
        assert_eq!(f.status(DeepSeek, &o), Status::Outdated);
        assert!(f.install(DeepSeek, &o));

        let moved = PathBuf::from(r"D:\JayOS\jayos.exe");
        assert_eq!(f.status(DeepSeek, &moved), Status::Outdated);
        f.install(DeepSeek, &moved);
        assert_eq!(f.status(DeepSeek, &moved), Status::Installed);
        assert_eq!(text(&f.files.dsh_patch).matches(dsh::USAGE.patch_marker).count(), 1);

        let before = text(f.files.dsh_plugin());
        std::fs::remove_file(f.files.dsh_file(&dsh::MAILBOX)).unwrap();
        let old = dsh::unregistered(&dsh::MAILBOX, &text(&f.files.dsh_patch)).unwrap();
        std::fs::write(&f.files.dsh_patch, &old).unwrap();
        assert_eq!(f.status(DeepSeek, &moved), Status::Outdated);
        f.install(DeepSeek, &moved);
        assert_eq!(f.status(DeepSeek, &moved), Status::Installed);
        assert_eq!(text(f.files.dsh_plugin()), before);
        assert!(text(&f.files.dsh_patch).starts_with(&old));

        assert!(f.uninstall(DeepSeek));
        assert!(!f.files.dsh_plugin().exists() && !f.files.dsh_file(&dsh::MAILBOX).exists() && !opener.parent().unwrap().exists());
        dsh::show(&f.files, "session-1");
        assert!(!opener.parent().unwrap().exists(), "nothing is left behind once it is off");
        assert!(!backup_path(&f.files.dsh_plugin()).exists(), "only the user's own file is backed up");
        assert_eq!(text(&f.files.dsh_patch), "# my layer\n- remove:\n    - id: telemetry\n");
        assert_eq!(f.status(DeepSeek, &o), Status::NotInstalled);
        assert!(!f.uninstall(DeepSeek));

        std::fs::write(f.files.dsh_plugin(), "export const name = 'x'
").unwrap();
        assert!(install(DeepSeek, &f.files, &o).is_err());
        assert!(!f.uninstall(DeepSeek));
        std::fs::remove_dir_all(f.dir.join(".dsh")).unwrap();
        assert_eq!(f.status(DeepSeek, &o), Status::AgentMissing);
        assert!(!f.install(DeepSeek, &o));
        assert!(!f.files.dsh_patch.exists());
        assert_eq!(f.status(Other, &o), Status::AgentMissing);
    }

    #[test]
    fn missing_agent_and_bad_json() {
        let f = Fixture::new("missing");
        std::fs::remove_dir_all(f.dir.join(".codex")).unwrap();
        assert_eq!(f.status(Codex, &exe()), Status::AgentMissing);
        assert!(!f.install(Codex, &exe()));
        assert!(!f.files.codex_hooks.exists());

        std::fs::write(&f.files.claude_settings, b"{ not json").unwrap();
        assert!(install(Claude, &f.files, &exe()).is_err());
        assert_eq!(std::fs::read(&f.files.claude_settings).unwrap(), b"{ not json", "unparsable file left alone");

        assert!(f.install(Antigravity, &exe()) && f.files.antigravity_hooks.exists());
    }
}
