use std::fs::File;
use std::io::{Error, Result, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde::de::DeserializeOwned;

const ACCESS_DENIED: i32 = 5;
const SHARING_VIOLATION: i32 = 32;
const LOCK_VIOLATION: i32 = 33;

pub fn patiently<T>(mut f: impl FnMut() -> Result<T>) -> Result<T> {
    for n in 0..100 {
        match f() {
            Err(e) if matches!(e.raw_os_error(), Some(SHARING_VIOLATION | LOCK_VIOLATION)) || n < 20 && e.raw_os_error() == Some(ACCESS_DENIED) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            done => return done,
        }
    }
    f()
}

pub fn strip_bom(b: &[u8]) -> &[u8] {
    b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b)
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = patiently(|| std::fs::read(path)).ok()?;
    serde_json::from_slice(strip_bom(&bytes)).ok()
}

pub fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    replace(path, |f| f.write_all(bytes))
}

pub fn write_synced(path: &Path, bytes: &[u8]) -> Result<()> {
    replace(path, |f| f.write_all(bytes).and_then(|()| f.sync_all()))
}

fn replace(path: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    static N: AtomicU32 = AtomicU32::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = beside(path, &format!(".{}.{}.tmp", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let written = File::create(&tmp).and_then(|mut f| write(&mut f));
    written.and_then(|()| patiently(|| std::fs::rename(&tmp, path))).inspect_err(|_: &Error| {
        let _ = std::fs::remove_file(&tmp);
    })
}

pub fn drop_left_over(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "tmp")) {
        let written = e.metadata().and_then(|m| m.modified());
        if written.is_ok_and(|t| t.elapsed().is_ok_and(|d| d > Duration::from_secs(3600))) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

pub fn log_line(name: &str, most: u64, line: &str) {
    let path = crate::paths::app_data().join(name);
    if path.metadata().is_ok_and(|m| m.len() > most) {
        let _ = std::fs::remove_file(&path);
    }
    let _ = File::options().create(true).append(true).open(path).and_then(|mut f| writeln!(f, "{line}"));
}

pub struct Temp(PathBuf);

impl Temp {
    pub fn new(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("jayos-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl std::ops::Deref for Temp {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn a_file_in_use_is_waited_for_and_nothing_is_left_over() {
        let dir = Temp::new("files");
        let path = dir.join("new").join("a.json");
        write_atomic(&path, b"\xEF\xBB\xBF[1]").unwrap();
        assert_eq!(read_json::<Vec<u32>>(&path), Some(vec![1]));
        let held = |ms| {
            let file = File::options().read(true).share_mode(0).open(&path).unwrap();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(ms));
                drop(file);
            })
        };
        held(60);
        write_synced(&path, b"[2]").unwrap();
        held(60);
        assert_eq!(read_json::<Vec<u32>>(&path), Some(vec![2]));
        assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        assert_eq!(read_json::<Vec<u32>>(&dir.join("none.json")), None);
    }
}
