use chrono::{DateTime, Local, Utc};
use jayos_core::model::{ProviderId, ProviderSnapshot, ProviderStatus};
use serde_json::{Value, json};

use crate::ui::settings::key;
use crate::insights::privacy;
use crate::view::{dhm, fmt_tok, money};

fn reset_text(at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Option<String> {
    let secs = (at? - now).num_seconds();
    Some(match dhm(secs) {
        _ if secs <= 0 => "resetting now".into(),
        (0, 0, m) => format!("resets in {}m", m.max(1)),
        (0, h, m) => format!("resets in {h}h {m}m"),
        (d, h, _) => format!("resets in {d}d {h}h"),
    })
}

fn provider_lines(s: &ProviderSnapshot, now: DateTime<Utc>) -> Vec<String> {
    let name = match s.id {
        ProviderId::Grok => "Grok Bot",
        id => id.display_name(),
    };
    let claude = s.id == ProviderId::Claude;
    match &s.status {
        ProviderStatus::NotInstalled => return Vec::new(),
        ProviderStatus::SignedOut => return vec![format!("{name}: not signed in")],
        ProviderStatus::Loading if s.windows.is_empty() => return vec![format!("{name}: --")],
        _ => {}
    }
    let mut out = Vec::new();
    if let Some(a) = s.account.as_ref().filter(|_| claude) {
        out.push(format!("{name} account: {}", privacy::account(a)));
    }
    if let Some(p) = &s.plan {
        out.push(format!("{name} plan: {p}"));
    }
    for w in &s.windows {
        let (label, common) = match w.label.as_str() {
            "5h" => ("5-hour", true),
            "Week" => ("weekly", true),
            "Month" => ("monthly", false),
            l => (l.trim_end_matches(" week"), false),
        };
        let used = format!("{:.0}% used", w.used_pct.round());
        let (value, mut notes) = if claude { (format!("{:.0}% remaining", (100.0 - w.used_pct).round()), vec![used]) } else { (used, Vec::new()) };
        notes.retain(|_| !common);
        notes.extend(reset_text(w.resets_at, now));
        let notes = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) };
        out.push(format!("{name} {label}: {value}{notes}"));
    }
    if let Some(b) = &s.balance {
        out.push(format!("{name} balance: {}{}", money(b), if b.currency == "credits" { " credits" } else { "" }));
    }
    if let Some(l) = &s.local {
        out.push(format!("{name} today: {} tokens / {} msgs", fmt_tok(l.today_tokens), l.today_messages));
        out.push(format!("{name} this week: {} tokens", fmt_tok(l.week_tokens)));
        out.push(format!("{name} lifetime: {} sessions / {} tokens", l.sessions, fmt_tok(l.total_tokens)));
    }
    if s.stale {
        out.extend(s.fetched_at.map(|t| format!("{name}: last good data from {}", t.with_timezone(&Local).format("%Y-%m-%d %H:%M"))));
    } else if let ProviderStatus::Error(e) = &s.status {
        out.push(format!("{name}: error ({e})"));
    }
    out
}

pub fn stats_text(snaps: &[ProviderSnapshot], hidden: &[ProviderId], now: DateTime<Utc>) -> String {
    let mut lines = vec![format!("JayOS AI Usage {} - {}", crate::update::current(), now.with_timezone(&Local).format("%Y-%m-%d %H:%M"))];
    for s in snaps.iter().filter(|s| !hidden.contains(&s.id)) {
        lines.extend(provider_lines(s, now));
    }
    lines.join("\n")
}

fn snapshot_json(snaps: &[ProviderSnapshot], only: Option<ProviderId>, now: DateTime<Utc>) -> Value {
    let mut providers = serde_json::Map::new();
    for s in snaps.iter().filter(|s| only.is_none_or(|o| o == s.id)) {
        let mut v = serde_json::to_value(s).unwrap_or(Value::Null);
        v["account"] = json!(s.account.as_deref().map(privacy::account));
        providers.insert(key(s.id).into(), v);
    }
    json!({
        "app": "JayOS AI Usage",
        "version": crate::update::current(),
        "generatedAt": now.to_rfc3339(),
        "providers": providers,
    })
}

