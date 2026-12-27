use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};

use crate::details::Details;
use crate::model::{LocalStats, ProviderId, ProviderSnapshot, ProviderStatus, UsageWindow};

pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod cursor;
pub mod deepseek;
pub mod grok;
pub mod http;
pub mod util;

pub type Failure = (ProviderStatus, Option<String>);
pub type Fetched = Result<Option<DateTime<Utc>>, Failure>;

impl From<ProviderStatus> for Failure {
    fn from(status: ProviderStatus) -> Self {
        (status, None)
    }
}

pub trait Provider: Send {
    fn id(&self) -> ProviderId;
    fn every(&self) -> u64;
    fn read(&mut self, snap: &mut ProviderSnapshot, previous: Option<&ProviderSnapshot>) -> Fetched;

    fn logs(&self) -> Option<LocalStats> {
        match self.id() {
            ProviderId::Claude => crate::stats::claude(),
            ProviderId::Codex => crate::stats::codex(),
            _ => None,
        }
    }

    fn fetch(&mut self, previous: Option<&ProviderSnapshot>) -> ProviderSnapshot {
        let mut snap = ProviderSnapshot::new(self.id(), ProviderStatus::Ok);
        match self.read(&mut snap, previous) {
            Ok(at) => snap.fetched_at = at,
            Err(failure) => {
                (snap.status, snap.note) = failure;
                carry_over(&mut snap, previous);
            }
        }
        snap
    }
}

struct Stateless(ProviderId, u64, fn(&mut ProviderSnapshot, Option<&ProviderSnapshot>) -> Fetched);

impl Provider for Stateless {
    fn id(&self) -> ProviderId {
        self.0
    }

    fn every(&self) -> u64 {
        self.1
    }

    fn read(&mut self, snap: &mut ProviderSnapshot, previous: Option<&ProviderSnapshot>) -> Fetched {
        self.2(snap, previous)
    }
}

pub fn all() -> Vec<Box<dyn Provider>> {
    vec![
        Box::new(claude::Claude::default()),
        Box::new(Stateless(ProviderId::Codex, 180, codex::read)),
        Box::new(Stateless(ProviderId::Cursor, 300, cursor::read)),
        Box::new(Stateless(ProviderId::Grok, 300, grok::read)),
        Box::new(Stateless(ProviderId::DeepSeek, 180, deepseek::read)),
        Box::new(Stateless(ProviderId::Antigravity, 300, antigravity::read)),
    ]
}

fn carry_over(snap: &mut ProviderSnapshot, previous: Option<&ProviderSnapshot>) {
    let Some(prev) = previous.filter(|p| !p.windows.is_empty() || p.balance.is_some()) else { return };
    if snap.status == ProviderStatus::NotInstalled {
        return;
    }
    snap.windows = prev.windows.clone();
    snap.balance = prev.balance.clone();
    snap.plan = snap.plan.take().or_else(|| prev.plan.clone());
    snap.account = snap.account.take().or_else(|| prev.account.clone());
    snap.details = Details { deepseek: None, ..prev.details.clone() };
    snap.fetched_at = prev.fetched_at;
    snap.stale = true;
}

fn next_poll(every: u64, windows: &[UsageWindow], now: DateTime<Utc>) -> Duration {
    let resets = windows.iter().filter_map(|w| w.resets_at).map(|t| (t - now).num_seconds()).filter(|s| *s > 0);
    Duration::from_secs(resets.map(|s| (s as u64 + 20).max(60)).fold(every, u64::min))
}

pub struct Poller {
    pub rx: mpsc::Receiver<ProviderSnapshot>,
    wake: Vec<(ProviderId, mpsc::Sender<()>)>,
}

struct Job {
    provider: Box<dyn Provider>,
    due: Instant,
    last: Option<ProviderSnapshot>,
}

const NEXT_SLICE: Duration = Duration::from_millis(500);

impl Job {
    fn behind(&self) -> bool {
        self.last.as_ref().and_then(|s| s.local.as_ref()).is_some_and(|l| l.catching_up)
    }

    fn run(&mut self) -> ProviderSnapshot {
        let snap = match self.last.take() {
            Some(last) if self.due > Instant::now() => ProviderSnapshot { local: self.provider.logs(), ..last },
            last => {
                let mut snap = self.provider.fetch(last.as_ref());
                crate::details::enrich(&mut snap);
                self.due = Instant::now() + next_poll(self.provider.every(), &snap.windows, Utc::now());
                snap
            }
        };
        self.last = Some(snap.clone());
        snap
    }
}

