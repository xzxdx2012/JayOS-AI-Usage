use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{DateTime, TimeZone, Utc};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS, RRF_RT_REG_DWORD, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::HSTRING;

use crate::files::{read_json, write_atomic};
use crate::model::ProviderStatus;

pub fn text<'a>(v: &'a Value, path: &str) -> Option<&'a str> {
    v.pointer(path)?.as_str().map(str::trim).filter(|s| !s.is_empty())
}

pub fn first_text<'a>(v: &'a Value, paths: &[&str]) -> Option<&'a str> {
    paths.iter().find_map(|p| text(v, p))
}

pub fn num(v: &Value, path: &str) -> Option<f64> {
    match v.pointer(path)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

pub fn first_num(v: &Value, paths: &[&str]) -> Option<f64> {
    paths.iter().find_map(|p| num(v, p))
}

pub fn count(v: &Value, path: &str) -> u64 {
    num(v, path).unwrap_or(0.0).max(0.0) as u64
}

pub fn flag(v: &Value, path: &str) -> bool {
    v.pointer(path).and_then(Value::as_bool) == Some(true)
}

pub fn items<'a>(v: &'a Value, path: &str) -> impl Iterator<Item = &'a Value> {
    v.pointer(path).and_then(Value::as_array).into_iter().flatten()
}

pub fn time(v: &Value, path: &str) -> Option<DateTime<Utc>> {
    if let Some(t) = text(v, path).and_then(|s| DateTime::parse_from_rfc3339(s).ok()) {
        return Some(t.with_timezone(&Utc));
    }
    let x = num(v, path).filter(|x| *x > 0.0)?;
    let secs = if x > 1e12 { x / 1000.0 } else { x };
    Utc.timestamp_opt(secs as i64, 0).single()
}

pub struct Saved<T> {
    file: &'static str,
    value: Mutex<Option<T>>,
}

impl<T: Default + Serialize + DeserializeOwned> Saved<T> {
    pub const fn new(file: &'static str) -> Self {
        Self { file, value: Mutex::new(None) }
    }

    fn path(&self) -> PathBuf {
        crate::paths::app_data().join(self.file)
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> (bool, R)) -> R {
        let mut value = crate::lock(&self.value);
        let v = value.get_or_insert_with(|| read_json(&self.path()).unwrap_or_default());
        let (changed, result) = f(v);
        if changed && let Ok(b) = serde_json::to_vec(v) {
            let _ = write_atomic(&self.path(), &b);
        }
        result
    }

    pub fn glance<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        match self.value.try_lock().as_deref_mut() {
            Ok(Some(v)) => f(v),
            _ => f(&mut read_json(&self.path()).unwrap_or_default()),
        }
    }
}

pub fn modified(m: &std::fs::Metadata) -> u64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

pub fn hash_of(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

pub fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

pub fn walk_files(dir: &Path, depth: u32, wanted: &dyn Fn(&Path) -> bool, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() && depth > 0 => walk_files(&p, depth - 1, wanted, out),
            Ok(t) if t.is_file() && wanted(&p) => out.push(p),
            _ => {}
        }
    }
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> Later {
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(mut pipe) = pipe {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            let _ = tx.send(String::from_utf8_lossy(&bytes).into_owned());
        });
    }
    Box::new(move || rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default())
}

type Later = Box<dyn FnOnce() -> String>;

pub fn run_hidden(cmd: &mut Command, timeout: Duration) -> Option<(std::io::Result<Option<ExitStatus>>, Later, Later)> {
    cmd.stdin(Stdio::null());
    std::os::windows::process::CommandExt::creation_flags(cmd, 0x0800_0000);
    let mut child = cmd.spawn().ok()?;
    let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(50)),
            s => break s,
        }
    };
    if !matches!(status, Ok(Some(_))) {
        kill_tree(child.id());
        let _ = child.kill();
        let _ = child.wait();
    }
    Some((status, out, err))
}

