use std::time::{Duration, Instant};

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::core::{PCWSTR, w};

pub const SHOWN: usize = 5;
const MAX_BYTES: usize = 1 << 20;
pub const COPIED_FOR: Duration = Duration::from_millis(1600);

fn private(exclude: bool, can_include: Option<&[u16]>) -> bool {
    exclude || can_include.is_some_and(|v| v.starts_with(&[0, 0]))
}

#[derive(Default)]
pub struct History {
    pub items: Vec<String>,
    pub copied: Option<(String, Instant)>,
}

impl History {
    pub fn push(&mut self, text: &str) -> bool {
        if text.trim().is_empty() || text.len() > MAX_BYTES {
            return false;
        }
        self.items.retain(|t| t != text);
        self.items.insert(0, text.into());
        self.items.truncate(SHOWN);
        true
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.copied = None;
    }

    pub fn is_copied(&self, text: &str, now: Instant) -> bool {
        self.copied.as_ref().is_some_and(|(t, at)| t == text && now.duration_since(*at) < COPIED_FOR)
    }
}

pub fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn listen(hwnd: HWND, on: bool) {
    unsafe {
        if on {
            let _ = AddClipboardFormatListener(hwnd);
        } else {
            let _ = RemoveClipboardFormatListener(hwnd);
        }
    }
}

struct Open;
impl Open {
    fn new(hwnd: HWND) -> Option<Self> {
        for _ in 0..4 {
            if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
                return Some(Open);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        None
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn data(format: u32) -> Option<Vec<u16>> {
    unsafe {
        let g = HGLOBAL(GetClipboardData(format).ok()?.0);
        let p = GlobalLock(g) as *const u16;
        if p.is_null() {
            return None;
        }
        let all = std::slice::from_raw_parts(p, GlobalSize(g) / 2).to_vec();
        let _ = GlobalUnlock(g);
        Some(all)
    }
}

pub fn read_text(hwnd: HWND) -> Option<String> {
    if unsafe { GetClipboardOwner() }.is_ok_and(|o| o == hwnd) {
        return None;
    }
    let format = |name: PCWSTR| unsafe { RegisterClipboardFormatW(name) };
    let _open = Open::new(hwnd)?;
    let exclude = unsafe { IsClipboardFormatAvailable(format(w!("ExcludeClipboardContentFromMonitorProcessing"))) }.is_ok();
    if private(exclude, data(format(w!("CanIncludeInClipboardHistory"))).as_deref()) {
        return None;
    }
    let text = data(CF_UNICODETEXT.0 as u32)?;
    Some(String::from_utf16_lossy(text.split(|c| *c == 0).next()?))
}

pub fn copy(hwnd: HWND, text: &str) -> bool {
    let bytes: Vec<u8> = jayos_core::wide(text).into_iter().flat_map(u16::to_le_bytes).collect();
    put(hwnd, &[(CF_UNICODETEXT.0 as u32, &bytes)])
}

pub fn put(hwnd: HWND, formats: &[(u32, &[u8])]) -> bool {
    let Some(_open) = Open::new(hwnd) else { return false };
    unsafe { EmptyClipboard() }.is_ok() && formats.iter().filter(|(format, bytes)| set(*format, bytes)).count() > 0
}

fn set(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return false };
        let p = GlobalLock(g) as *mut u8;
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            let _ = GlobalUnlock(g);
        }
        let set = !p.is_null() && SetClipboardData(format, Some(HANDLE(g.0))).is_ok();
        if !set {
            let _ = GlobalFree(Some(g));
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_private_content() {
        assert!(!private(false, None) && !private(false, Some(&[1, 0])));
        assert!(private(true, None) && private(false, Some(&[0, 0])));
    }

    #[test]
    fn keeps_the_newest_unique() {
        let mut h = History::default();
        assert!(!h.push("   \n"));
        for i in 0..25 {
            h.push(&format!("t{i}"));
        }
        assert_eq!(h.items[0], "t24");
        h.push("t22");
        assert_eq!(h.items, ["t22", "t24", "t23", "t21", "t20"]);
        let long = "x".repeat(30_000);
        assert!(h.push(&long) && h.items[0] == long, "copied back whole");
        assert!(!h.push(&"x".repeat(MAX_BYTES + 1)));
    }

    #[test]
    fn copied_mark_expires() {
        let mut h = History::default();
        h.push("abc");
        let t0 = Instant::now();
        h.copied = Some(("abc".into(), t0));
        assert!(h.is_copied("abc", t0));
        assert!(!h.is_copied("abd", t0));
        assert!(!h.is_copied("abc", t0 + COPIED_FOR));
        assert_eq!(one_line("a \n\t b  c "), "a b c");
    }
}
