use chrono::{DateTime, Utc};
use jayos_core::model::{ProviderId, ProviderSnapshot, ProviderStatus};

use crate::i18n::{t, tf};
use super::*;

#[cfg(test)]
pub fn card(s: &ProviderSnapshot, now: DateTime<Utc>) -> Card {
    card_with(s, &Settings::default(), now)
}

pub fn card_with(s: &ProviderSnapshot, o: &Settings, now: DateTime<Utc>) -> Card {
    let read_at = s.fetched_at.map(|t| clock(t, now)).unwrap_or_default();
    let stale = s.stale && s.id != ProviderId::DeepSeek;
    let stale_at = (stale && s.fetched_at.is_some()).then_some(read_at.as_str());
    let mut c = Card {
        id: s.id,
        tag: None,
        pill: status_pill(s),
        rows: Vec::new(),
        minis: Vec::new(),
        lines: Vec::new(),
        stats: Vec::new(),
        metrics: Vec::new(),
        main_pct: None,
        compact: o.compact,
        detail: String::new(),
        dim: if stale { 0.55 } else { 1.0 },
        readout_alpha: if s.stale { 0.65 } else { 1.0 },
        incident: None,
        dot: None,
    };
    let d = &s.details;

    if s.id == ProviderId::DeepSeek {
        deepseek_parts(s, o, now, &read_at, &mut c);
        c.tag = Some(format!("API · {}", s.balance.as_ref().map_or("CNY", |b| b.currency.as_str())));
        return c;
    }

    if s.id == ProviderId::Cursor {
        if let Some(p) = &d.cursor {
            cursor_parts(p, s, o, now, &mut c);
        }
    } else {
        c.rows.extend(s.windows.iter().map(|w| meter(w, d, o, now, stale_at)));
        c.rows.extend(d.unavailable.iter().map(|l| Row { sub: t("Unavailable"), bar: Some(0.0), color: 0x8E8E93, ..Row::window(l) }));
        for w in &s.windows {
            let short = window_meta(&w.label).2;
            if !short.is_empty() {
                c.readout(short, w.used_pct);
            }
        }
    }
    if c.metrics.is_empty()
        && let Some(w) = s.windows.first()
    {
        c.readout("", w.used_pct);
    }
    if let Some(cc) = &d.cloud_credit {
        c.rows.push(cloud_credit_row(cc, o, now));
    }
    c.rows.extend(d.overage.as_ref().map(|x| overage_row(d, x, o, now)));
    if s.id == ProviderId::Codex {
        c.rows.extend(d.credits.as_ref().and_then(|cr| codex_credit_row(cr, o)));
        c.minis.push(Mini {
            icon: Icon::Refresh,
            icon_color: 0x30D158,
            label: t("Resets"),
            value: d.resets_available.map_or("--".into(), |n| tf("{0} available", &[&n])),
            value_color: 0x30D158,
            big: true,
        });
    }
    if let (Some(b), ProviderId::Grok | ProviderId::Antigravity) = (&s.balance, s.id) {
        c.rows.push(Row { value: money(b), color: 0x30D158, ..Row::new("balance", Icon::Dollar, t("Balance")) });
        if s.windows.is_empty() {
            c.metrics.push((String::new(), money(b), 0x30D158));
        }
    }

    let problem = match &s.status {
        ProviderStatus::Error(m) if c.rows.is_empty() => Some(problem_text(m)),
        ProviderStatus::Loading if c.rows.is_empty() => Some(t("Reading usage…")),
        _ => None,
    };
    c.lines.extend(problem.map(|p| line(p, 0xA1A1A6, 12.0, false)));
    if s.status == ProviderStatus::SignedOut {
        c.lines.push(Line { link: true, ..line(t(s.note.as_deref().unwrap_or("Click to sign in")), 0x0A84FF, 13.0, false) });
    }
    if c.metrics.is_empty() {
        c.metrics.push((String::new(), "--".into(), GREY));
    }

    let version = (s.id != ProviderId::Antigravity).then(|| d.version.clone().unwrap_or("--".into()));
    let tag: Vec<String> = version.into_iter().chain(s.plan.as_deref().map(plan_label)).collect();
    c.tag = (!tag.is_empty()).then(|| tag.join(" · "));

    if o.compact {
        let named = |label: &str| s.windows.iter().find(|w| w.label == label);
        let on_demand = d.cursor.as_ref().and_then(|p| p.on_demand_used).filter(|x| *x > 0.0);
        c.detail = match (on_demand, stale_at, named("5h").or_else(|| named("Week")).or(s.windows.first())) {
            (Some(od), ..) => format!("${od:.2}"),
            (_, Some(a), _) => tf("as of {0}", &[&a]),
            (_, _, Some(w)) => reset_glyph(w.resets_at, now),
            _ => String::new(),
        };
    }

    if o.show_stats {
        c.stats = match s.id {
            ProviderId::Claude => {
                let mut stats = vec![account_stat(s)];
                stats.extend(usage_stats(s.local.as_ref()));
                stats
            }
            ProviderId::Codex => usage_stats(s.local.as_ref()),
            ProviderId::Cursor => cursor_stats(d.cursor.as_ref()),
            _ => generic_stats(s),
        };
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, set_test_lang};
    use jayos_core::details::{CloudCredit, Credits, CursorPlan, DeepSeekBudget, Overage, OverageState};
    use jayos_core::model::LocalStats;

    fn lang(l: Lang) {
        set_test_lang(Some(l));
    }

    fn used() -> Settings {
        Settings { show_remaining: false, ..Default::default() }
    }

    #[test]
    fn bands_and_countdowns_match_the_original() {
        let now = Utc::now();
        let left = |secs: i64| left_text(Some(now + chrono::Duration::seconds(secs)), now);
        let glyph = |secs: i64| reset_glyph(Some(now + chrono::Duration::seconds(secs)), now);
        lang(Lang::Zh);
        for (got, shown) in [
            (left(2 * 3600 + 6 * 60 + 5), "剩 2 小时 06 分"),
            (left(86400 + 14 * 3600 + 30), "剩 1 天 14 小时"),
            (left(30), "剩 1 分钟"),
            (left(-30), "即将重置"),
            (glyph(-30), "现在"),
            (problem_text("server error 503"), "服务器错误 503"),
            (problem_text("network unavailable"), "网络不可用"),
            (problem_text("HTTP 404"), "HTTP 404"),
        ] {
            assert_eq!(got, shown);
        }
        lang(Lang::En);
        for (got, shown) in [
            (left(4 * 3600 + 58 * 60 + 5), "4h 58m left"),
            (glyph(2 * 3600 + 5 * 60 + 5), "\u{21BA} 2h05m"),
            (glyph(30), "\u{21BA} 1m"),
            (fmt_tok(405_800), "405.8k"),
            (fmt_tok(4_300_000), "4.3M"),
            (thousands(1_234_567), "1,234,567"),
            (fmt_num(40_400), "40k"),
            (fmt_ds_tok(1_662_340), "1.66M"),
        ] {
            assert_eq!(got, shown);
        }
        assert_eq!([10.0, 60.0, 85.0].map(band), [0x30D158, 0xFFD60A, 0xFF453A]);
    }

    #[test]
    fn remaining_and_warning_words() {
        lang(Lang::En);
        assert_eq!([(30.0, true), (30.0, false), (120.0, true)].map(|(used, left)| shown_pct(used, left)), [70.0, 30.0, 0.0]);
        assert_eq!([79.9, 80.0, 95.0].map(sub_word), ["", "high", "critical!"]);
        let mut s = ProviderSnapshot::new(ProviderId::Claude, ProviderStatus::Ok);
        s.windows = vec![window("5h", 82.0, 2), window("Week", 100.0, 60), window("Opus week", 20.0, 60)];
        let c = card_with(&s, &Settings::default(), Utc::now());
        assert_eq!((c.rows[0].value.as_str(), c.rows[0].bar, c.rows[0].color), ("18%", Some(18.0), 0xFFD60A));
        assert_eq!((c.rows[0].word.as_str(), c.rows[1].word.as_str()), ("high", ""));
        assert_eq!([0, 1, 2].map(|i| c.rows[i].limit), [false, true, false]);
        let mut codex = ProviderSnapshot::new(ProviderId::Codex, ProviderStatus::Ok);
        codex.windows = vec![window("Week", 82.0, 60)];
        assert_eq!(card(&codex, Utc::now()).rows[0].word, "high");
        lang(Lang::Zh);
        let c = card_with(&s, &used(), Utc::now());
        assert_eq!((c.rows[0].value.as_str(), c.rows[0].word.as_str(), c.rows[0].label.as_str()), ("82%", "偏高", "5 小时会话"));
    }

    #[test]
    fn claude_card_rows_readout_and_stats() {
        lang(Lang::Zh);
        let mut s = ProviderSnapshot::new(ProviderId::Claude, ProviderStatus::Ok);
        s.windows = vec![window("5h", 15.0, 2), window("Week", 65.0, 60)];
        s.plan = Some("max".into());
        s.details.version = Some("2.1.0".into());
        s.details.unavailable = vec!["Opus week".into()];
        s.details.cloud_credit = Some(CloudCredit { left: 75.0, limit: 100.0, expires_at: None });
        s.details.overage = Some(Overage { used: 5.0, limit: Some(20.0), left: None, currency: "USD".into(), state: OverageState::On });
        s.local = Some(LocalStats { cost_usd: 32.4, in_tokens: 456, out_tokens: 98_900, sessions: 26, messages: 27_600_000, ..Default::default() });
        let c = card_with(&s, &used(), Utc::now());
        assert_eq!(c.rows[0].label, "5 小时会话");
        assert_eq!(c.rows[1].value, "65%");
        assert_eq!(c.rows[2].sub, "不可用");
        assert_eq!((c.rows[3].label.as_str(), c.rows[3].value.as_str()), ("云端剩余额度", "$25"));
        assert_eq!(c.metrics, vec![("5h".into(), "15%".into(), 0x30D158), ("W".into(), "65%".into(), 0xFFD60A)]);
        assert_eq!(c.main_pct, Some(15.0));
        assert_eq!(c.pill, ("正常".into(), PillKind::Ok));
        assert_eq!(c.tag.as_deref(), Some("2.1.0 · Max"));
        let labels: Vec<&str> = c.stats.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["账号", "预估费用", "Token", "今天", "夜间周末", "历史总计"]);
        let text = |i: usize| c.stats[i].value.iter().map(|p| p.text.as_str()).collect::<String>();
        assert!(text(1).ends_with(" 本周"), "{}", text(1));
        assert_eq!(text(2), "456 入 / 98.9k 出");
        assert_eq!(text(5), "26 个会话 27.6M 条消息");
        assert!(c.stats[1].value[0].strong && !c.stats[1].value[1].strong);
        assert_eq!((c.rows[4].label.as_str(), c.rows[4].value.as_str(), c.rows[4].sub.as_str(), c.rows[4].bar), ("额外额度", "$5.00", "共 $20.00", Some(25.0)));
        let extra = |left, limit, state, o: &Settings| {
            let r = overage_row(&s.details, &Overage { used: 20.0, limit, left, currency: "USD".into(), state }, o, Utc::now());
            (r.value, r.sub, r.bar)
        };
        let left = Settings { show_remaining: true, ..Default::default() };
        assert_eq!(extra(None, Some(40.0), OverageState::UsedUp, &used()), ("$20.00".into(), "已用完".into(), Some(100.0)));
        assert_eq!(extra(None, Some(40.0), OverageState::UsedUp, &left), ("$0.00".into(), "已用完".into(), Some(0.0)));
        assert_eq!(extra(None, Some(40.0), OverageState::Off, &used()), ("$20.00".into(), "关闭".into(), Some(50.0)));
        assert_eq!(extra(Some(5.0), Some(40.0), OverageState::On, &left), ("$5.00".into(), "共 $25.00".into(), Some(20.0)));
        assert_eq!(extra(None, None, OverageState::On, &used()), ("$20.00".into(), String::new(), None));
    }

    #[test]
    fn stale_dims_and_shows_the_read_time() {
        lang(Lang::En);
        let mut s = ProviderSnapshot::new(ProviderId::Claude, ProviderStatus::Error("x".into()));
        s.windows = vec![window("5h", 15.0, 2)];
        s.stale = true;
        let now = Utc::now();
        s.fetched_at = Some(now);
        let c = card_with(&s, &Settings::default(), now);
        assert_eq!(c.dim, 0.55);
        assert_eq!(c.readout_alpha, 0.65);
        assert!(c.rows[0].sub.starts_with("as of "));
        assert_eq!(c.pill.1, PillKind::Stale);
    }

    #[test]
    fn codex_credits_resets_and_catching_up() {
        lang(Lang::Zh);
        let mut s = ProviderSnapshot::new(ProviderId::Codex, ProviderStatus::Ok);
        s.windows = vec![window("Week", 69.0, 38)];
        s.details.credits = Some(Credits { balance: 1180.4, unlimited: false, reference: Some(2000.0) });
        s.details.resets_available = Some(2);
        s.local = Some(LocalStats { catching_up: true, ..Default::default() });
        let c = card_with(&s, &Settings::default(), Utc::now());
        let cr = &c.rows[1];
        assert_eq!((cr.value.as_str(), cr.sub.as_str()), ("1,180", "共 2,000"));
        assert_eq!(cr.color, band(41.0));
        assert_eq!(c.minis[0].value, "2 次可用");
        assert!(c.stats.iter().all(|s| s.value[0].text == "--"));
        s.details.credits = Some(Credits { balance: 0.0, unlimited: true, reference: None });
        let c = card_with(&s, &Settings::default(), Utc::now());
        assert_eq!((c.rows[1].value.as_str(), c.rows[1].sub.as_str()), ("\u{221E}", "不限量"));
    }

    #[test]
    fn cursor_card() {
        lang(Lang::En);
        let mut s = ProviderSnapshot::new(ProviderId::Cursor, ProviderStatus::Ok);
        s.windows = vec![window("Plan", 100.0, 200)];
        s.details.cursor = Some(CursorPlan {
            percent: Some(112.0),
            api_percent: Some(12.0),
            on_demand_enabled: Some(true),
            on_demand_used: Some(2.5),
            ..Default::default()
        });
        let c = card_with(&s, &Settings::default(), Utc::now());
        assert_eq!((c.rows[0].value.as_str(), c.rows[0].pill.clone()), ("100%", Some(("over".into(), 0xFF9F0A))));
        assert_eq!(c.metrics[0].0, "Mo");
        assert_eq!((c.minis[1].value.as_str(), c.minis[1].value_color), ("$2.50", 0xFF9F0A));
        assert_eq!(c.stats[0].value[0].text, "--");
    }

    #[test]
    fn deepseek_by_top_up_band() {
        lang(Lang::Zh);
        let mut s = ProviderSnapshot::new(ProviderId::DeepSeek, ProviderStatus::Ok);
        s.details.deepseek = Some(DeepSeekBudget {
            remaining: 10.0,
            total: 50.0,
            used: 40.0,
            used_pct: 80.0,
            topped_up: Some(8.0),
            granted: Some(2.0),
            stale: false,
        });
        s.local = Some(LocalStats { today_tokens: 405_800, today_messages: 12, messages: 300, sessions: 4, total_tokens: 1_662_340, ..Default::default() });
        s.fetched_at = Some(Utc::now());
        let c = card_with(&s, &Settings::default(), Utc::now());
        assert_eq!(c.metrics[0], (String::new(), "¥10.00".into(), 0xFFD60A));
        assert_eq!(c.rows[0].color, 0xFFD60A);
        assert_eq!(c.rows[0].bar, Some(20.0));
        assert_eq!(c.lines[0].text, "本次充值已用 80%（¥40.00）");
        assert_eq!(c.lines[1].text, "今日  405.8K tokens · 12 次请求");
        assert_eq!(c.lines[2].text, "充值 ¥8.00 · 赠送 ¥2.00");
        assert_eq!(c.lines.len(), 3);
        assert_eq!(c.pill, ("实时".into(), PillKind::Neutral(0xFFD60A)));
        assert_eq!(c.stats[0].value[0].text, "¥40.00");
        s.details.deepseek = None;
        let c = card_with(&s, &Settings::default(), Utc::now());
        assert!(c.lines.iter().any(|l| l.link && !l.text.contains("API")));
        assert_eq!(c.pill.0, "未连接");
    }

    #[test]
    fn options_hide_stats_and_compact() {
        lang(Lang::En);
        let mut s = ProviderSnapshot::new(ProviderId::Claude, ProviderStatus::Ok);
        s.windows = vec![window("5h", 15.0, 2)];
        let o = Settings { show_stats: false, compact: true, ..Default::default() };
        let c = card_with(&s, &o, Utc::now());
        assert!(c.stats.is_empty());
        assert!(c.compact);
        assert!(c.detail.starts_with('\u{21BA}'));
        assert_eq!(c.rows[0].short, "5-HOUR");
    }

    #[test]
    fn not_installed_is_hidden() {
        lang(Lang::En);
        let mut signed_out = ProviderSnapshot::new(ProviderId::Claude, ProviderStatus::SignedOut);
        signed_out.local = Some(LocalStats::default());
        let snaps = [
            signed_out,
            ProviderSnapshot::new(ProviderId::Antigravity, ProviderStatus::NotInstalled),
            ProviderSnapshot::new(ProviderId::Grok, ProviderStatus::SignedOut),
        ];
        let v = View::from_snapshots(&snaps, &Settings::default(), &[], Utc::now());
        assert_eq!(v.cards.len(), 1);
        assert_eq!(v.cards[0].pill.1, PillKind::SignIn);
    }
}
