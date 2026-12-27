use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Graphics::DirectWrite::*;
use windows::core::BOOL;

pub const DEFAULT_FAMILY: &str = "Segoe UI";

static SCALE: AtomicU32 = AtomicU32::new(100);

thread_local! {
    static FAMILY: RefCell<windows::core::HSTRING> = RefCell::new(windows::core::HSTRING::from(DEFAULT_FAMILY));
}

pub fn set(family: &str, scale_pct: u32) -> bool {
    let family = if family.trim().is_empty() { DEFAULT_FAMILY } else { family.trim() };
    let scale = scale_pct.clamp(90, 125);
    let family = windows::core::HSTRING::from(family);
    (FAMILY.replace(family.clone()) != family) | (SCALE.swap(scale, Ordering::Relaxed) != scale)
}

pub fn size(design: f32) -> f32 {
    let s = SCALE.load(Ordering::Relaxed);
    if s == 100 { design } else { design * s as f32 / 100.0 }
}

pub fn legible(size: f32) -> f32 {
    use crate::i18n::Lang;
    if matches!(crate::i18n::lang(), Lang::Zh | Lang::Ja | Lang::Ko) { size.max(12.5) } else { size }
}

pub fn family() -> windows::core::HSTRING {
    FAMILY.with_borrow(Clone::clone)
}

pub fn installed() -> &'static [String] {
    static LIST: OnceLock<Vec<String>> = OnceLock::new();
    LIST.get_or_init(|| enumerate().unwrap_or_default())
}

fn enumerate() -> windows::core::Result<Vec<String>> {
    unsafe {
        let f: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut coll = None;
        f.GetSystemFontCollection(&mut coll, false)?;
        let coll = coll.ok_or_else(windows::core::Error::empty)?;
        let mut out: Vec<String> = (0..coll.GetFontFamilyCount()).filter_map(|i| family_name(&coll.GetFontFamily(i).ok()?).ok()).filter(|n| keep(n)).collect();
        out.sort_by_key(|n| n.to_lowercase());
        out.dedup();
        Ok(out)
    }
}

fn family_name(family: &IDWriteFontFamily) -> windows::core::Result<String> {
    unsafe {
        let names = family.GetFamilyNames()?;
        let (mut idx, mut found) = (0u32, BOOL(0));
        let _ = names.FindLocaleName(windows::core::w!("en-us"), &mut idx, &mut found);
        if !found.as_bool() {
            idx = 0;
        }
        let len = names.GetStringLength(idx)? as usize;
        let mut buf = vec![0u16; len + 1];
        names.GetString(idx, &mut buf)?;
        Ok(String::from_utf16_lossy(&buf[..len]))
    }
}

fn keep(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let skip = ["mdl2", "fluent icons", "symbol", "wingdings", "webdings", "marlett", "emoji"];
    !(name.is_empty() || name.starts_with('@') || skip.iter().any(|s| n.contains(s)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_and_family() {
        set("", 100);
        assert_eq!(size(12.0), 12.0);
        assert!(set("Segoe UI", 125));
        assert_eq!(size(12.0), 15.0);
        assert!(!set("Segoe UI", 125), "same values: no change");
        assert!(!set("Segoe UI", 300), "clamped to 125: unchanged");
        set("", 100);
        assert_eq!(family().to_string_lossy(), DEFAULT_FAMILY);
    }

    #[test]
    fn picker_skips_symbol_fonts() {
        assert!(keep("Segoe UI"));
        assert!(keep("Microsoft YaHei UI"));
        assert!(!keep("@Microsoft YaHei"));
        assert!(!keep("Segoe MDL2 Assets"));
        assert!(!keep("Segoe UI Emoji"));
        assert!(!keep("Wingdings"));
    }
}
