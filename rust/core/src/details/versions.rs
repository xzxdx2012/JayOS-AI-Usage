use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::files::read_json;
use crate::model::ProviderId;
use crate::providers::util::{Saved, modified, run_hidden, text, which};

const MAX_AGE_SECS: i64 = 24 * 3600;
const CURSOR_AGE_SECS: i64 = 3600;
const UNKNOWN_AGE_SECS: i64 = 600;

type Stamp = Option<(String, i64)>;

#[derive(Clone, Default, Serialize, Deserialize)]
struct Entry {
    v: Option<String>,
    at: i64,
    #[serde(default)]
    exe: Stamp,
}

impl Entry {
    fn fresh(&self, exe: &Stamp, id: ProviderId, now: i64) -> bool {
        let max_age = match (&self.v, id) {
            (None, _) => UNKNOWN_AGE_SECS,
            (_, ProviderId::Cursor) => CURSOR_AGE_SECS,
            _ => MAX_AGE_SECS,
        };
        self.exe == *exe && (0..max_age).contains(&(now - self.at))
    }
}

fn stamp(exe: &Path) -> (String, i64) {
    (exe.to_string_lossy().into_owned(), exe.metadata().map_or(0, |m| modified(&m) as i64))
}

fn parse_version(raw: &str) -> Option<String> {
    let line = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
    line.split(|c: char| !c.is_ascii_digit() && c != '.')
        .flat_map(|t| t.split(".."))
        .map(|t| t.trim_matches('.'))
        .find(|t| t.matches('.').count() >= 2)
        .map(|t| t.split('.').take(4).collect::<Vec<_>>().join("."))
        .or_else(|| Some(line.chars().take(28).collect()))
}

fn run_version(exe: &Path) -> Option<String> {
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--version").stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let (_, output, _) = run_hidden(&mut cmd, Duration::from_secs(10))?;
    parse_version(&output())
}

fn cursor_version() -> Option<String> {
    let installs = [("LOCALAPPDATA", r"Programs\cursor"), ("ProgramFiles", "cursor"), ("ProgramFiles(x86)", "cursor")];
    let mut roots: Vec<PathBuf> = installs.iter().filter_map(|(var, dir)| Some(PathBuf::from(std::env::var_os(var)?).join(dir))).collect();
    if let Some(cli) = which("cursor") {
        roots.extend(cli.ancestors().skip(1).take(6).map(Path::to_path_buf));
    }
    roots.iter().find_map(|r| {
        let package: serde_json::Value = read_json(&r.join(r"resources\app\package.json"))?;
        text(&package, "/version").map(String::from)
    })
}

pub fn version(id: ProviderId) -> Option<String> {
    static VERSIONS: Saved<HashMap<String, Entry>> = Saved::new("versions.json");
    if matches!(id, ProviderId::DeepSeek | ProviderId::Antigravity) {
        return None;
    }
    let key = format!("{id:?}").to_ascii_lowercase();
    let at = chrono::Utc::now().timestamp();
    let cli = matches!(id, ProviderId::Claude | ProviderId::Codex | ProviderId::Grok).then(|| which(&key)).flatten();
    let exe = cli.as_deref().map(stamp);
    VERSIONS.with(|known| {
        if let Some(e) = known.get(&key).filter(|e| e.fresh(&exe, id, at)) {
            return (false, e.v.clone());
        }
        let v = if id == ProviderId::Cursor { cursor_version() } else { cli.as_deref().and_then(run_version) };
        known.insert(key, Entry { v: v.clone(), at, exe });
        (true, v)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cached_version_expires_with_its_cli() {
        let exe: Stamp = Some(("claude.exe".into(), 100));
        let known = Entry { v: Some("2.1.0".into()), at: 1000, exe: exe.clone() };
        assert!(known.fresh(&exe, ProviderId::Claude, 1000 + MAX_AGE_SECS - 1));
        assert!(!known.fresh(&exe, ProviderId::Claude, 1000 + MAX_AGE_SECS));
        assert!(!known.fresh(&Some(("claude.exe".into(), 101)), ProviderId::Claude, 1001), "updated");
        assert!(!known.fresh(&None, ProviderId::Claude, 1001), "removed");
        let unknown = Entry { v: None, at: 1000, exe: None };
        assert!(unknown.fresh(&None, ProviderId::Codex, 1599) && !unknown.fresh(&None, ProviderId::Codex, 1600));
        let cursor = Entry { v: Some("3.0.0".into()), at: 1000, exe: None };
        assert!(cursor.fresh(&None, ProviderId::Cursor, 4599) && !cursor.fresh(&None, ProviderId::Cursor, 4600));
        let old: Entry = serde_json::from_str(r#"{"v":"1.0.0","at":5}"#).unwrap();
        assert!(old.exe.is_none() && !old.fresh(&exe, ProviderId::Claude, 6));
    }

    #[test]
    fn version_lines() {
        assert_eq!(parse_version("2.1.0 (Claude Code)\n").as_deref(), Some("2.1.0"));
        assert_eq!(parse_version("\n codex-cli 0.169.0\n").as_deref(), Some("0.169.0"));
        assert_eq!(parse_version("grok 1.2.3.4").as_deref(), Some("1.2.3.4"));
        assert_eq!(parse_version("v10 build").as_deref(), Some("v10 build"));
        assert_eq!(parse_version("   "), None);
    }
}
