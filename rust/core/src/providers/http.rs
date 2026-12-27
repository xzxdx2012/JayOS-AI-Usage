use std::sync::OnceLock;
use std::time::Duration;

use serde_json::Value;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;

use super::util::{registry_dword, registry_string};

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent("JayOS-AI-Usage")
            .http_status_as_error(false)
            .build()
            .into()
    })
}

#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub json: Value,
    pub retry_after: Option<u64>,
}

impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

fn finish(resp: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Reply, String> {
    let mut resp = resp.map_err(|e| short_error(&e))?;
    let status = resp.status().as_u16();
    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok());
    let text = resp
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_to_string()
        .unwrap_or_default();
    let json = serde_json::from_str(&text).unwrap_or(Value::Null);
    Ok(Reply { status, json, retry_after })
}

fn short_error(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => "timed out".into(),
        ureq::Error::Io(_) => "network unavailable".into(),
        other => other.to_string().chars().take(120).collect(),
    }
}

fn parse_proxy(server: &str, bypass: &str) -> Option<ureq::Proxy> {
    let parts = || server.split(';').map(str::trim);
    let named = ["https=", "http="].iter().find_map(|k| parts().find_map(|p| p.strip_prefix(k)));
    let address = named.or_else(|| parts().find(|p| !p.is_empty() && !p.contains('=')))?.trim_start_matches("http://");
    let (host, port) = address.rsplit_once(':').unwrap_or((address, "80"));
    let mut proxy = ureq::Proxy::builder(ureq::ProxyProtocol::Http).host(host).port(port.parse().ok()?);
    for direct in bypass.split(';').map(str::trim).chain(["localhost", "127.0.0.1"]) {
        if !direct.is_empty() && direct != "<local>" {
            proxy = proxy.no_proxy(direct);
        }
    }
    proxy.build().ok()
}

fn system_proxy() -> Option<ureq::Proxy> {
    let key = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
    registry_dword(HKEY_CURRENT_USER, key, "ProxyEnable").filter(|on| *on == 1)?;
    let server = registry_string(HKEY_CURRENT_USER, key, "ProxyServer")?;
    parse_proxy(&server, &registry_string(HKEY_CURRENT_USER, key, "ProxyOverride").unwrap_or_default())
}

pub fn request(url: &str) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
    let proxy = if url.starts_with("http://127.0.0.1:") { None } else { ureq::Proxy::try_from_env().or_else(system_proxy) };
    agent().get(url).config().proxy(proxy).build()
}

pub fn get(url: &str, headers: &[(&str, &str)]) -> Result<Reply, String> {
    let mut req = request(url);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    finish(req.call())
}

pub fn download(url: &str, most: u64) -> Result<Vec<u8>, String> {
    let req = request(url).config().timeout_global(Some(Duration::from_secs(300))).build();
    let mut resp = req.call().map_err(|e| short_error(&e))?;
    if resp.status().as_u16() != 200 {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    resp.body_mut().with_config().limit(most).read_to_vec().map_err(|e| short_error(&e))
}

pub fn signed_get(url: &str, token: &str, headers: &[(&str, &str)]) -> Result<Reply, String> {
    let bearer = format!("Bearer {token}");
    get(url, &[&[("Authorization", bearer.as_str())], headers].concat())
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn url_encode_reserved() {
        assert_eq!(super::url_encode("a b::c/d"), "a%20b%3A%3Ac%2Fd");
    }

    #[test]
    fn windows_proxy_settings() {
        let at = |server: &str| super::parse_proxy(server, "").map(|p| (p.host().to_string(), p.port()));
        assert_eq!(at("127.0.0.1:7890"), Some(("127.0.0.1".into(), 7890)));
        assert_eq!(at("http://proxy.corp:8080"), Some(("proxy.corp".into(), 8080)));
        assert_eq!(at("proxy.corp"), Some(("proxy.corp".into(), 80)));
        assert_eq!(at("http=10.0.0.1:8080;https=10.0.0.2:8443;socks=10.0.0.3:1080"), Some(("10.0.0.2".into(), 8443)));
        assert_eq!(at("socks=10.0.0.3:1080"), None);
        assert_eq!(at(""), None);
        let p = super::parse_proxy("127.0.0.1:7890", "*.corp.example; 192.168.*;<local>").unwrap();
        let direct = |url: &str| p.is_no_proxy(&url.parse().unwrap());
        assert!(direct("http://127.0.0.1:3080/m/api/account-usage") && direct("https://git.corp.example/x") && direct("http://192.168.1.2/"));
        assert!(!direct("https://api.anthropic.com/api/oauth/usage"));
    }
}