impl Poller {
    pub fn start(providers: Vec<Box<dyn Provider>>, on_update: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let on_update = Arc::new(on_update);
        let start = |provider: Box<dyn Provider>| {
            let (id, (wake, asked)) = (provider.id(), mpsc::channel());
            let (tx, on_update) = (tx.clone(), on_update.clone());
            let mut job = Job { provider, due: Instant::now(), last: None };
            let poll = move || loop {
                if job.due <= Instant::now() || job.behind() {
                    if tx.send(job.run()).is_err() {
                        return;
                    }
                    on_update();
                }
                let longest = if job.behind() { NEXT_SLICE } else { Duration::from_secs(30) };
                match asked.recv_timeout(job.due.saturating_duration_since(Instant::now()).min(longest)) {
                    Ok(()) => {
                        asked.try_iter().for_each(drop);
                        job.due = Instant::now();
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            };
            std::thread::Builder::new().name(format!("jayos-{id:?}")).spawn(poll).expect("spawn poller");
            (id, wake)
        };
        Self { wake: providers.into_iter().map(start).collect(), rx }
    }

    pub fn refresh_now(&self, id: Option<ProviderId>) {
        for (_, wake) in self.wake.iter().filter(|w| id.is_none_or(|id| id == w.0)) {
            let _ = wake.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_reset_brings_the_next_poll_forward() {
        let now = Utc::now();
        let window = |secs: i64| UsageWindow { label: "5h".into(), used_pct: 88.0, resets_at: Some(now + chrono::Duration::seconds(secs)) };
        let next = |windows: &[UsageWindow]| next_poll(900, windows, now).as_secs();
        assert_eq!(next(&[window(120), window(86_400)]), 140);
        assert_eq!(next(&[window(10)]), 60);
        assert_eq!(next(&[window(-30), window(7200)]), 900);
        assert_eq!(next(&[UsageWindow { label: "Week".into(), used_pct: 1.0, resets_at: None }]), 900);
        assert_eq!(next_poll(180, &[window(600)], now).as_secs(), 180);
    }

    struct Slow(std::cell::Cell<u64>);

    impl Provider for Slow {
        fn id(&self) -> ProviderId {
            ProviderId::Codex
        }

        fn every(&self) -> u64 {
            900
        }

        fn logs(&self) -> Option<LocalStats> {
            self.0.set(self.0.get() + 1);
            Some(LocalStats { sessions: self.0.get(), catching_up: self.0.get() < 3, ..Default::default() })
        }

        fn read(&mut self, snap: &mut ProviderSnapshot, previous: Option<&ProviderSnapshot>) -> Fetched {
            assert!(previous.is_none(), "asked the service again");
            snap.local = self.logs();
            Err(ProviderStatus::NotInstalled.into())
        }
    }

    #[test]
    fn long_logs_are_read_on_without_asking_the_service_again() {
        let p = Poller::start(vec![Box::new(Slow(0.into()))], || {});
        let next = || p.rx.recv_timeout(Duration::from_secs(5)).unwrap().local.unwrap();
        let seen = [next(), next(), next()].map(|l| (l.sessions, l.catching_up));
        assert_eq!(seen, [(1, true), (2, true), (3, false)]);
        assert!(p.rx.recv_timeout(NEXT_SLICE * 2).is_err(), "stops when all is read");
    }

    #[test]
    fn a_slow_ai_does_not_hold_back_the_others() {
        fn slow(_: &mut ProviderSnapshot, _: Option<&ProviderSnapshot>) -> Fetched {
            std::thread::sleep(Duration::from_secs(2));
            Err(ProviderStatus::NotInstalled.into())
        }
        let quick = |_: &mut ProviderSnapshot, _: Option<&ProviderSnapshot>| Err(ProviderStatus::NotInstalled.into());
        let p = Poller::start(vec![Box::new(Stateless(ProviderId::Claude, 900, slow)), Box::new(Stateless(ProviderId::Codex, 900, quick))], || {});
        let next = || p.rx.recv_timeout(Duration::from_secs(1)).ok().map(|s| s.id);
        assert_eq!(next(), Some(ProviderId::Codex));
        p.refresh_now(Some(ProviderId::Codex));
        assert_eq!(next(), Some(ProviderId::Codex));
    }

    #[test]
    fn a_failure_keeps_the_last_numbers() {
        let mut prev = ProviderSnapshot::new(ProviderId::Codex, ProviderStatus::Ok);
        prev.add_window("5h", Some(40.0), None);
        let after = |read| Stateless(ProviderId::Codex, 180, read).fetch(Some(&prev));
        let out = after(|_, _| Err(ProviderStatus::SignedOut.into()));
        assert!(out.stale && out.status == ProviderStatus::SignedOut);
        assert_eq!(out.windows, prev.windows);
        let out = after(|_, _| Err(ProviderStatus::NotInstalled.into()));
        assert!(!out.stale && out.windows.is_empty());
    }
}
