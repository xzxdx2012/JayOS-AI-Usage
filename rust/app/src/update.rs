use std::path::Path;

use serde_json::Value;

const REPO: &str = "xzxdx2012/JayOS-AI-Usage";
const BIGGEST: u64 = 200_000_000;
pub const AUTO_FIRST_SECS: u32 = 20;
pub const AUTO_EVERY_SECS: u32 = 6 * 3600;

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn shown() -> &'static str {
    let v = current();
    v.strip_suffix(".0").unwrap_or(v)
}

#[derive(Clone, Debug, PartialEq)]
pub struct SetupFile {
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub page: String,
    pub setup: Option<SetupFile>,
}

fn setup_file(release: &Value) -> Option<SetupFile> {
    let ours = format!("https://github.com/{REPO}/releases/download/");
    release["assets"].as_array()?.iter().find_map(|a| {
        a["name"].as_str().filter(|n| n.contains("Setup") && n.ends_with(".exe"))?;
        Some(SetupFile {
            url: a["browser_download_url"].as_str().filter(|u| u.starts_with(&ours))?.into(),
            size: a["size"].as_u64().filter(|n| *n <= BIGGEST)?,
            sha256: a["digest"].as_str()?.strip_prefix("sha256:")?.to_ascii_lowercase(),
        })
    })
}

fn genuine(file: &SetupFile, bytes: &[u8]) -> bool {
    bytes.len() as u64 == file.size && jayos_core::secret::sha256(bytes) == file.sha256
}

pub fn download(file: &SetupFile, to: &Path) -> Result<(), String> {
    let bytes = jayos_core::providers::http::download(&file.url, file.size + 1)?;
    if !genuine(file, &bytes) {
        return Err("The download is damaged".into());
    }
    jayos_core::files::write_atomic(to, &bytes).map_err(|e| e.to_string())
}

fn version_key(text: &str) -> Option<u64> {
    text.char_indices().filter(|(_, c)| c.is_ascii_digit()).find_map(|(i, _)| key_at(&text[i..]))
}

fn key_at(text: &str) -> Option<u64> {
    let mut parts = text.splitn(3, '.');
    let (major, minor) = (number(parts.next()?)?, number(parts.next()?)?);
    let (patch, rest) = split_while(parts.next()?, |c| c.is_ascii_digit());
    let (label, rest) = split_while(rest.trim_start_matches([' ', '-', '.', '\t']), |c| c.is_ascii_alphabetic());
    let (n, _) = split_while(rest.trim_start_matches('.'), |c| c.is_ascii_digit());
    let stage = match label.to_ascii_lowercase().as_str() {
        "a" | "alpha" => 1,
        "b" | "beta" => 2,
        "rc" | "pre" => 3,
        "" => 4,
        _ => 0,
    };
    Some(major * 1_000_000_000_000 + minor * 100_000_000 + number(patch)? * 10_000 + stage * 100 + number(n).unwrap_or(0).min(99))
}

fn split_while(s: &str, fits: impl Fn(char) -> bool) -> (&str, &str) {
    s.split_at(s.find(|c| !fits(c)).unwrap_or(s.len()))
}

fn number(s: &str) -> Option<u64> {
    s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse().ok()).flatten()
}

fn format_version(tag: &str) -> String {
    tag.trim_start_matches(['v', 'V']).replace('-', " ")
}

fn newest(releases: &Value, current: &str) -> Option<Release> {
    let current = version_key(current)?;
    let newer = |r: &Value| {
        let tag = r["tag_name"].as_str().filter(|_| r["draft"] != true)?;
        let key = version_key(tag).filter(|k| *k > current)?;
        let page = r["html_url"].as_str().map_or_else(|| format!("https://github.com/{REPO}/releases"), str::to_string);
        Some((key, Release { version: format_version(tag), page, setup: setup_file(r) }))
    };
    releases.as_array()?.iter().rev().filter_map(newer).max_by_key(|(key, _)| *key).map(|(_, r)| r)
}

pub fn check_with(fetch: impl FnOnce() -> Result<Value, String>, current: &str) -> Result<Option<Release>, String> {
    let v = fetch()?;
    if !v.is_array() {
        return Err("unexpected reply".into());
    }
    Ok(newest(&v, current))
}

