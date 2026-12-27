use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows::Win32::Foundation::NO_ERROR;
use windows::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER};
use windows::Win32::Networking::WinSock::AF_INET;

use super::util::{self, Saved, count, first_text, items, num, text, time, walk_files};
use super::{Fetched, http};
use crate::details::topup::deepseek_budget;
use crate::files::read_json;
use crate::model::{LocalStats, Money, ProviderSnapshot, ProviderStatus};
use crate::stats::{Day, prune, totals};

const HARNESS_DEFAULT_PORT: u16 = 3080;

pub fn token_file() -> PathBuf {
    crate::paths::app_data().join("deepseek-token.dat")
}

fn harness_ports() -> Vec<u16> {
    let table = |buf: Option<*mut std::ffi::c_void>, size: &mut u32| unsafe {
        GetExtendedTcpTable(buf, size, false, AF_INET.0 as u32, TCP_TABLE_OWNER_PID_LISTENER, 0)
    };
    let mut size = 0;
    table(None, &mut size);
    size += 1024;
    let mut buf = vec![0u32; size as usize / 4 + 1];
    if table(Some(buf.as_mut_ptr().cast()), &mut size) != NO_ERROR.0 {
        return Vec::new();
    }
    let rows = unsafe {
        let table = &*buf.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
        std::slice::from_raw_parts(table.table.as_ptr(), table.dwNumEntries as usize)
    };
    let mut harness: HashMap<u32, bool> = HashMap::new();
    let mut ports = Vec::new();
    for row in rows.iter().filter(|r| matches!(u32::from_be(r.dwLocalAddr), 0 | 0x7F00_0001)) {
        let ours = harness.entry(row.dwOwningPid).or_insert_with(|| {
            let path = crate::process_image(row.dwOwningPid).unwrap_or_default().to_ascii_lowercase();
            path.contains("deepseek harness") || path.contains(r"\.dsh\")
        });
        let port = u16::from_be(row.dwLocalPort as u16);
        if *ours && !ports.contains(&port) {
            ports.push(port);
        }
    }
    ports
}

fn parse_harness(v: &Value) -> Option<Money> {
    let mut sources = items(v, "/sources").filter(|s| text(s, "/id") == Some("deepseek"));
    let src = sources.find(|s| s.get("amount").is_some_and(|a| !a.is_null()))?;
    Some(Money { amount: num(src, "/amount")?, currency: text(src, "/currency").unwrap_or("CNY").to_string() })
}

fn harness_balance() -> Result<Money, Option<&'static str>> {
    let mut ports = harness_ports();
    let mut answers = !ports.is_empty();
    if !ports.contains(&HARNESS_DEFAULT_PORT) {
        ports.push(HARNESS_DEFAULT_PORT);
    }
    let files = [crate::paths::app_data().join("deepseek-harness-token.txt"), crate::paths::dsh_dir().join(r"mobile-remote\auth-token")];
    let password = files.iter().find_map(|p| {
        let text = std::fs::read_to_string(p).ok()?;
        text.lines().next().map(|l| l.trim().to_string()).filter(|l| !l.is_empty())
    });
    let headers: Vec<(&str, &str)> = password.iter().map(|p| ("X-Mobile-Token", p.as_str())).collect();
    for port in ports.into_iter().take(6) {
        let Ok(r) = http::get(&format!("http://127.0.0.1:{port}/m/api/account-usage"), &headers) else { continue };
        answers = true;
        if r.status == 401 {
            return Err(Some("Harness asks for its access password"));
        }
        if let Some(m) = parse_harness(&r.json).filter(|_| r.ok()) {
            return Ok(m);
        }
    }
    Err(answers.then_some("Harness is running but has no DeepSeek balance"))
}

fn shape(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| {
                    let keep = matches!(k.as_str(), "code" | "msg" | "biz_code" | "biz_msg" | "currency");
                    (k.clone(), if keep && !v.is_object() && !v.is_array() { v.clone() } else { shape(v) })
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().take(2).map(shape).collect()),
        Value::String(_) => Value::String("<str>".into()),
        Value::Number(_) => Value::String("<num>".into()),
        Value::Bool(_) => Value::String("<bool>".into()),
        Value::Null => Value::Null,
    }
}

type Wallets = (Money, Option<(f64, f64)>);

fn parse_user_summary(v: &Value) -> Result<Wallets, ProviderStatus> {
    if [num(v, "/code"), num(v, "/data/biz_code")].iter().flatten().any(|c| matches!(*c as i64, 40002 | 40003)) {
        return Err(ProviderStatus::SignedOut);
    }
    let mut by_currency: BTreeMap<&str, [f64; 2]> = BTreeMap::new();
    for (i, wallets) in ["/data/biz_data/normal_wallets", "/data/biz_data/bonus_wallets"].iter().enumerate() {
        for w in items(v, wallets) {
            if let Some(b) = num(w, "/balance") {
                by_currency.entry(text(w, "/currency").unwrap_or("CNY")).or_default()[i] += b;
            }
        }
    }
    let (currency, [normal, bonus]) = by_currency.get_key_value("CNY").or_else(|| by_currency.first_key_value()).ok_or_else(util::unrecognised)?;
    Ok((Money { amount: normal + bonus, currency: currency.to_string() }, Some((*normal, *bonus))))
}

