use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use chrono::{Datelike, Timelike};
use serde::{Deserialize, Serialize};

use super::*;
use crate::providers::util::{Saved, hash_of};

pub(super) static STORE: Saved<Store> = Saved::new("stats-v1.json");

#[derive(Default, Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub(crate) struct Day {
    #[serde(rename = "t")]
    pub(crate) tokens: u64,
    #[serde(rename = "m")]
    pub(crate) messages: u64,
    #[serde(rename = "i")]
    pub(crate) input: u64,
    #[serde(rename = "o")]
    pub(crate) output: u64,
    #[serde(rename = "c")]
    pub(crate) cost: f64,
    #[serde(rename = "am")]
    pub(crate) after_hours_messages: u64,
    #[serde(rename = "at")]
    pub(crate) after_hours_tokens: u64,
    #[serde(rename = "mm", skip_serializing_if = "Vec::is_empty")]
    pub(crate) models: Vec<ModelCell>,
}

#[derive(Default, Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub(crate) struct ModelCell(pub(crate) u32, pub(crate) u64, pub(crate) u64, pub(crate) u64);

impl Day {
    pub(super) fn add(&mut self, used: &Day, model: u32, after_hours: bool) {
        self.tokens += used.tokens;
        self.messages += used.messages;
        self.input += used.input;
        self.output += used.output;
        self.cost += used.cost;
        if after_hours {
            self.after_hours_messages += used.messages;
            self.after_hours_tokens += used.tokens;
        }
        let i = self.models.iter().position(|c| c.0 == model).unwrap_or_else(|| {
            self.models.push(ModelCell(model, 0, 0, 0));
            self.models.len() - 1
        });
        let cell = &mut self.models[i];
        cell.1 += used.tokens;
        cell.2 += (used.cost * 1e6).round().max(0.0) as u64;
        cell.3 += used.messages;
    }
}

pub fn is_after_hours<T: Datelike + Timelike>(t: &T) -> bool {
    t.weekday().num_days_from_monday() >= 5 || !(WORKDAY_START_HOUR..WORKDAY_END_HOUR).contains(&t.hour())
}

#[derive(Default, Serialize, Deserialize, Clone, Debug)]
pub(super) struct FileState {
    pub(super) offset: u64,
    pub(super) days: BTreeMap<String, Day>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) prev: Option<[u64; 3]>,
    #[serde(default)]
    pub(super) counts_as_session: bool,
    #[serde(rename = "p", default, skip_serializing_if = "String::is_empty")]
    pub(super) project: String,
    #[serde(rename = "cm", default, skip_serializing_if = "Option::is_none")]
    pub(super) model: Option<u32>,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Store {
    pub(super) version: u32,
    pub(super) claude: HashMap<String, FileState>,
    pub(super) codex: HashMap<String, FileState>,
    pub(super) recent: VecDeque<u64>,
    #[serde(skip)]
    pub(super) recent_set: HashSet<u64>,
    #[serde(default)]
    pub(super) models: Vec<String>,
}

impl Store {
    pub(super) fn ready(&mut self) -> &mut Store {
        if self.version == VERSION - 1 {
            self.codex.retain(|log, _| scan::is_wsl(log) || !std::path::Path::new(log).is_file());
            self.version = VERSION;
        }
        if self.version != VERSION {
            *self = Store { version: VERSION, ..Default::default() };
        }
        if self.recent_set.is_empty() {
            self.recent_set = self.recent.iter().copied().collect();
        }
        self
    }

    pub(super) fn files(&mut self, source: Source) -> &mut HashMap<String, FileState> {
        match source {
            Source::Claude => &mut self.claude,
            Source::Codex => &mut self.codex,
        }
    }

    pub(super) fn model_index(&mut self, name: &str) -> u32 {
        let mut name = if name.is_empty() { UNKNOWN } else { name };
        if self.models.len() >= MAX_MODELS && !self.models.iter().any(|m| m == name) {
            name = OTHER_MODEL;
        }
        let known = self.models.iter().position(|m| m == name);
        known.unwrap_or_else(|| {
            self.models.push(name.to_string());
            self.models.len() - 1
        }) as u32
    }

    pub(super) fn first_time(&mut self, key: &str) -> bool {
        let k = hash_of(key);
        if !self.recent_set.insert(k) {
            return false;
        }
        self.recent.push_back(k);
        while self.recent.len() > RECENT_KEYS {
            if let Some(old) = self.recent.pop_front() {
                self.recent_set.remove(&old);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_store_version_is_rebuilt() {
        let mut st: Store = serde_json::from_str(r#"{"version":2,"claude":{"x":{"offset":99,"days":{}}},"codex":{},"recent":[7]}"#).unwrap();
        assert!(st.ready().claude.is_empty() && st.recent.is_empty());
        assert_eq!(st.version, VERSION);
        st.recent.push_back(9);
        assert!(st.ready().recent_set.contains(&9), "rebuilt after loading");
    }

    #[test]
    fn the_last_version_only_reads_codex_logs_again_that_still_exist() {
        let here = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        let file = || FileState { offset: 9, ..Default::default() };
        let files = || HashMap::from([(here.to_string(), file()), ("gone.jsonl".to_string(), file())]);
        let mut st = Store { version: VERSION - 1, claude: files(), codex: files(), ..Default::default() };
        st.ready();
        assert_eq!((st.version, st.claude.len()), (VERSION, 2));
        assert_eq!(st.codex.keys().collect::<Vec<_>>(), ["gone.jsonl"], "history of a deleted log stays");
    }

    #[test]
    fn model_names_are_interned_and_capped() {
        let mut st = Store::default();
        assert_eq!(st.model_index("a"), 0);
        assert_eq!(st.model_index("a"), 0);
        assert_eq!(st.model_index(""), 1);
        assert_eq!(st.models[1], UNKNOWN);
        for i in 0..400 {
            st.model_index(&format!("m{i}"));
        }
        assert!(st.models.len() <= MAX_MODELS + 1);
        assert_eq!(st.models.last().map(String::as_str), Some(OTHER_MODEL));
        assert_eq!(project_label(r"C:\Users\me\src\JayOS-AI-Usage\"), "JayOS-AI-Usage");
        assert_eq!(project_label("/home/me/x"), "x");
    }
}
