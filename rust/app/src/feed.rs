use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Utc};
use jayos_core::files::write_atomic;
use jayos_core::model::{ProviderId, ProviderSnapshot, ProviderStatus, UsageWindow};
use serde_json::{Value, json};

use crate::i18n::t;
use crate::state::Shared;
use crate::ui::settings::{Settings, key};
use crate::view::shown_pct;

const SCHEMA: u32 = 1;
const JSON: &str = "application/json; charset=utf-8";

fn status_word(s: &ProviderStatus) -> &'static str {
    match s {
        ProviderStatus::Loading => "loading",
        ProviderStatus::Ok => "ok",
        ProviderStatus::NotInstalled => "notInstalled",
        ProviderStatus::SignedOut => "signedOut",
        ProviderStatus::Error(_) => "error",
    }
}

fn state_json(snaps: &[ProviderSnapshot], hidden: &[ProviderId], hide_personal: bool, now: DateTime<Utc>) -> Value {
    let mut providers = serde_json::Map::new();
    for s in snaps.iter().filter(|s| !hidden.contains(&s.id)) {
        let window = |w: &UsageWindow| {
            json!({
                "label": w.label,
                "usedPct": (w.used_pct * 10.0).round() / 10.0,
                "remainingPct": (shown_pct(w.used_pct, true) * 10.0).round() / 10.0,
                "resetsAt": w.resets_at.map(|r| r.to_rfc3339()),
            })
        };
        let mut p = json!({
            "name": crate::view::provider_name(s.id),
            "status": status_word(&s.status),
            "stale": s.stale,
            "plan": s.plan,
            "fetchedAt": s.fetched_at.map(|t| t.to_rfc3339()),
            "windows": s.windows.iter().map(window).collect::<Vec<_>>(),
            "balance": s.balance.as_ref().map(|b| json!({ "amount": b.amount, "currency": b.currency })),
        });
        if !hide_personal {
            p["account"] = json!(s.account);
            if let ProviderStatus::Error(e) = &s.status {
                p["message"] = json!(e);
            }
        }
        if let Some(l) = &s.local {
            p["local"] = json!({
                "todayTokens": l.today_tokens,
                "todayMessages": l.today_messages,
                "weekTokens": l.week_tokens,
                "totalTokens": l.total_tokens,
                "sessions": l.sessions,
                "estimatedCostUsd": (l.cost_usd * 100.0).round() / 100.0,
                "catchingUp": l.catching_up,
            });
        }
        providers.insert(key(s.id).into(), p);
    }
    json!({
        "schema": SCHEMA,
        "app": "JayOS AI Usage",
        "version": crate::update::current(),
        "generatedAt": now.to_rfc3339(),
        "providers": providers,
    })
}

fn daily_json(days: u32, hide_personal: bool) -> Value {
    let mut b = crate::usage::breakdown(&crate::usage::daily_cells(days), days, None);
    if hide_personal {
        b.projects.clear();
    }
    crate::usage::report_json(&b, jayos_core::stats::Group::Day)
}

struct Feed {
    text: String,
    seen: u64,
    hide_personal: bool,
    server: Option<Server>,
    bind_failed: bool,
}

struct Server {
    port: u16,
    stop: Arc<AtomicBool>,
}

static FEED: Mutex<Feed> = Mutex::new(Feed { text: String::new(), seen: 0, hide_personal: false, server: None, bind_failed: false });

fn feed() -> MutexGuard<'static, Feed> {
    jayos_core::lock(&FEED)
}

pub fn on_data(st: &Shared, s: &Settings) {
    let mut f = feed();
    if (s.state_file || s.state_http) && f.seen != st.version {
        f.publish(st, s);
    }
}

impl Feed {
    fn publish(&mut self, st: &Shared, s: &Settings) {
        self.seen = st.version;
        let v = state_json(&st.snapshots, &s.hidden, s.hide_personal, Utc::now());
        self.text = serde_json::to_string_pretty(&v).unwrap_or_default();
        if s.state_file {
            std::thread::spawn(write_file);
        }
    }
}

fn write_file() {
    static WRITING: Mutex<()> = Mutex::new(());
    let _one_at_a_time = WRITING.lock();
    let text = feed().text.clone();
    let _ = write_atomic(&jayos_core::paths::app_data().join("state.json"), text.as_bytes());
}