pub fn fetch_github() -> Result<Value, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=20");
    let r = jayos_core::providers::http::get(&url, &[("Accept", "application/vnd.github+json")])?;
    if !r.ok() {
        return Err(format!("HTTP {}", r.status));
    }
    Ok(r.json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_pre_releases_below_final() {
        let k = |s| version_key(s).unwrap();
        assert!(k("0.0.3 alpha") < k("0.0.3 beta"));
        assert!(k("v0.0.3-beta") < k("v0.0.3-rc.1"));
        assert!(k("v0.0.3-rc.1") < k("v0.0.3-rc.2"));
        assert!(k("0.0.3 rc") < k("0.0.3"));
        assert!(k("0.0.4 Beta") > k("0.0.3"));
        assert!(k("1.0.0") > k("0.99.99"));
        assert_eq!(version_key("no version"), None);
        assert_eq!(k("v0.0.2-beta"), k("0.0.2 beta"));
    }

    fn fixture() -> Value {
        serde_json::json!([
            { "tag_name": "v0.3.0", "draft": true, "html_url": "https://example.invalid/draft" },
            { "tag_name": "v0.2.0-beta", "draft": false, "html_url": "https://github.com/x/y/releases/tag/v0.2.0-beta" },
            { "tag_name": "v0.1.1", "draft": false, "html_url": "https://github.com/x/y/releases/tag/v0.1.1" },
            { "tag_name": "v0.0.4-beta", "draft": false },
            { "name": "no tag" }
        ])
    }

    #[test]
    fn picks_the_newest_non_draft_above_current() {
        let r = newest(&fixture(), "0.1.0").unwrap();
        assert_eq!(r.version, "0.2.0 beta");
        assert_eq!(r.page, "https://github.com/x/y/releases/tag/v0.2.0-beta");
        assert_eq!(newest(&fixture(), "0.2.0"), None);
        assert_eq!(newest(&fixture(), "0.2.0 alpha").unwrap().version, "0.2.0 beta");
    }

    #[test]
    fn only_our_own_setup_with_a_checksum_is_taken() {
        let url = format!("https://github.com/{REPO}/releases/download/v9.0.0/JayOS-Setup.exe");
        let asset = |url: &str, digest: Value| serde_json::json!({ "assets": [{ "name": "SHA256SUMS.txt" }, { "name": "JayOS-Setup.exe", "size": 3, "browser_download_url": url, "digest": digest }] });
        let sum = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        let file = setup_file(&asset(&url, format!("sha256:{sum}").into())).unwrap();
        assert_eq!((file.url.as_str(), file.size), (url.as_str(), 3));
        assert!(genuine(&file, b"abc") && !genuine(&file, b"abd") && !genuine(&file, b"abcd"));
        assert_eq!(setup_file(&asset(&url, Value::Null)), None);
        assert_eq!(setup_file(&asset("https://github.com/other/JayOS/releases/download/v9/JayOS-Setup.exe", format!("sha256:{sum}").into())), None);
        assert_eq!(setup_file(&serde_json::json!({})), None);
    }

    #[test]
    #[ignore = "downloads the published setup"]
    fn the_published_setup_can_be_fetched() {
        let release = check_with(fetch_github, "0.9.0").unwrap().unwrap();
        let dir = jayos_core::files::Temp::new("update");
        let to = dir.join("setup.exe");
        let file = release.setup.unwrap();
        download(&file, &to).unwrap();
        assert_eq!(std::fs::metadata(&to).unwrap().len(), file.size);
        assert!(download(&SetupFile { sha256: "0".repeat(64), ..file }, &dir.join("bad.exe")).is_err());
        assert!(!dir.join("bad.exe").exists());
    }

    #[test]
    fn check_reports_errors_and_odd_replies() {
        assert_eq!(check_with(|| Err("timed out".into()), "0.1.0"), Err("timed out".into()));
        assert!(check_with(|| Ok(serde_json::json!({"message": "rate limited"})), "0.1.0").is_err());
        assert_eq!(check_with(|| Ok(fixture()), "0.1.0").unwrap().unwrap().version, "0.2.0 beta");
        assert_eq!(check_with(|| Ok(serde_json::json!([])), "0.1.0"), Ok(None));
    }
}
