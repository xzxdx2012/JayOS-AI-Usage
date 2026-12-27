use chrono::{DateTime, Utc};
use jayos_core::model::{ProviderId, ProviderSnapshot};
use jayos_core::pace::{self, Tone};
use jayos_core::status_page::Indicator;

use super::status::Incident;
use crate::i18n::{t, tf};
use crate::ui::settings::Settings;
use crate::view::{Card, Icon, IncidentLine, PaceMark, Part, fmt_tok, line, shown_pct, window_meta};

const GREEN: u32 = 0x30D158;
const YELLOW: u32 = 0xFFD60A;
const ORANGE: u32 = 0xFF9F0A;
const RED: u32 = 0xFF453A;
const BLUE: u32 = 0x0A84FF;
const EST: u32 = 0x636366;

fn mark_pace(c: &mut Card, s: &ProviderSnapshot, o: &Settings, now: DateTime<Utc>) {
    for (i, w) in s.windows.iter().enumerate() {
        let Some(p) = pace::pace(w, s.details.series(&w.label), now) else { continue };
        if let Some(r) = c.rows.iter_mut().find(|r| r.key == w.label) {
            let forecast = p.forecast();
            if p.delta > 0.0 && p.expected >= 2.0 && !r.limit && r.pill.is_none() {
                let shown = if forecast > 300.0 { "300+".into() } else { format!("{forecast:.0}") };
                r.pill = Some((tf("Projected {0}%", &[&shown]), ORANGE));
            }
            let color = match p.tone() {
                Tone::Good => GREEN,
                Tone::Watch => YELLOW,
                Tone::Bad => RED,
            };
            r.pace = Some(PaceMark { tick: shown_pct(p.expected, o.show_remaining && s.id != ProviderId::Cursor), color });
        }
        let short = window_meta(&w.label).2;
        let shown = |label: &str| !short.is_empty() && label == short || i == 0 && (label.is_empty() || s.id == ProviderId::Cursor);
        if p.tone() == Tone::Bad
            && let Some(m) = c.metrics.iter_mut().find(|m| shown(&m.0))
            && m.2 != RED
        {
            m.2 = ORANGE;
        }
    }
}

fn totals(s: &ProviderSnapshot) -> Option<String> {
    let money = |usd: f64| if usd >= 100.0 { format!("~${usd:.0}") } else { format!("~${usd:.2}") };
    let l = s.local.as_ref().filter(|l| !l.catching_up)?;
    let (today, week) = (fmt_tok(l.today_tokens), fmt_tok(l.week_tokens));
    Some(if matches!(s.id, ProviderId::Claude | ProviderId::Codex | ProviderId::DeepSeek) {
        tf("Today {0} · {1}   7 days {2} · {3}", &[&today, &money(l.today_cost_usd), &week, &money(l.week_cost_usd)])
    } else {
        tf("Today {0}   7 days {1}", &[&today, &week])
    })
}

fn incident_line(i: &Incident) -> IncidentLine {
    let color = match i.status.indicator {
        Indicator::Critical | Indicator::Major => RED,
        Indicator::Minor => YELLOW,
        Indicator::Maintenance | Indicator::None => BLUE,
    };
    let name = i.status.incident.as_ref().unwrap_or(&i.status.description);
    let text = if i.status.indicator == Indicator::Maintenance { "Maintenance: {0}" } else { "Incident: {0}" };
    IncidentLine { text: tf(text, &[name]), color, url: i.status.url.clone() }
}

