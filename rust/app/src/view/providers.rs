use chrono::{DateTime, Local, Utc};
use jayos_core::details::{CloudCredit, Credits, CursorPlan, Details, Overage, OverageState};
use jayos_core::model::{LocalStats, ProviderId, ProviderSnapshot, ProviderStatus, UsageWindow};

use crate::i18n::{t, tf};
use super::*;

pub fn provider_name(id: ProviderId) -> &'static str {
    match id {
        ProviderId::DeepSeek => "DeepSeek Harness",
        ProviderId::Claude => "Claude",
        ProviderId::Codex => "Codex",
        ProviderId::Cursor => "Cursor",
        ProviderId::Grok => "Grok Bot",
        ProviderId::Antigravity => "Antigravity",
    }
}

pub fn window_name(label: &str) -> String {
    window_meta(label).0
}

pub fn window_meta(label: &str) -> (String, Icon, &'static str, String, u32) {
    match label {
        "5h" => (t("5-Hour Session"), Icon::Clock, "5h", t("5-HOUR"), 0x38BDF8),
        "Week" => (t("Weekly Limit"), Icon::Calendar, "W", t("WEEKLY"), 0xFB923C),
        "Month" => (t("Monthly Limit"), Icon::Calendar, "Mo", t("MONTHLY"), 0x34D399),
        "Fable week" => (t("Fable Weekly"), Icon::Database, "", t("FABLE"), 0xC084FC),
        "Opus week" => (t("Opus Weekly"), Icon::Bolt, "", t("OPUS"), 0xFDE047),
        l if l.ends_with(" week") => {
            let name = &l[..l.len() - 5];
            (tf("{0} Weekly", &[&name]), Icon::Database, "", name.to_uppercase(), 0xC084FC)
        }
        l => (l.to_string(), Icon::Bars, "", l.to_uppercase(), 0x38BDF8),
    }
}

pub(super) fn plan_label(plan: &str) -> String {
    let p = plan.replace(['_', '-'], " ");
    p.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .replace("Prolite", "Pro Lite")
}

pub fn money(m: &jayos_core::model::Money) -> String {
    match m.currency.as_str() {
        "credits" => format!("{:.2}", m.amount),
        "CNY" => format!("¥{:.2}", m.amount),
        "USD" => format!("${:.2}", m.amount),
        c => format!("{:.2} {c}", m.amount),
    }
}

pub(super) fn currency_symbol(c: &str) -> String {
    match c {
        "USD" => "$".into(),
        "CNY" => "¥".into(),
        c => format!("{c} "),
    }
}

fn part(t: impl Into<String>, strong: bool) -> Part {
    Part { text: t.into(), strong, color: None }
}

pub fn two_tone(text: &str) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    for (i, w) in text.split_whitespace().enumerate() {
        let core = w.trim_start_matches(['~', '$', '¥']);
        let numeric = core.starts_with(|c: char| c.is_ascii_digit())
            && core.trim_end_matches(['k', 'K', 'M', 'B', 'G', '%']).chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',');
        let shown = if numeric { w.to_string() } else { t(w) };
        let text = if i == 0 { shown } else { format!(" {shown}") };
        match out.last_mut() {
            Some(p) if p.strong == numeric => p.text.push_str(&text),
            _ => out.push(part(text, numeric)),
        }
    }
    out
}

pub(super) fn tinted(text: String, color: u32) -> Vec<Part> {
    vec![Part { text, strong: false, color: Some(color) }]
}

fn dash() -> Vec<Part> {
    vec![part("--", false)]
}

fn mini(icon: Icon, label: &str, value: String, value_color: u32) -> Mini {
    Mini { icon, icon_color: 0x8E8E93, label: t(label), value, value_color, big: false }
}

pub(super) fn stat(icon: Icon, color: u32, label: &str, value: Vec<Part>) -> Stat {
    Stat { icon, color, label: t(label), value }
}

pub(super) fn status_pill(s: &ProviderSnapshot) -> (String, PillKind) {
    let (word, kind) = match &s.status {
        ProviderStatus::Loading => ("Loading", PillKind::Loading),
        ProviderStatus::Ok if s.stale => ("Stale", PillKind::Stale),
        ProviderStatus::Ok => ("Active", PillKind::Ok),
        ProviderStatus::SignedOut => ("Sign in", PillKind::SignIn),
        ProviderStatus::NotInstalled => ("Not set up", PillKind::NotSetUp),
        ProviderStatus::Error(_) if s.stale || !s.windows.is_empty() => ("Stale", PillKind::Stale),
        ProviderStatus::Error(_) => ("Error", PillKind::Problem),
    };
    (t(word), kind)
}