fn kill_tree(pid: u32) {
    let mut cmd = Command::new("taskkill");
    cmd.args(["/T", "/F", "/PID", &pid.to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    let _ = cmd.status();
}

fn registry_value(root: HKEY, key: &str, name: &str, kind: REG_ROUTINE_FLAGS, buf: &mut [u16]) -> bool {
    let mut size = size_of_val(buf) as u32;
    unsafe { RegGetValueW(root, &HSTRING::from(key), &HSTRING::from(name), kind, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) }.is_ok()
}

pub fn registry_string(root: HKEY, key: &str, name: &str) -> Option<String> {
    let mut buf = vec![0u16; 16 * 1024];
    registry_value(root, key, name, RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, &mut buf).then(|| crate::from_wide(&buf))
}

pub fn registry_dword(root: HKEY, key: &str, name: &str) -> Option<u32> {
    let mut buf = [0u16; 2];
    registry_value(root, key, name, RRF_RT_REG_DWORD, &mut buf).then(|| u32::from(buf[0]) | u32::from(buf[1]) << 16)
}

pub fn tool_dirs() -> Vec<PathBuf> {
    let machine = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
    let paths = [
        std::env::var_os("PATH"),
        registry_string(HKEY_CURRENT_USER, "Environment", "Path").map(Into::into),
        registry_string(HKEY_LOCAL_MACHINE, machine, "Path").map(Into::into),
    ];
    let mut dirs: Vec<PathBuf> = paths.iter().flatten().flat_map(std::env::split_paths).collect();
    dirs.extend([r".local\bin", r".grok\bin"].map(|d| crate::paths::home().join(d)));
    dirs.extend(std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("npm")));
    dirs.extend(std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join(r"agy\bin")));
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| !d.as_os_str().is_empty() && seen.insert(d.to_string_lossy().to_lowercase()));
    dirs
}

pub fn which(name: &str) -> Option<PathBuf> {
    let files = [".exe", ".cmd", ".bat", ""].map(|ext| format!("{name}{ext}"));
    tool_dirs().iter().flat_map(|dir| files.iter().map(|f| dir.join(f))).find(|p| p.is_file())
}

pub fn jwt_payload(token: &str) -> Option<Value> {
    use base64::Engine;
    let part = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(part.trim_end_matches('=')).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn signed_out(installed: bool) -> ProviderStatus {
    if installed { ProviderStatus::SignedOut } else { ProviderStatus::NotInstalled }
}

pub fn refusal(r: &super::http::Reply) -> ProviderStatus {
    match r.status {
        401 => ProviderStatus::SignedOut,
        403 if r.json.is_object() && !r.json.to_string().contains("unsupported_country") => ProviderStatus::SignedOut,
        429 => ProviderStatus::Error("rate limited".into()),
        status @ 500..=599 => ProviderStatus::Error(format!("server error {status}")),
        status => ProviderStatus::Error(format!("HTTP {status}")),
    }
}

pub fn fetch_json(url: &str, token: &str, headers: &[(&str, &str)]) -> Result<Value, ProviderStatus> {
    let r = super::http::signed_get(url, token, headers).map_err(ProviderStatus::Error)?;
    if r.ok() { Ok(r.json) } else { Err(refusal(&r)) }
}

pub fn unrecognised() -> ProviderStatus {
    ProviderStatus::Error("unrecognised response".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn times() {
        for t in [json!("2026-12-20T10:00:00Z"), json!(1797760800), json!(1797760800000_i64), json!("1797760800")] {
            assert_eq!(time(&t, "").unwrap().timestamp(), 1797760800);
        }
        assert!(time(&json!(null), "").is_none());
    }

    #[test]
    fn a_blocked_region_or_a_web_check_is_not_a_missing_sign_in() {
        let status = |status, json| refusal(&crate::providers::http::Reply { status, json, retry_after: None });
        assert_eq!(status(403, json!({"error": {"type": "permission_error"}})), ProviderStatus::SignedOut);
        assert_eq!(status(403, json!({"error": {"code": "unsupported_country_region_territory"}})), ProviderStatus::Error("HTTP 403".into()));
        assert_eq!(status(403, Value::Null), ProviderStatus::Error("HTTP 403".into()));
        assert_eq!(status(502, Value::Null), ProviderStatus::Error("server error 502".into()));
    }
}
