use chrono::{DateTime, Local, Utc};
use jayos_core::model::{ProviderId, ProviderSnapshot, ProviderStatus};

use crate::i18n::{Lang, t_in};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chrome {
    Ok,
    Stale,
    Auth,
    Error,
    Unavailable,
    Syncing,
    Idle,
    Init,
}

impl Chrome {
    fn info(self) -> (u8, u32, &'static str) {
        match self {
            Chrome::Auth => (4, 0xFF453A, "Sign in"),
            Chrome::Error => (3, 0xFF453A, "Error"),
            Chrome::Stale => (2, 0xFF9F0A, "Stale"),
            Chrome::Ok => (1, 0x30D158, "Live"),
            Chrome::Idle => (0, 0xAEAEB2, "Signed in · idle"),
            Chrome::Unavailable => (0, 0x636366, "Not set up"),
            Chrome::Syncing => (0, 0x636366, "Syncing"),
            Chrome::Init => (0, 0x636366, "Loading"),
        }
    }

    pub fn dot(self) -> u32 {
        self.info().1
    }

    fn word(self) -> &'static str {
        self.info().2
    }
}

pub fn of(s: &ProviderSnapshot) -> Chrome {
    match &s.status {
        ProviderStatus::SignedOut => Chrome::Auth,
        ProviderStatus::Error(_) => Chrome::Error,
        ProviderStatus::Ok if s.stale => Chrome::Stale,
        ProviderStatus::Ok if s.windows.is_empty() && s.balance.is_none() && s.local.is_none() => Chrome::Idle,
        ProviderStatus::Ok => Chrome::Ok,
        ProviderStatus::NotInstalled => Chrome::Unavailable,
        ProviderStatus::Loading if s.fetched_at.is_some() => Chrome::Syncing,
        ProviderStatus::Loading => Chrome::Init,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub chrome: Chrome,
    pub last_fetch: Option<DateTime<Utc>>,
    pub needs_sign_in: bool,
}

impl Header {
    pub fn from_snapshots(snaps: &[ProviderSnapshot], hidden: &[ProviderId]) -> Self {
        let shown: Vec<(&ProviderSnapshot, Chrome)> = snaps
            .iter()
            .filter(|s| !hidden.contains(&s.id) && s.status != ProviderStatus::NotInstalled && !crate::view::empty_sign_in(s))
            .map(|s| (s, of(s)))
            .collect();
        let worst = shown.iter().rev().max_by_key(|(_, c)| c.info().0).map(|(_, c)| *c);
        let nothing = !snaps.is_empty() && !snaps.iter().any(|s| s.status == ProviderStatus::Loading);
        Header {
            chrome: worst.unwrap_or(if nothing { Chrome::Unavailable } else { Chrome::Init }),
            last_fetch: shown.iter().filter(|(s, _)| s.status == ProviderStatus::Ok).filter_map(|(s, _)| s.fetched_at).max(),
            needs_sign_in: shown.iter().any(|(_, c)| *c == Chrome::Auth),
        }
    }

    pub fn text(&self, l: Lang) -> String {
        let word = t_in(l, self.chrome.word());
        match (self.chrome, self.last_fetch) {
            (Chrome::Ok, Some(at)) => format!("{word} · {}", at.with_timezone(&Local).format("%H:%M")),
            _ => word,
        }
    }

    pub fn pill(&self, l: Lang) -> String {
        t_in(l, if self.needs_sign_in { "Sign in" } else { "Accounts" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn snap(id: ProviderId, st: ProviderStatus) -> ProviderSnapshot {
        let mut s = ProviderSnapshot::new(id, st);
        s.windows = vec![crate::view::window("5h", 10.0, 1)];
        s
    }

    #[test]
    fn worst_enabled_provider_wins() {
        let ok = snap(ProviderId::Claude, ProviderStatus::Ok);
        let err = snap(ProviderId::Codex, ProviderStatus::Error("x".into()));
        let out = snap(ProviderId::Cursor, ProviderStatus::SignedOut);
        let h = Header::from_snapshots(&[ok.clone(), err.clone(), out.clone()], &[]);
        assert_eq!(h.chrome, Chrome::Auth);
        assert!(h.needs_sign_in);
        let h = Header::from_snapshots(&[ok.clone(), err.clone(), out.clone()], &[ProviderId::Cursor]);
        assert_eq!(h.chrome, Chrome::Error);
        assert!(!h.needs_sign_in);
        let loading = ProviderSnapshot::new(ProviderId::Codex, ProviderStatus::Loading);
        assert_eq!(Header::from_snapshots(&[loading.clone(), ok.clone()], &[]).chrome, Chrome::Ok);
        assert_eq!(Header::from_snapshots(&[loading], &[]).chrome, Chrome::Init);
        assert_eq!(Header::from_snapshots(&[], &[]).chrome, Chrome::Init);
        let none = ProviderSnapshot::new(ProviderId::Codex, ProviderStatus::NotInstalled);
        assert_eq!(Header::from_snapshots(&[none], &[]).chrome, Chrome::Unavailable);
        let mut stale = ok.clone();
        stale.stale = true;
        assert_eq!(Header::from_snapshots(&[ok, stale], &[]).chrome, Chrome::Stale);
    }

    #[test]
    fn every_header_word_is_translated() {
        let words = [Chrome::Ok, Chrome::Stale, Chrome::Auth, Chrome::Error, Chrome::Unavailable, Chrome::Syncing, Chrome::Idle, Chrome::Init];
        for w in words.iter().map(|c| c.word()).chain(["Accounts", "AI Usage"]) {
            for l in [Lang::Zh, Lang::Ja, Lang::Fr, Lang::Ko] {
                assert_ne!(t_in(l, w), w, "{w} in {l:?}");
            }
        }
    }

    #[test]
    fn words_dots_and_clock() {
        let mut ok = snap(ProviderId::Claude, ProviderStatus::Ok);
        let at = Local.with_ymd_and_hms(2026, 12, 20, 9, 5, 0).unwrap().with_timezone(&Utc);
        ok.fetched_at = Some(at);
        let h = Header::from_snapshots(&[ok], &[]);
        assert_eq!(h.text(Lang::En), "Live · 09:05");
        assert_eq!(h.pill(Lang::En), "Accounts");
        assert_eq!(Chrome::Ok.dot(), 0x30D158);
        assert_eq!(Chrome::Stale.dot(), 0xFF9F0A);
        assert_eq!(Chrome::Auth.dot(), 0xFF453A);
        assert_eq!(Chrome::Idle.dot(), 0xAEAEB2);
        assert_eq!(Chrome::Init.dot(), 0x636366);
        let idle = ProviderSnapshot::new(ProviderId::Grok, ProviderStatus::Ok);
        assert_eq!(of(&idle), Chrome::Idle);
        let h = Header::from_snapshots(&[snap(ProviderId::Codex, ProviderStatus::SignedOut)], &[]);
        assert_eq!((h.text(Lang::En).as_str(), h.pill(Lang::En).as_str()), ("Sign in", "Sign in"));
        assert_eq!(h.pill(Lang::Zh), "需要登录");
        assert_eq!(crate::i18n::t_in(crate::i18n::Lang::Zh, Chrome::Idle.word()), "已登录 · 空闲");
    }
}