pub(super) fn clock(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let (at, now) = (at.with_timezone(&Local), now.with_timezone(&Local));
    at.format(if at.date_naive() == now.date_naive() { "%H:%M" } else { "%m-%d %H:%M" }).to_string()
}

fn curve(d: &Details, label: &str, o: &Settings, now: DateTime<Utc>) -> Vec<f32> {
    if o.show_graph { burn(d.series(label), now.timestamp()) } else { Vec::new() }
}

pub(super) fn meter(w: &UsageWindow, d: &Details, o: &Settings, now: DateTime<Utc>, stale_at: Option<&str>) -> Row {
    let u = w.used_pct;
    let limit = u >= 100.0;
    Row {
        value: format!("{:.0}%", shown_pct(u, o.show_remaining)),
        sub: stale_at.map_or_else(|| left_text(w.resets_at, now), |a| tf("as of {0}", &[&a])),
        limit,
        word: if limit { String::new() } else { t(sub_word(u)) },
        spark: curve(d, &w.label, o, now),
        ..Row::window(&w.label).gauge(u, o)
    }
}

pub(super) fn usage_stats(l: Option<&LocalStats>) -> Vec<Stat> {
    let live = l.filter(|l| !l.catching_up);
    let v = |f: fn(&LocalStats) -> String| live.map_or_else(dash, |l| two_tone(&f(l)));
    vec![
        stat(Icon::Dollar, 0xFFD60A, "Est. Cost", v(|l| format!("~${} week", thousands(l.week_cost_usd.round() as i64)))),
        stat(Icon::Database, 0x64D2FF, "Tokens", v(|l| format!("{} in / {} out", fmt_tok(l.in_tokens), fmt_tok(l.out_tokens)))),
        stat(Icon::Bars, 0x30D158, "Today", v(|l| format!("{} tok {} msgs", fmt_tok(l.today_tokens), l.today_messages))),
        stat(Icon::Moon, 0xFF9F0A, "After Hrs", v(|l| format!("{} tok {} msgs", fmt_tok(l.today_after_hours_tokens), l.today_after_hours_messages))),
        stat(Icon::Chat, 0xFF6961, "Lifetime", v(|l| format!("{} sessions {} msgs", l.sessions, fmt_tok(l.messages)))),
    ]
}

pub(super) fn generic_stats(s: &ProviderSnapshot) -> Vec<Stat> {
    let mut st = Vec::new();
    if s.account.is_some() {
        st.push(account_stat(s));
    }
    if let Some(p) = &s.plan {
        st.push(stat(Icon::Tag, 0xBF5AF2, "Plan", vec![part(plan_label(p), true)]));
    }
    if let Some(l) = &s.local {
        st.push(stat(Icon::Bars, 0x30D158, "Today", two_tone(&format!("{} tok {} msgs", fmt_tok(l.today_tokens), l.today_messages))));
        st.push(stat(Icon::Database, 0x64D2FF, "This week", two_tone(&format!("{} tok", fmt_tok(l.week_tokens)))));
        st.push(stat(Icon::Chat, 0xFF6961, "Lifetime", two_tone(&format!("{} sessions {} tok", l.sessions, fmt_tok(l.total_tokens)))));
    }
    st
}

pub(super) fn account_stat(s: &ProviderSnapshot) -> Stat {
    let value = match (&s.account, &s.status) {
        (Some(a), _) => tinted(crate::insights::privacy::account(a), 0xEDEDF0),
        (_, ProviderStatus::SignedOut) => tinted(t("Not signed in"), 0x98989D),
        _ => tinted("--".into(), 0x98989D),
    };
    stat(Icon::Person, 0x30D158, "Account", value)
}

fn credit(r: Row, left: f64, total: f64, o: &Settings) -> (Row, f64) {
    let share = if total > 0.0 { (left / total).clamp(0.0, 1.0) } else { 0.0 };
    let used = ((1.0 - share) * 100.0) as f32;
    let amount = if o.show_remaining { left } else { (total - left).max(0.0) };
    (Row { fill: Fill::Band(used), short_color: band(used), ..r.gauge(used, o) }, amount)
}