pub fn decorate(mut c: Card, s: &ProviderSnapshot, incidents: &[Incident], o: &Settings, now: DateTime<Utc>) -> Card {
    if o.show_pace && !s.stale && s.id != ProviderId::DeepSeek {
        mark_pace(&mut c, s, o, now);
    }
    if o.show_totals
        && !c.compact
        && let Some(text) = totals(s)
    {
        let text = if o.show_provenance { format!("{text}  {}", t("est.")) } else { text };
        c.lines.push(line(text, 0x8E8E93, 10.5, false));
    }
    if o.show_provenance && matches!(s.id, ProviderId::Claude | ProviderId::Codex) {
        for st in c.stats.iter_mut().filter(|st| st.icon == Icon::Dollar && st.value.iter().any(|p| p.text != "--")) {
            st.value.push(Part { text: format!(" {}", t("est.")), strong: false, color: Some(EST) });
        }
    }
    if o.status_badges {
        c.incident = incidents.iter().find(|i| i.id == s.id).map(incident_line);
        c.dot = c.incident.as_ref().map(|i| i.color);
    }
    if s.id == ProviderId::DeepSeek && !jayos_core::pricing::deepseek_peak(now) {
        let off = t("Off-peak");
        c.tag = Some(c.tag.map_or(off.clone(), |tag| format!("{tag} · {off}")));
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, set_test_lang};
    use crate::view::card_with;
    use chrono::TimeZone;
    use jayos_core::model::{LocalStats, ProviderStatus};
    use jayos_core::status_page::PageStatus;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 21, 12, 0, 0).unwrap()
    }

    fn claude(used_5h: f32, secs_left: i64) -> ProviderSnapshot {
        let mut s = crate::snap(ProviderId::Claude, "5h", used_5h, now() + chrono::Duration::seconds(secs_left));
        s.local = Some(LocalStats {
            today_tokens: 216_500,
            week_tokens: 3_483_567,
            today_cost_usd: 3.1,
            week_cost_usd: 121.4,
            cost_usd: 32.4,
            ..Default::default()
        });
        s
    }

    fn build(s: &ProviderSnapshot, o: &Settings, inc: &[Incident]) -> Card {
        decorate(card_with(s, o, now()), s, inc, o, now())
    }

    #[test]
    fn pace_tick_text_and_readout() {
        set_test_lang(Some(Lang::En));
        let s = claude(70.0, 9000);
        let c = build(&s, &Settings::default(), &[]);
        let p = c.rows[0].pace.as_ref().unwrap();
        assert_eq!(p.tick, 50.0, "half the window: middle of the track");
        assert_eq!(p.color, RED);
        assert_eq!(c.rows[0].pill, Some(("Projected 140%".into(), ORANGE)));
        assert_eq!(c.metrics[0].2, ORANGE, "the notch readout follows the pace");
        let s = claude(10.0, 13500);
        let o = Settings { show_remaining: false, ..Default::default() };
        let c = build(&s, &o, &[]);
        let p = c.rows[0].pace.as_ref().unwrap();
        assert_eq!((p.tick, p.color), (25.0, GREEN));
        assert_eq!(c.rows[0].pill, None, "below the line");
        let pill = |used, left| build(&claude(used, left), &o, &[]).rows[0].pill.clone();
        assert_eq!(pill(50.0, 9000), None, "on the line");
        assert_eq!(pill(51.0, 9000), Some(("Projected 102%".into(), ORANGE)));
        assert_eq!(pill(40.0, 17_100), Some(("Projected 300+%".into(), ORANGE)));
        assert_eq!(pill(1.0, 17_900), None, "too early to tell");
        assert_eq!(c.metrics[0].2, GREEN);
        let c = build(&s, &Settings { show_pace: false, ..o }, &[]);
        assert!(c.rows[0].pace.is_none());
        set_test_lang(None);
    }

    #[test]
    fn cursors_tick_is_on_the_same_scale_as_its_bar() {
        let mut s = crate::snap(ProviderId::Cursor, "Plan", 96.0, now() + chrono::Duration::days(3));
        s.details.cursor = Some(jayos_core::details::CursorPlan { percent: Some(96.0), ..Default::default() });
        let row = &build(&s, &Settings::default(), &[]).rows[0];
        assert_eq!((row.bar, row.pace.as_ref().unwrap().tick), (Some(96.0), 90.0), "27 of 30 days, the bar shows what is used");
    }

    #[test]
    fn a_fast_day_below_the_line_is_not_called_out() {
        set_test_lang(Some(Lang::En));
        let mut s = claude(66.0, 23 * 3600);
        s.windows[0].label = "Week".into();
        let t = now().timestamp();
        s.details.history = vec![("Week".into(), (0..25).map(|i| (t - (24 - i) * 3600, 14.0 + i as f32 * 2.2)).collect())];
        let c = build(&s, &Settings::default(), &[]);
        assert_eq!((c.rows[0].pill.clone(), c.rows[0].pace.as_ref().unwrap().color), (None, GREEN));
        set_test_lang(None);
    }

    #[test]
    fn totals_provenance_incident_and_off_peak() {
        set_test_lang(Some(Lang::En));
        let s = claude(10.0, 9000);
        let inc = vec![Incident {
            id: ProviderId::Claude,
            status: PageStatus { indicator: Indicator::Major, description: "Major Outage".into(), incident: Some("API errors".into()), url: "https://stspg.io/x".into() },
        }];
        let c = build(&s, &Settings { show_totals: true, ..Default::default() }, &inc);
        assert_eq!(c.lines.last().unwrap().text, "Today 216.5k · ~$3.10   7 days 3.5M · ~$121  est.");
        let cost = c.stats.iter().find(|st| st.icon == Icon::Dollar).unwrap();
        assert_eq!(cost.value.last().unwrap().text, " est.");
        let account = c.stats.iter().find(|st| st.icon == Icon::Person).unwrap();
        assert!(account.value.iter().all(|p| p.text != " est."), "the account is not an estimate");
        let i = c.incident.as_ref().unwrap();
        assert_eq!((i.text.as_str(), i.color, i.url.as_str()), ("Incident: API errors", RED, "https://stspg.io/x"));
        assert_eq!(c.dot, Some(RED));
        let o = Settings { show_provenance: false, status_badges: false, ..Default::default() };
        let c2 = build(&s, &o, &inc);
        assert!(c2.incident.is_none() && c2.dot.is_none());
        assert!(c2.lines.len() < c.lines.len());
        let mut ds = ProviderSnapshot::new(ProviderId::DeepSeek, ProviderStatus::Ok);
        ds.local = Some(LocalStats { today_tokens: 1000, ..Default::default() });
        let c = build(&ds, &Settings::default(), &[]);
        assert_eq!(c.tag.as_deref(), Some("API · CNY · Off-peak"));
        set_test_lang(None);
    }
}