fn last_balance_path() -> PathBuf {
    crate::paths::app_data().join("deepseek-last.json")
}

fn save_last_balance(m: &Money) {
    let v = serde_json::json!({ "amount": m.amount, "currency": m.currency, "at": Utc::now() });
    let _ = std::fs::write(last_balance_path(), v.to_string());
}

fn load_last_balance() -> Option<(Money, Option<DateTime<Utc>>)> {
    let v: Value = read_json(&last_balance_path())?;
    Some((Money { amount: num(&v, "/amount")?, currency: text(&v, "/currency")?.to_string() }, time(&v, "/at")))
}

fn platform_balance() -> Result<Option<Wallets>, ProviderStatus> {
    let Some(token) = crate::secret::read_string(&token_file()) else { return Ok(None) };
    let headers = [
        ("x-client-platform", "web"),
        ("Referer", "https://platform.deepseek.com/usage"),
        ("Origin", "https://platform.deepseek.com"),
    ];
    let json = util::fetch_json("https://platform.deepseek.com/api/v0/users/get_user_summary", &token, &headers)?;
    let wallets = parse_user_summary(&json);
    if wallets.as_ref().is_err_and(|e| *e != ProviderStatus::SignedOut) {
        let _ = std::fs::write(crate::paths::app_data().join("deepseek-response-shape.json"), shape(&json).to_string());
    }
    wallets.map(Some)
}

#[derive(Default, Serialize, Deserialize)]
struct FileEntry {
    stamp: (u64, u64),
    days: BTreeMap<String, [u64; 2]>,
    sessions: u64,
    #[serde(default)]
    cost: BTreeMap<String, f64>,
}

const LOCAL_CACHE_VERSION: u32 = 2;

#[derive(Default, Serialize, Deserialize)]
struct LocalCache {
    version: u32,
    files: HashMap<String, FileEntry>,
}

static LOCAL: Saved<LocalCache> = Saved::new("deepseek-stats-v1.json");