pub fn apply(st: &Shared, s: &Settings) {
    let mut f = feed();
    f.hide_personal = s.hide_personal;
    if s.state_file || s.state_http {
        f.publish(st, s);
    }
    let want = s.state_http.then_some(s.state_port);
    if f.server.as_ref().map(|x| x.port) == want {
        return;
    }
    if let Some(old) = f.server.take() {
        stop(old);
    }
    f.server = want.and_then(|port| start(port).ok());
    f.bind_failed = want.is_some() && f.server.is_none();
}

pub fn shutdown() {
    if let Some(old) = feed().server.take() {
        stop(old);
    }
}

pub fn bind_failed() -> bool {
    feed().bind_failed
}

fn start(port: u16) -> std::io::Result<Server> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let port = listener.local_addr()?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::Builder::new().name("jayos-feed".into()).spawn(move || {
        for conn in listener.incoming() {
            if flag.load(Ordering::Relaxed) {
                break;
            }
            if let Ok(c) = conn {
                serve_one(c, port);
            }
        }
    })?;
    Ok(Server { port, stop })
}

fn stop(s: Server) {
    s.stop.store(true, Ordering::Relaxed);
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], s.port));
    let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(300));
}

#[derive(Debug, PartialEq)]
struct Response {
    status: &'static str,
    content_type: &'static str,
    body: String,
}

fn plain(status: &'static str, body: &str) -> Response {
    Response { status, content_type: "text/plain; charset=utf-8", body: body.to_string() }
}

fn ok(content_type: &'static str, body: String) -> Response {
    Response { status: "200 OK", content_type, body }
}

fn local_host(h: &str, port: u16) -> bool {
    ["127.0.0.1", "localhost", "[::1]"].iter().any(|name| h.trim().eq_ignore_ascii_case(&format!("{name}:{port}")))
}

fn route(method: &str, target: &str, host: Option<&str>, origin: Option<&str>, port: u16, latest: &str, daily: impl FnOnce(u32) -> String) -> Response {
    if host.is_some_and(|h| !local_host(h, port)) {
        return plain("403 Forbidden", "forbidden host\n");
    }
    if origin.is_some_and(|o| !o.strip_prefix("http://").is_some_and(|h| local_host(h, port))) {
        return plain("403 Forbidden", "forbidden origin\n");
    }
    if method != "GET" && method != "HEAD" {
        return plain("405 Method Not Allowed", "only GET\n");
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    match path {
        "/" | "/index.html" => ok("text/html; charset=utf-8", dashboard_html()),
        "/usage" | "/usage.json" | "/state.json" => {
            ok(JSON, if latest.is_empty() { json!({ "schema": SCHEMA, "providers": {} }).to_string() } else { latest.to_string() })
        }
        "/usage/daily" => match query.split('&').find_map(|kv| kv.strip_prefix("days=")).map(|d| d.parse::<u32>()) {
            None => ok(JSON, daily(7)),
            Some(Ok(n)) if (1..=400).contains(&n) => ok(JSON, daily(n)),
            _ => plain("400 Bad Request", "days must be 1..400\n"),
        },
        "/health" => plain("200 OK", "ok\n"),
        _ => plain("404 Not Found", "not found\n"),
    }
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().skip(1).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then_some(v.trim())
    })
}

fn serve_one(mut c: TcpStream, port: u16) {
    let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = c.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 * 1024 {
        match c.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let head = String::from_utf8_lossy(&buf).to_string();
    let mut first = head.lines().next().unwrap_or("").split_whitespace();
    let (method, target) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    let resp = if method.is_empty() || !target.starts_with('/') {
        plain("400 Bad Request", "bad request\n")
    } else {
        let (latest, hide) = {
            let f = feed();
            (f.text.clone(), f.hide_personal)
        };
        route(method, target, header(&head, "Host"), header(&head, "Origin"), port, &latest, |n| daily_json(n, hide).to_string())
    };
    let body = if method == "HEAD" { "" } else { resp.body.as_str() };
    let out = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n{body}",
        resp.status,
        resp.content_type,
        resp.body.len(),
    );
    let _ = c.write_all(out.as_bytes());
    let _ = c.flush();
}

