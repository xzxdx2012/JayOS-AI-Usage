use serde::{Deserialize, Serialize};
use super::DeepSeekBudget;
use crate::providers::util::Saved;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct CodexCredit {
    peak: Option<f64>,
    last: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct DeepSeekPeak {
    peak: f64,
    last: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    codex: CodexCredit,
    deepseek: DeepSeekPeak,
}

fn nice_reference(peak: f64) -> f64 {
    for step in [1000.0, 500.0, 100.0, 50.0, 10.0] {
        let nice = (peak / step).ceil() * step;
        if nice > 0.0 && (nice - peak) / nice <= 0.01 {
            return nice;
        }
    }
    peak
}

fn codex_step(st: &mut CodexCredit, balance: f64, unlimited: bool) -> Option<f64> {
    if unlimited {
        return None;
    }
    if balance <= 0.0 {
        *st = CodexCredit::default();
        return None;
    }
    let top_up = st.last.is_some_and(|l| balance > l + 0.5);
    if top_up || st.last.is_none() || st.peak.is_none() {
        st.peak = Some(balance);
    }
    st.peak = st.peak.map(|p| p.max(balance));
    if st.last.is_none_or(|l| (balance - l).abs() >= 0.5) {
        st.last = Some(balance);
    }
    st.peak.map(nice_reference)
}

fn deepseek_step(st: &mut DeepSeekPeak, balance: f64, live: bool) -> (f64, f64, f64) {
    if live {
        let jumped = st.last.is_some_and(|l| balance > l + 0.5);
        if st.peak <= 0.0 || balance > st.peak || jumped {
            st.peak = balance;
        }
        st.last = Some(balance);
    }
    let total = st.peak.max(balance).max(0.01);
    let used = (total - balance).max(0.0);
    (total, used, 100.0 * used / total)
}

fn with_store<R>(f: impl FnOnce(&mut Store) -> R) -> R {
    static TOPUP: Saved<Store> = Saved::new("topup.json");
    TOPUP.with(|st| {
        let before = st.clone();
        let r = f(st);
        (*st != before, r)
    })
}

pub fn codex_reference(balance: f64, unlimited: bool) -> Option<f64> {
    with_store(|s| codex_step(&mut s.codex, balance, unlimited))
}

pub fn deepseek_budget(balance: f64, live: bool, split: Option<(f64, f64)>) -> DeepSeekBudget {
    let (total, used, used_pct) = with_store(|s| deepseek_step(&mut s.deepseek, balance, live));
    DeepSeekBudget {
        remaining: balance,
        total,
        used,
        used_pct,
        topped_up: split.map(|s| s.0),
        granted: split.map(|s| s.1),
        stale: !live,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_rule() {
        assert_eq!(nice_reference(1995.0), 2000.0);
        assert_eq!(nice_reference(996.0), 1000.0);
        assert_eq!(nice_reference(49.6), 50.0);
        assert_eq!(nice_reference(9.95), 10.0);
        assert_eq!(nice_reference(1234.5), 1240.0);
        assert_eq!(nice_reference(123.0), 123.0);
        assert_eq!(nice_reference(37.0), 37.0);
    }

    #[test]
    fn codex_peak_follows_top_ups() {
        let mut st = CodexCredit::default();
        assert_eq!(codex_step(&mut st, 995.0, false), Some(1000.0));
        assert_eq!(codex_step(&mut st, 600.0, false), Some(1000.0));
        assert_eq!(st.last, Some(600.0));
        codex_step(&mut st, 600.3, false);
        assert_eq!(st.last, Some(600.0));
        assert_eq!(codex_step(&mut st, 1100.0, false), Some(1100.0));
        assert_eq!(codex_step(&mut st, 0.0, true), None);
        assert_eq!(st.peak, Some(1100.0));
        assert_eq!(codex_step(&mut st, 0.0, false), None);
        assert_eq!(st, CodexCredit::default());
    }

    #[test]
    fn deepseek_top_up_tracking() {
        let mut st = DeepSeekPeak::default();
        let (total, used, pct) = deepseek_step(&mut st, 50.0, true);
        assert_eq!((total, used, pct), (50.0, 0.0, 0.0));
        let (total, used, pct) = deepseek_step(&mut st, 40.0, true);
        assert_eq!((total, used), (50.0, 10.0));
        assert!((pct - 20.0).abs() < 1e-9);
        let (total, _, _) = deepseek_step(&mut st, 40.3, true);
        assert_eq!(total, 50.0);
        let (total, used, _) = deepseek_step(&mut st, 45.0, true);
        assert_eq!((total, used), (45.0, 0.0));
        let (total, used, _) = deepseek_step(&mut st, 30.0, false);
        assert_eq!((total, used), (45.0, 15.0));
        assert_eq!(st.last, Some(45.0));
    }
}
