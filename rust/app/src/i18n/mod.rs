use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

mod agentcore;
mod base;
mod cards;
mod guide;
mod lab;
mod insights;
mod look;
mod mail;
mod mailwiz;
mod pages;
mod requests;
mod settings;
mod setup;
mod sound;
mod views;

pub type Entry = (&'static str, &'static str, &'static str, &'static str, &'static str);

const TABLES: [&[Entry]; 15] =
    [base::T, cards::T, pages::T, requests::T, settings::T, insights::T, views::T, agentcore::T, look::T, mail::T, setup::T, guide::T, sound::T, mailwiz::T, lab::T];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Zh,
    Ja,
    Fr,
    Ko,
}

impl Lang {
    pub const ALL: [Lang; 5] = [Lang::En, Lang::Zh, Lang::Fr, Lang::Ja, Lang::Ko];

    fn names(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Lang::En => ("en", "en-us", "English"),
            Lang::Zh => ("zh", "zh-cn", "中文"),
            Lang::Ja => ("ja", "ja-jp", "日本語"),
            Lang::Fr => ("fr", "fr-fr", "Français"),
            Lang::Ko => ("ko", "ko-kr", "한국어"),
        }
    }

    pub fn code(self) -> &'static str {
        self.names().0
    }

    pub fn locale(self) -> &'static str {
        self.names().1
    }

    pub fn native_name(self) -> &'static str {
        self.names().2
    }

    pub fn from_code(c: &str) -> Lang {
        Lang::ALL.into_iter().find(|l| l.code() == c).unwrap_or_default()
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn set_lang(l: Lang) {
    #[cfg(test)]
    set_test_lang(Some(l));
    #[cfg(not(test))]
    LANG.store(l as u8, Ordering::Relaxed);
}

#[cfg(test)]
thread_local! {
    static TEST_LANG: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub fn set_test_lang(l: Option<Lang>) {
    TEST_LANG.with(|c| c.set(l));
}

pub fn lang() -> Lang {
    #[cfg(test)]
    if let Some(l) = TEST_LANG.with(|c| c.get()) {
        return l;
    }
    let l = LANG.load(Ordering::Relaxed);
    Lang::ALL.into_iter().find(|x| *x as u8 == l).unwrap_or_default()
}

static TABLE: LazyLock<HashMap<&'static str, Entry>> = LazyLock::new(|| TABLES.into_iter().flatten().map(|e| (e.0, *e)).collect());

pub fn t_in(l: Lang, en: &str) -> String {
    let found = if l == Lang::En { None } else { TABLE.get(en) };
    found.map_or(en, |e| [e.0, e.1, e.2, e.3, e.4][l as usize]).to_string()
}

pub fn t(en: &str) -> String {
    t_in(lang(), en)
}

pub fn tf(en: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut s = t(en);
    for (i, a) in args.iter().enumerate() {
        s = s.replace(&format!("{{{i}}}"), &a.to_string());
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_up_and_falls_back() {
        assert_eq!(t_in(Lang::Zh, "Weekly Limit"), "每周额度");
        assert_eq!(t_in(Lang::En, "Weekly Limit"), "Weekly Limit");
        assert_eq!(t_in(Lang::Ko, "no such text"), "no such text");
    }

    #[test]
    fn every_entry_is_complete() {
        for e in TABLES.into_iter().flatten() {
            assert!([e.0, e.1, e.2, e.3, e.4].iter().all(|s| !s.is_empty()), "{e:?}");
        }
    }
}