fn dashboard_html() -> String {
    let lang = crate::i18n::lang().code();
    let [title, used, resets, today, tokens, updated] = ["AI usage", "used", "resets", "Today", "tokens", "Updated"].map(t);
    format!(
        r##"<!DOCTYPE html>
<html lang="{lang}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>JayOS · {title}</title>
<style>
body{{margin:0;background:#141416;color:#F5F5F7;font:14px "Segoe UI",system-ui,sans-serif}}
main{{max-width:720px;margin:32px auto;padding:0 16px}}
h1{{font-size:20px;font-weight:700;margin:0 0 4px}}
.sub{{color:#8E8E93;font-size:12px;margin-bottom:18px}}
.card{{background:#1C1C1E;border:1px solid #2C2C2E;border-radius:14px;padding:14px 16px;margin-bottom:12px}}
.name{{font-weight:600;font-size:15px}} .plan{{color:#8E8E93;font-size:12px;margin-left:6px}}
.row{{display:flex;justify-content:space-between;font-size:12.5px;margin-top:10px;color:#C7C7CC}}
.track{{height:5px;background:#2C2C2E;border-radius:3px;margin-top:5px;overflow:hidden}}
.fill{{height:100%;border-radius:3px}}
.local{{color:#8E8E93;font-size:12px;margin-top:10px}}
</style></head><body><main>
<h1>{title}</h1><div class="sub" id="sub"></div><div id="list"></div>
</main><script>
const L={{used:{used:?},resets:{resets:?},today:{today:?},tokens:{tokens:?},updated:{updated:?}}};
function band(p){{return p>=85?"#FF453A":p>=60?"#FFD60A":"#30D158"}}
function el(tag,cls,text){{const e=document.createElement(tag);if(cls)e.className=cls;if(text!=null)e.textContent=text;return e}}
function fmt(n){{return n>=1e9?(n/1e9).toFixed(2)+"B":n>=1e6?(n/1e6).toFixed(1)+"M":n>=1e3?(n/1e3).toFixed(1)+"k":String(n)}}
async function load(){{
  try{{
    const r=await fetch("/usage",{{cache:"no-store"}});const d=await r.json();
    document.getElementById("sub").textContent=L.updated+" "+new Date(d.generatedAt||Date.now()).toLocaleString();
    const list=document.getElementById("list");list.replaceChildren();
    for(const p of Object.values(d.providers||{{}})){{
      if(p.status==="notInstalled")continue;
      const c=el("div","card");const h=el("div");h.append(el("span","name",p.name));if(p.plan)h.append(el("span","plan",p.plan));c.append(h);
      for(const w of p.windows||[]){{
        const row=el("div","row");row.append(el("span",null,w.label));
        const right=Math.round(w.usedPct)+"% "+L.used+(w.resetsAt?" · "+L.resets+" "+new Date(w.resetsAt).toLocaleString():"");
        row.append(el("span",null,right));c.append(row);
        const tr=el("div","track");const f=el("div","fill");f.style.width=Math.min(100,w.usedPct)+"%";f.style.background=band(w.usedPct);tr.append(f);c.append(tr);
      }}
      if(p.local)c.append(el("div","local",L.today+": "+fmt(p.local.todayTokens)+" "+L.tokens+" · $"+p.local.estimatedCostUsd));
      list.append(c);
    }}
  }}catch(e){{}}
}}
load();setInterval(load,30000);
</script></body></html>
"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::window;
    use jayos_core::model::{LocalStats, Money};

    fn snaps() -> Vec<ProviderSnapshot> {
        let mut c = ProviderSnapshot::new(ProviderId::Claude, ProviderStatus::Ok);
        c.windows = vec![window("5h", 15.04, 2)];
        c.account = Some("me@example.com".into());
        c.plan = Some("max".into());
        c.local = Some(LocalStats { today_tokens: 10, cost_usd: 1.234, ..Default::default() });
        let mut d = ProviderSnapshot::new(ProviderId::DeepSeek, ProviderStatus::Error("C:\\Users\\me\\x failed".into()));
        d.balance = Some(Money { amount: 2.5, currency: "CNY".into() });
        vec![c, d, ProviderSnapshot::new(ProviderId::Codex, ProviderStatus::Ok)]
    }

    #[test]
    fn state_document_and_privacy() {
        let v = state_json(&snaps(), &[ProviderId::Codex], false, Utc::now());
        assert_eq!(v["schema"], SCHEMA);
        let p = v["providers"].as_object().unwrap();
        assert_eq!(p.len(), 2, "hidden providers are left out");
        assert_eq!(v["providers"]["claude"]["windows"][0]["usedPct"], 15.0);
        assert_eq!(v["providers"]["claude"]["windows"][0]["remainingPct"], 85.0);
        assert_eq!(v["providers"]["claude"]["account"], "me@example.com");
        assert_eq!(v["providers"]["claude"]["local"]["estimatedCostUsd"], 1.23);
        assert_eq!(v["providers"]["deepseek"]["status"], "error");
        assert_eq!(v["providers"]["deepseek"]["balance"]["amount"], 2.5);
        let hidden = state_json(&snaps(), &[], true, Utc::now()).to_string();
        assert!(!hidden.contains("me@example.com") && !hidden.contains("Users"), "{hidden}");
        for word in ["token\"", "cookie", "secret", "apiKey", "password"] {
            assert!(!v.to_string().to_ascii_lowercase().contains(&word.to_ascii_lowercase()), "{word}");
        }
    }

    #[test]
    fn routing_and_host_checks() {
        let (me, page) = (Some("127.0.0.1:47811"), Some("http://127.0.0.1:47811"));
        let r = |m: &str, t: &str, h: Option<&str>, o: Option<&str>| route(m, t, h, o, 47811, "{\"x\":1}", |n| format!("days={n}"));
        for (method, target, host, origin, status, body) in [
            ("GET", "/usage", me, None, "200", "{\"x\":1}"),
            ("GET", "/usage", Some("LocalHost:47811"), None, "200", "{\"x\":1}"),
            ("GET", "/usage", None, None, "200", "{\"x\":1}"),
            ("GET", "/usage", me, page, "200", "{\"x\":1}"),
            ("GET", "/usage/daily?days=30", None, None, "200", "days=30"),
            ("GET", "/usage/daily", None, None, "200", "days=7"),
            ("GET", "/usage", Some("evil.example:47811"), None, "403", ""),
            ("GET", "/usage", me, Some("https://evil.example"), "403", ""),
            ("POST", "/usage", None, None, "405", ""),
            ("GET", "/nope", None, None, "404", ""),
            ("GET", "/usage/daily?days=0", None, None, "400", ""),
            ("GET", "/usage/daily?days=abc", None, None, "400", ""),
        ] {
            let got = r(method, target, host, origin);
            assert!(got.status.starts_with(status), "{method} {target} {host:?} {origin:?}: {}", got.status);
            assert!(status != "200" || got.body == body, "{}", got.body);
        }
        let home = r("GET", "/", None, None);
        assert!(home.content_type.starts_with("text/html") && home.body.contains("fetch(\"/usage\""));
        assert!(!home.body.contains("innerHTML"));
        let empty = route("GET", "/usage", None, None, 1, "", |_| String::new());
        assert!(empty.body.contains("\"schema\""));
    }

    #[test]
    fn serves_on_an_ephemeral_loopback_port() {
        let srv = start(0).unwrap();
        let port = srv.port;
        assert_ne!(port, 0);
        let get = |req: String| {
            let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
            c.write_all(req.as_bytes()).unwrap();
            let mut s = String::new();
            c.read_to_string(&mut s).unwrap();
            s
        };
        let ok = get(format!("GET /health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"));
        assert!(ok.starts_with("HTTP/1.1 200 OK\r\n") && ok.ends_with("ok\n"), "{ok}");
        let bad = get(format!("GET /usage HTTP/1.1\r\nHost: attacker.test:{port}\r\n\r\n"));
        assert!(bad.starts_with("HTTP/1.1 403"), "{bad}");
        let head = get(format!("HEAD /usage HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"));
        assert!(head.contains("Content-Type: application/json") && head.ends_with("\r\n\r\n"));
        stop(srv);
    }
}
