use chrono::{DateTime, Utc};
use jayos_core::model::{ProviderId, ProviderSnapshot, ProviderStatus, UsageWindow};

use crate::i18n::t;
use crate::insights::decorate;
use crate::insights::status::Incident;
use crate::state::Shared;
use crate::ui::settings::Settings;

mod burn;
mod model;
mod format;
mod providers;
mod mailbox;
mod card;

pub use burn::burn;
pub use model::*;
pub use format::*;
pub use providers::*;
pub use mailbox::*;
pub use card::*;

pub const GREY: u32 = 0x636366;
pub const WARN_PCT: f32 = 80.0;
pub const CRIT_PCT: f32 = 95.0;

impl View {
    pub fn from_state(st: &Shared, o: &Settings, incidents: &[Incident]) -> Self {
        let mut v = Self::from_snapshots(&st.snapshots, o, incidents, Utc::now());
        for c in v.cards.iter_mut().filter(|c| st.refreshing.contains(&c.id)) {
            c.pill = (t("Syncing"), PillKind::Syncing);
            v.syncing = true;
        }
        v
    }

    fn from_snapshots(snaps: &[ProviderSnapshot], o: &Settings, incidents: &[Incident], now: DateTime<Utc>) -> Self {
        let shown = snaps.iter().filter(|s| !matches!(s.status, ProviderStatus::NotInstalled) && !empty_sign_in(s));
        let cards = shown.map(|s| decorate(card_with(s, o, now), s, incidents, o, now)).collect();
        let syncing = snaps.iter().any(|s| matches!(s.status, ProviderStatus::Loading));
        View { cards, syncing, relay: None }
    }

    pub fn only_known(&mut self, snaps: &[ProviderSnapshot], known: &[ProviderId]) -> Option<Vec<ProviderId>> {
        let unknown = |s: &ProviderSnapshot| matches!(s.status, ProviderStatus::Loading) && s.fetched_at.is_none() && s.windows.is_empty();
        self.cards.retain(|c| known.contains(&c.id) || !snaps.iter().any(|s| s.id == c.id && unknown(s)));
        let done = !snaps.is_empty() && !snaps.iter().any(unknown);
        done.then(|| self.cards.iter().map(|c| c.id).collect())
    }
}

pub fn empty_sign_in(s: &ProviderSnapshot) -> bool {
    matches!(s.status, ProviderStatus::SignedOut) && s.windows.is_empty() && s.balance.is_none() && s.local.is_none()
}

pub fn window(label: &str, pct: f32, hours: i64) -> UsageWindow {
    UsageWindow { label: label.into(), used_pct: pct, resets_at: Some(Utc::now() + chrono::Duration::minutes(hours * 60 + 26)) }
}

#[cfg(test)]
mod start_tests {
    use super::*;
    use jayos_core::model::ProviderId::*;

    #[test]
    fn a_start_shows_only_what_was_there_last_time() {
        let load = |id| ProviderSnapshot::new(id, ProviderStatus::Loading);
        let view = |snaps: &[ProviderSnapshot]| View::from_snapshots(snaps, &Settings::default(), &[], Utc::now());
        let ids = |v: &View| v.cards.iter().map(|c| c.id).collect::<Vec<ProviderId>>();
        let mut snaps = vec![load(Claude), load(Grok), load(Antigravity)];
        let mut v = view(&snaps);
        assert_eq!(v.only_known(&snaps, &[Claude]), None, "not all have answered");
        assert_eq!(ids(&v), [Claude]);
        snaps[0].status = ProviderStatus::Ok;
        snaps[1].status = ProviderStatus::Ok;
        let mut v = view(&snaps);
        assert_eq!(v.only_known(&snaps, &[Claude]), None);
        assert_eq!(ids(&v), [Claude, Grok], "a new one shows as soon as it answers");
        snaps[2].status = ProviderStatus::NotInstalled;
        let mut v = view(&snaps);
        assert_eq!(v.only_known(&snaps, &[Claude]), Some(vec![Claude, Grok]));
    }
}