pub(super) fn cloud_credit_row(c: &CloudCredit, o: &Settings, now: DateTime<Utc>) -> Row {
    let (r, amount) = credit(Row::new("cloud_credit", Icon::Dollar, t("Cloud credit")), c.left, c.limit, o);
    Row { value: format!("${}", thousands(amount.round() as i64)), sub: left_text(c.expires_at, now), short: t("CREDIT"), ..r }
}

pub(super) fn overage_row(d: &Details, x: &Overage, o: &Settings, now: DateTime<Utc>) -> Row {
    let money = |v: f64| format!("{}{v:.2}", currency_symbol(&x.currency));
    let r = Row { short: t("CREDITS"), spark: curve(d, "extra", o, now), spark_color: 0x34D399, ..Row::new("extra", Icon::Dollar, t("Extra usage")) };
    let left = match x.state {
        OverageState::UsedUp => Some(0.0),
        _ => x.left.or(x.limit.map(|l| (l - x.used).max(0.0))),
    };
    let total = left.map(|l| l + x.used);
    let sub = match (x.state, total) {
        (OverageState::UsedUp, _) => t("Used up"),
        (OverageState::Off, _) => t("Off"),
        (_, Some(all)) => tf("of {0}", &[&money(all)]),
        _ => String::new(),
    };
    let (r, amount) = match (left, total) {
        (Some(left), Some(total)) => credit(r, left, total, o),
        _ => (r, x.used),
    };
    Row { value: money(amount), sub, ..r }
}

pub(super) fn codex_credit_row(c: &Credits, o: &Settings) -> Option<Row> {
    let r = Row { short: t("CREDITS"), ..Row::new("credits", Icon::Dollar, t("Credits")) };
    if c.unlimited {
        return Some(Row { value: "\u{221E}".into(), sub: t("Unlimited"), bar: Some(100.0), fill: Fill::Band(0.0), color: 0x30D158, ..r });
    }
    if c.balance <= 0.0 {
        return None;
    }
    let reference = c.reference.unwrap_or(c.balance);
    let (r, amount) = credit(r, c.balance, reference, o);
    Some(Row { value: thousands(amount.floor() as i64), sub: tf("of {0}", &[&thousands(reference.round() as i64)]), ..r })
}

pub(super) fn cursor_parts(p: &CursorPlan, s: &ProviderSnapshot, o: &Settings, now: DateTime<Utc>, c: &mut Card) {
    let w = s.windows.first();
    let mut r = Row {
        short: t("MODELS"),
        short_color: 0x34D399,
        spark_color: 0x34D399,
        bar: Some(0.0),
        sub: w.map(|w| left_text(w.resets_at, now)).unwrap_or_default(),
        spark: w.map(|w| curve(&s.details, &w.label, o, now)).unwrap_or_default(),
        ..Row::new("Plan", Icon::Layers, t("Models"))
    };
    if let Some(exact) = p.bar_percent() {
        let pct = exact.round() as f32;
        r.value = format!("{pct:.0}%");
        r.color = band(pct);
        r.bar = Some(pct);
        r.fill = Fill::Spectrum(if p.over() { 100.0 } else { pct });
        r.pill = p.over().then(|| (t("over"), 0xFF9F0A));
        r.word = p.count_text().unwrap_or_default();
        c.metrics.push(("Mo".into(), r.value.clone(), band(exact as f32)));
        c.main_pct = Some(exact as f32);
    }
    c.rows.push(r);
    c.minis.push(mini(Icon::Layers, "Other models", p.api_percent.map_or("--".into(), |a| format!("{a:.0}%")), 0xEDEDF0));
    let (value, color) = match (&s.status, p.on_demand_enabled, p.on_demand_used) {
        (ProviderStatus::SignedOut, ..) => (t("Not signed in"), 0x98989D),
        (_, Some(false), _) => (t("Off"), 0x8E8E93),
        (_, _, Some(d)) => (format!("${d:.2}"), if d > 0.0 { 0xFF9F0A } else { 0x8E8E93 }),
        _ => ("--".into(), 0x8E8E93),
    };
    c.minis.push(mini(Icon::Dollar, "On-demand", value, color));
}

