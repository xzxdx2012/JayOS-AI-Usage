use std::path::{Path, PathBuf};

use jayos_core::files::{read_json, write_atomic};
use serde_json::Value;

use crate::setup::same_path;

pub const MAX_FILES: usize = 24;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shelf {
    pub files: Vec<PathBuf>,
    path: Option<PathBuf>,
}

pub fn far(f: &Path) -> bool {
    f.to_string_lossy().starts_with(r"\\")
}

pub fn gone(f: &Path) -> bool {
    !f.exists() && f.ancestors().last().is_none_or(|root| root.as_os_str().is_empty() || root.exists())
}

fn listed(own: &Path) -> Vec<PathBuf> {
    match read_json(own) {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()).map(PathBuf::from).collect(),
        _ => Vec::new(),
    }
}

impl Shelf {
    pub fn memory(files: Vec<PathBuf>) -> Self {
        Self { files, path: None }
    }

    pub fn load_from(own: PathBuf) -> Self {
        let mut shelf = Self { files: Vec::new(), path: None };
        for f in listed(&own) {
            if (far(&f) || !gone(&f)) && !shelf.has(&f) {
                shelf.files.push(f);
            }
        }
        shelf.files.truncate(MAX_FILES);
        Self { path: Some(own), ..shelf }
    }

    fn has(&self, path: &Path) -> bool {
        self.files.iter().any(|f| same_path(f, path))
    }

    fn save(&self) {
        let Some(p) = &self.path else { return };
        let list: Vec<_> = self.files.iter().map(|f| f.to_string_lossy()).collect();
        let _ = write_atomic(p, serde_json::json!(list).to_string().as_bytes());
    }

    pub fn add(&mut self, paths: &[PathBuf]) -> bool {
        let mut added = false;
        for p in paths.iter().filter(|p| p.exists()) {
            let full = std::path::absolute(p).unwrap_or_else(|_| p.clone());
            if !self.has(&full) {
                self.files.insert(0, full);
                added = true;
            }
        }
        self.files.truncate(MAX_FILES);
        if added {
            self.save();
        }
        added
    }

    pub fn remove(&mut self, path: &Path) {
        self.files.retain(|f| !same_path(f, path));
        self.save();
    }

    pub fn drop_gone(&mut self, path: &Path) {
        if gone(path) {
            self.remove(path);
        }
    }

    pub fn clear(&mut self) {
        self.files.clear();
        self.save();
    }
}

pub fn display_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.to_string_lossy(), |n| n.to_string_lossy()).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jayos_core::files::Temp;

    #[test]
    fn adds_to_front_without_duplicates_and_persists() {
        let d = Temp::new("shelf-add");
        let (a, b, own) = (d.join("a.txt"), d.join("b.txt"), d.join("shelf.json"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        let saved = || Shelf::load_from(own.clone()).files;
        let mut s = Shelf::load_from(own.clone());
        assert!(s.files.is_empty());
        assert!(s.add(&[a.clone(), d.join("missing.txt")]));
        assert!(s.add(std::slice::from_ref(&b)));
        assert!(!s.add(&[PathBuf::from(a.to_string_lossy().to_uppercase())]));
        assert_eq!(s.files, [b.clone(), a.clone()]);
        assert_eq!(saved(), s.files);
        s.remove(&a);
        assert_eq!(saved(), std::slice::from_ref(&b));
        s.clear();
        assert!(saved().is_empty());
        assert!(a.exists() && b.exists());
    }

    #[test]
    fn keeps_at_most_24() {
        let d = Temp::new("shelf-max");
        let mut s = Shelf::memory(Vec::new());
        let paths: Vec<PathBuf> = (0..30).map(|i| d.join(format!("{i}.txt"))).collect();
        paths.iter().for_each(|p| std::fs::write(p, "x").unwrap());
        s.add(&paths);
        assert_eq!(s.files.len(), MAX_FILES);
        assert_eq!(s.files[0], paths[29]);
    }

    #[test]
    fn loads_what_still_exists() {
        let d = Temp::new("shelf-load");
        let (f, own) = (d.join("doc.pdf"), d.join("shelf.json"));
        std::fs::write(&f, "x").unwrap();
        std::fs::write(&own, serde_json::json!([f, "C:\\gone\\x.txt"]).to_string()).unwrap();
        assert_eq!(Shelf::load_from(own).files, [f]);
    }

    #[test]
    fn a_file_on_a_drive_that_is_away_stays() {
        let Some(drive) = ('D'..='Z').rev().find(|c| !Path::new(&format!("{c}:\\")).exists()) else { return };
        let d = Temp::new("shelf-away");
        let away = PathBuf::from(format!("{drive}:\\stick\\doc.pdf"));
        let own = d.join("shelf.json");
        std::fs::write(&own, serde_json::json!([away, d.join("deleted.txt")]).to_string()).unwrap();
        let mut s = Shelf::load_from(own.clone());
        assert_eq!(s.files, vec![away.clone()]);
        s.drop_gone(&away);
        assert_eq!(Shelf::load_from(own.clone()).files, vec![away.clone()], "a click does not remove it");
        s.remove(&away);
        assert!(Shelf::load_from(own).files.is_empty());
        assert!(gone(Path::new("x.txt")) && !gone(&d));
    }

    #[test]
    fn names() {
        assert_eq!(display_name(Path::new("C:\\a\\b.txt")), "b.txt");
        assert_eq!(display_name(Path::new("C:\\a\\folder\\")), "folder");
        assert_eq!(display_name(Path::new("C:\\")), "C:\\");
    }
}
