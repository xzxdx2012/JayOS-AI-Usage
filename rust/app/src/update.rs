use serde_json::Value;

const REPO: &str = "xzxdx2012/JayOS-AI-Usage";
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
pub struct Release {
    pub version: String,
    pub page: String,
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
        Some((key, Release { version: format_version(tag), page }))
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
    fn check_reports_errors_and_odd_replies() {
        assert_eq!(check_with(|| Err("timed out".into()), "0.1.0"), Err("timed out".into()));
        assert!(check_with(|| Ok(serde_json::json!({"message": "rate limited"})), "0.1.0").is_err());
        assert_eq!(check_with(|| Ok(fixture()), "0.1.0").unwrap().unwrap().version, "0.2.0 beta");
        assert_eq!(check_with(|| Ok(serde_json::json!([])), "0.1.0"), Ok(None));
    }
}