pub fn decompress_all(path: &Path) -> Option<Vec<u8>> {
    let raw = std::fs::read(path).ok()?;
    let mut src = std::io::Cursor::new(raw);
    let mut out = Vec::new();
    while (src.position() as usize) < src.get_ref().len() {
        let Ok(mut dec) = ruzstd::decoding::StreamingDecoder::new(&mut src) else { break };
        if dec.read_to_end(&mut out).is_err() {
            break;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn summarize_transcript(bytes: &[u8]) -> FileEntry {
    let mut e = FileEntry::default();
    let mut seen = HashSet::new();
    let transcript = String::from_utf8_lossy(bytes);
    for line in transcript.lines().filter(|l| l.contains("\"usage\"") && l.contains("assistant/message")) {
        let Ok(row) = serde_json::from_str::<Value>(line) else { continue };
        let Some(usage) = row.pointer("/data/usage").filter(|u| u.is_object()) else { continue };
        if text(&row, "/type") != Some("assistant/message") || !seen.insert(row.get("seq").map(Value::to_string)) {
            continue;
        }
        let Some(at) = DateTime::from_timestamp_millis(num(&row, "/time").unwrap_or(0.0) as i64) else { continue };
        let [input, output, hit, write] = ["/inputTokens", "/outputTokens", "/cacheReadTokens", "/cacheWriteTokens"].map(|k| count(usage, k));
        let total = match usage.get("totalTokens") {
            None | Some(Value::Null) => input + output + hit + write,
            Some(_) => count(usage, "/totalTokens"),
        };
        let day = at.with_timezone(&Local).date_naive().to_string();
        let model = first_text(&row, &["/data/model", "/data/modelId", "/model"]).unwrap_or("deepseek-flash");
        *e.cost.entry(day.clone()).or_default() += crate::pricing::deepseek_cost(model, hit, input + write, output, at);
        let d = e.days.entry(day).or_default();
        d[0] += total;
        d[1] += 1;
    }
    e.sessions = u64::from(!e.days.is_empty());
    e
}

fn sessions_dir() -> PathBuf {
    crate::paths::dsh_dir().join("sessions")
}

pub fn session_logs() -> Vec<PathBuf> {
    let mut files = Vec::new();
    walk_files(&sessions_dir(), 8, &|p| p.file_name().is_some_and(|n| n == "session.v4.jsonl.zstd"), &mut files);
    files
}

fn local_stats() -> Option<LocalStats> {
    if !sessions_dir().is_dir() {
        return None;
    }
    let today = Local::now().date_naive();
    LOCAL.with(|local| {
        if local.version != LOCAL_CACHE_VERSION {
            *local = LocalCache { version: LOCAL_CACHE_VERSION, ..Default::default() };
        }
        let mut changed = false;
        let mut live = HashSet::new();
        for f in session_logs() {
            let Ok(md) = f.metadata() else { continue };
            let stamp = (util::modified(&md), md.len());
            let key = f.to_string_lossy().to_string();
            live.insert(key.clone());
            if local.files.get(&key).is_some_and(|e| e.stamp == stamp) {
                continue;
            }
            if let Some(bytes) = decompress_all(&f) {
                local.files.insert(key, FileEntry { stamp, ..summarize_transcript(&bytes) });
                changed = true;
            }
        }
        changed |= prune(&mut local.files, &live, today, |e| &mut e.days);
        let days = local.files.values().flat_map(|e| {
            e.days.iter().map(|(d, [tokens, messages])| {
                let cost = e.cost.get(d).copied().unwrap_or(0.0);
                (d, Day { tokens: *tokens, messages: *messages, cost, ..Default::default() })
            })
        });
        let sessions = local.files.values().map(|e| e.sessions).sum();
        (changed, Some(LocalStats { sessions, ..totals(days, today) }))
    })
}

pub fn read(snap: &mut ProviderSnapshot, previous: Option<&ProviderSnapshot>) -> Fetched {
    snap.local = local_stats();
    let mut installed = crate::paths::dsh_dir().is_dir();
    let live = match harness_balance() {
        Ok(m) => Some((m, None)),
        Err(note) => {
            snap.note = note.map(String::from);
            match platform_balance() {
                Ok(found) => found,
                Err(ProviderStatus::Error(e)) => {
                    installed = true;
                    snap.note.get_or_insert(e);
                    None
                }
                Err(status) => return Err((status, Some("DeepSeek sign-in expired".into()))),
            }
        }
    };
    if let Some((m, split)) = live {
        save_last_balance(&m);
        snap.details.deepseek = Some(deepseek_budget(m.amount, true, split));
        snap.balance = Some(m);
        return Ok(Some(Utc::now()));
    }
    if !installed {
        snap.status = ProviderStatus::NotInstalled;
        return Ok(None);
    }
    snap.note.get_or_insert("Open DeepSeek Harness to read the balance".into());
    let last = previous.and_then(|p| Some((p.balance.clone()?, p.fetched_at))).or_else(load_last_balance);
    let Some((m, at)) = last else { return Ok(None) };
    snap.details.deepseek = Some(deepseek_budget(m.amount, false, None));
    snap.balance = Some(m);
    snap.stale = true;
    Ok(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn harness_payload() {
        let v = json!({"sources": [{"id": "other", "amount": 1}, {"id": "deepseek", "amount": "14.21", "currency": "CNY"}]});
        let m = parse_harness(&v).unwrap();
        assert_eq!((m.amount, m.currency.as_str()), (14.21, "CNY"));
    }

    #[test]
    fn user_summary() {
        let v = json!({"code": 0, "data": {"biz_code": 0, "biz_data": {
            "normal_wallets": [{"balance": "10.5", "currency": "CNY"}],
            "bonus_wallets": [{"balance": "2", "currency": "CNY"}]}}});
        assert_eq!(parse_user_summary(&v), Ok((Money { amount: 12.5, currency: "CNY".into() }, Some((10.5, 2.0)))));
        assert_eq!(parse_user_summary(&json!({"code": 40003, "data": null})), Err(ProviderStatus::SignedOut));
        assert_eq!(parse_user_summary(&json!({"code": 0})), Err(util::unrecognised()));
    }

    fn row(seq: u32, ms: i64, data: Value) -> String {
        format!("{}\n", json!({"type": "assistant/message", "seq": seq, "time": ms, "data": data}))
    }

    #[test]
    fn transcript_summary() {
        let ms = Utc::now().timestamp_millis();
        let twice = row(1, ms, json!({"usage": {"inputTokens": 10, "outputTokens": 5}})).repeat(2);
        let transcript = "{\"type\":\"session\",\"id\":\"s\"}\n".to_string() + &twice + &row(2, ms, json!({"usage": {"totalTokens": 100}}));
        let e = summarize_transcript(transcript.as_bytes());
        assert_eq!(e.days[&Local::now().date_naive().to_string()], [115, 2]);
    }

    #[test]
    fn transcript_cost_by_time_of_request() {
        use chrono::TimeZone;
        let at = |day: u32| Utc.with_ymd_and_hms(2026, 12, day, 2, 0, 0).unwrap().timestamp_millis();
        let usage = json!({"inputTokens": 1_000_000, "cacheReadTokens": 0, "outputTokens": 1_000_000});
        let requests = [(1, 21, "deepseek-flash"), (2, 26, "deepseek-flash"), (3, 21, "deepseek-v4-pro")];
        let rows = requests.map(|(seq, day, model)| row(seq, at(day), json!({"model": model, "usage": usage})));
        let e = summarize_transcript(rows.concat().as_bytes());
        let total: f64 = e.cost.values().sum();
        assert!((total - (1.5 + 0.75 + 5.28)).abs() < 1e-9, "{total}");
    }
}