fn fetch_once(only: Option<ProviderId>) -> Vec<ProviderSnapshot> {
    let handles: Vec<_> = jayos_core::providers::all()
        .into_iter()
        .filter(|p| only.is_none_or(|o| o == p.id()))
        .map(|mut p| std::thread::spawn(move || p.fetch(None)))
        .collect();
    handles.into_iter().filter_map(|h| h.join().ok()).collect()
}

pub fn run_json_cli(args: &[String]) -> i32 {
    attach_console();
    let at = args.iter().rposition(|a| a == "--provider" || a == "-p");
    let only = at.and_then(|i| crate::ui::settings::provider(&args.get(i + 1)?.to_ascii_lowercase()));
    if at.is_some() && only.is_none() {
        eprintln!("unknown provider; use one of: claude, codex, cursor, grok, deepseek, antigravity");
        return 2;
    }
    privacy::set_hidden(crate::ui::settings::Settings::load().hide_personal);
    let snaps = fetch_once(only);
    let v = snapshot_json(&snaps, only, Utc::now());
    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    0
}

pub fn attach_console() {
    use windows::Win32::System::Console::*;
    unsafe {
        let has = GetStdHandle(STD_OUTPUT_HANDLE).is_ok_and(|h| !h.is_invalid() && !h.0.is_null());
        if !has {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::window;
    use jayos_core::model::{LocalStats, Money};

    fn demo() -> Vec<ProviderSnapshot> {
        let mut c = ProviderSnapshot::new(ProviderId::Claude, ProviderStatus::Ok);
        c.windows = vec![window("5h", 15.0, 2), window("Week", 65.0, 60), window("Opus week", 82.0, 60)];
        c.account = Some("me@example.com".into());
        c.local = Some(LocalStats { today_tokens: 216_500, today_messages: 240, week_tokens: 3_483_567, total_tokens: 27_568_956, sessions: 26, ..Default::default() });
        let mut x = ProviderSnapshot::new(ProviderId::Codex, ProviderStatus::Ok);
        x.windows = vec![window("Week", 69.0, 38)];
        let mut d = ProviderSnapshot::new(ProviderId::DeepSeek, ProviderStatus::Ok);
        d.balance = Some(Money { amount: 25.88, currency: "CNY".into() });
        let g = ProviderSnapshot::new(ProviderId::Antigravity, ProviderStatus::NotInstalled);
        let k = ProviderSnapshot::new(ProviderId::Grok, ProviderStatus::SignedOut);
        vec![c, x, d, g, k]
    }

    #[test]
    fn stats_text_matches_the_old_shape() {
        let now = Utc::now();
        let text = stats_text(&demo(), &[ProviderId::Codex], now);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with(&format!("JayOS AI Usage {} - ", crate::update::current())));
        assert_eq!(lines[1], "Claude account: me@example.com");
        assert!(lines[2].starts_with("Claude 5-hour: 85% remaining (resets in 2h 2"), "{}", lines[2]);
        assert!(lines[3].starts_with("Claude weekly: 35% remaining (resets in 2d 12h"), "{}", lines[3]);
        assert!(lines[4].starts_with("Claude Opus: 18% remaining (82% used, resets in"), "{}", lines[4]);
        assert_eq!(lines[5], "Claude today: 216.5k tokens / 240 msgs");
        assert!(!text.contains("Codex"), "hidden");
        assert!(text.contains("DeepSeek balance: ¥25.88"));
        assert!(!text.contains("Antigravity"), "not installed");
        assert!(text.contains("Grok Bot: not signed in"));
    }

    #[test]
    fn json_snapshot_filters_by_provider() {
        let v = snapshot_json(&demo(), Some(ProviderId::DeepSeek), Utc::now());
        assert_eq!(v["providers"].as_object().unwrap().len(), 1);
        assert_eq!(v["providers"]["deepseek"]["balance"]["amount"], 25.88);
        let all = snapshot_json(&demo(), None, Utc::now());
        assert_eq!(all["providers"].as_object().unwrap().len(), 5);
        assert_eq!(all["providers"]["claude"]["windows"][0]["label"], "5h");
    }
}