pub(super) fn cursor_stats(p: Option<&CursorPlan>) -> Vec<Stat> {
    let a = p.and_then(|p| p.analytics.as_ref());
    let v = |n: Option<u64>, unit: &str| n.map_or_else(dash, |n| two_tone(&format!("{} {unit}", fmt_num(n))));
    let model = a.and_then(|a| {
        let m = a.top_model.as_ref()?.replace("claude-", "cl-").replace("composer-", "cmp-").replace("-latest", "");
        Some(tinted(format!("{m} ({}%)", a.top_pct), 0xEDEDF0))
    });
    vec![
        stat(Icon::Bolt, 0xFFD60A, "Edits", v(a.and_then(|a| a.edits_30d), "(30d)")),
        stat(Icon::Bars, 0x30D158, "Today", v(a.and_then(|a| a.edits_today), "edits")),
        stat(Icon::Layers, 0x8E8E93, "Model", model.unwrap_or_else(dash)),
        stat(Icon::List, 0x64D2FF, "Lines", v(a.and_then(|a| a.lines), "lines")),
    ]
}

pub(super) fn deepseek_parts(s: &ProviderSnapshot, o: &Settings, now: DateTime<Utc>, read_at: &str, c: &mut Card) {
    let budget = s.details.deepseek.as_ref();
    let sym = currency_symbol(s.balance.as_ref().map_or("CNY", |b| b.currency.as_str()));
    let l = s.local.as_ref();
    let row = Row { short: t("BALANCE"), ..Row::new("budget", Icon::Dollar, t("Balance left")) };
    let today = l.map_or_else(|| t("Today --"), |l| tf("Today  {0} tokens · {1} requests", &[&fmt_ds_tok(l.today_tokens), &l.today_messages]));
    let total = l.map(|l| tf("Total  {0} tokens", &[&fmt_ds_tok(l.total_tokens)]));
    if let Some(b) = budget {
        let u = b.used_pct as f32;
        let value = format!("{sym}{:.2}", b.remaining);
        c.metrics.push((String::new(), value.clone(), band(u)));
        c.main_pct = Some(u);
        c.rows.push(Row { value, short_color: band(u), spark: curve(&s.details, "budget", o, now), ..row.gauge(u, o) });
        let third = match (b.topped_up, b.granted) {
            (Some(tu), Some(g)) => tf("Topped up {0} · Granted {1}", &[&format!("{sym}{tu:.2}"), &format!("{sym}{g:.2}")]),
            _ => total.unwrap_or_default(),
        };
        c.lines = vec![
            line(tf("Top-up used {0}% ({1})", &[&format!("{u:.0}"), &format!("{sym}{:.2}", b.used)]), 0xA1A1A6, 11.0, false),
            line(today, 0xF5F5F7, 13.0, true),
            line(third, 0x8E8E93, 11.0, false),
        ];
        c.lines.extend(b.stale.then(|| line(tf("as of {0}", &[&read_at]), 0x8E8E93, 11.0, false)));
        c.pill = if b.stale { (t("Last read"), PillKind::Neutral(0xFF9F0A)) } else { (t("Live"), PillKind::Neutral(band(u))) };
    } else {
        c.rows.push(Row { value: "¥ --".into(), color: 0x8E8E93, bar: Some(0.0), ..row });
        let hint = match s.note.as_deref() {
            None | Some("DeepSeek sign-in expired") => t("Sign in to DeepSeek to show the balance"),
            Some(n) => problem_text(n),
        };
        c.lines = vec![
            line(today, 0xA1A1A6, 11.0, false),
            line(total.unwrap_or_else(|| t("Total --")), 0xF5F5F7, 13.0, true),
            Line { link: true, ..line(hint, 0x0A84FF, 11.0, false) },
        ];
        c.pill = (t("Not connected"), PillKind::Neutral(0x8E8E93));
        c.metrics.push((String::new(), "¥--".into(), 0x8E8E93));
    }
    if o.show_stats {
        let bold = |v: Option<String>| v.map_or_else(dash, |v| vec![part(v, true)]);
        c.stats = vec![
            stat(Icon::Dollar, 0xFFD60A, "Spent", bold(budget.filter(|b| b.used > 0.004).map(|b| format!("{sym}{:.2}", b.used)))),
            stat(Icon::Database, 0x64D2FF, "Tokens", bold(l.map(|l| fmt_ds_tok(l.total_tokens)))),
            stat(Icon::Bars, 0x30D158, "Requests", bold(l.map(|l| l.messages.to_string()))),
            stat(Icon::Chat, 0xFF453A, "Sessions", bold(l.map(|l| l.sessions.to_string()))),
            stat(Icon::Info, 0xBF5AF2, "Model", bold(Some("deepseek-flash".into()))),
        ];
    }
}
