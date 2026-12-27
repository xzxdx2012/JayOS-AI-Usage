use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{BOOL, HSTRING, Interface};
use windows_numerics::Vector2;

use super::look::fonts;
use crate::i18n::Lang;

const MOST: usize = 600;

struct Entry {
    text: Box<str>,
    _format: IDWriteTextFormat,
    layout: IDWriteTextLayout,
    size: (f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    Notch,
    Page,
    Mono,
    Popup,
    Icons,
    PopupIcons,
}

type FormatKey = (Face, u32, i32, u8, bool, u8);

thread_local! {
    static CACHE: RefCell<HashMap<u64, Entry>> = RefCell::default();
    static FORMATS: RefCell<HashMap<FormatKey, IDWriteTextFormat>> = RefCell::default();
}

fn han_locale(lang: Lang) -> &'static str {
    match lang {
        Lang::Ja | Lang::Ko => lang.locale(),
        _ => "zh-cn",
    }
}

fn icon_family(dw: &IDWriteFactory, best: &str, other: &str) -> HSTRING {
    let has = |name: &str| unsafe {
        let (mut coll, mut idx, mut exists) = (None, 0, BOOL(0));
        let _ = dw.GetSystemFontCollection(&mut coll, false);
        coll.is_some_and(|c| c.FindFamilyName(&HSTRING::from(name), &mut idx, &mut exists).is_ok()) && exists.as_bool()
    };
    if !has(best) && has(other) { other.into() } else { best.into() }
}

pub fn format(dw: &IDWriteFactory, face: Face, size: f32, weight: i32, align: u8, wrap: bool) -> Option<IDWriteTextFormat> {
    let lang = crate::i18n::lang();
    let key = (face, (size * 10.0) as u32, weight, align, wrap, lang as u8);
    if let Some(f) = FORMATS.with_borrow(|c| c.get(&key).cloned()) {
        return Some(f);
    }
    let (family, size) = match face {
        Face::Notch | Face::Page => (fonts::family(), fonts::size(size)),
        Face::Mono => ("Cascadia Mono".into(), fonts::size(size)),
        Face::Popup => (fonts::DEFAULT_FAMILY.into(), fonts::legible(size)),
        Face::Icons => (icon_family(dw, "Segoe MDL2 Assets", "Segoe Fluent Icons"), size),
        Face::PopupIcons => (icon_family(dw, "Segoe Fluent Icons", "Segoe MDL2 Assets"), size),
    };
    let locale = if matches!(face, Face::Notch | Face::Mono) { han_locale(lang) } else { lang.locale() };
    let f = unsafe {
        let locale = HSTRING::from(locale);
        let f = dw.CreateTextFormat(&family, None, DWRITE_FONT_WEIGHT(weight), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, &locale).ok()?;
        let _ = f.SetTextAlignment(match align {
            1 => DWRITE_TEXT_ALIGNMENT_TRAILING,
            2 => DWRITE_TEXT_ALIGNMENT_CENTER,
            _ => DWRITE_TEXT_ALIGNMENT_LEADING,
        });
        if !wrap {
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            if let Ok(sign) = dw.CreateEllipsisTrimmingSign(&f) {
                let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                let _ = f.SetTrimming(&trim, &sign);
            }
        }
        f
    };
    FORMATS.with_borrow_mut(|c| c.insert(key, f.clone()));
    Some(f)
}

fn key(s: &str, f: &IDWriteTextFormat, w: f32, h: f32) -> u64 {
    let mut k = DefaultHasher::new();
    (s, f.as_raw() as usize, w.to_bits(), h.to_bits()).hash(&mut k);
    k.finish()
}

pub fn layout(dw: &IDWriteFactory, s: &str, f: &IDWriteTextFormat, w: f32, h: f32) -> Option<(IDWriteTextLayout, (f32, f32))> {
    let k = key(s, f, w, h);
    CACHE.with_borrow_mut(|c| {
        if let Some(e) = c.get(&k).filter(|e| *e.text == *s) {
            return Some((e.layout.clone(), e.size));
        }
        let wide: Vec<u16> = s.encode_utf16().collect();
        let mut m = DWRITE_TEXT_METRICS::default();
        let layout = unsafe {
            let l = dw.CreateTextLayout(&wide, f, w, h).ok()?;
            l.GetMetrics(&mut m).ok()?;
            l
        };
        if c.len() >= MOST {
            c.clear();
        }
        let size = (m.widthIncludingTrailingWhitespace, m.height);
        c.insert(k, Entry { text: s.into(), _format: f.clone(), layout: layout.clone(), size });
        Some((layout, size))
    })
}

pub fn width(dw: &IDWriteFactory, s: &str, f: &IDWriteTextFormat) -> f32 {
    if s.is_empty() { 0.0 } else { layout(dw, s, f, 4000.0, 100.0).map_or(0.0, |l| l.1.0.ceil()) }
}

pub fn draw(dw: &IDWriteFactory, dc: &ID2D1DeviceContext, s: &str, f: &IDWriteTextFormat, r: &D2D_RECT_F, brush: &ID2D1SolidColorBrush) {
    let Some((l, _)) = layout(dw, s, f, (r.right - r.left).max(0.0), (r.bottom - r.top).max(0.0)) else { return };
    unsafe { dc.DrawTextLayout(Vector2 { x: r.left, y: r.top }, &l, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP) };
}

pub fn forget() {
    FORMATS.with_borrow_mut(|c| *c = HashMap::new());
    CACHE.with_borrow_mut(|c| *c = HashMap::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_laid_out_once_per_box() {
        let dw: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap() };
        let f = format(&dw, Face::Notch, 12.0, 400, 0, false).unwrap();
        let n = || CACHE.with_borrow(|c| c.len());
        let w = width(&dw, "设置", &f);
        assert!(w > 10.0 && w == width(&dw, "设置", &f) && n() == 1);
        assert!(width(&dw, "设置和信箱", &f) > w && width(&dw, "", &f) == 0.0 && n() == 2);
        layout(&dw, "设置", &f, 20.0, 20.0).unwrap();
        assert_eq!(n(), 3, "another box is another layout");
        for i in 0..MOST * 2 {
            width(&dw, &i.to_string(), &f);
        }
        assert!(n() <= MOST);
        forget();
        assert_eq!(n(), 0);
    }

    #[test]
    fn han_glyphs_follow_japanese_and_korean() {
        assert_eq!([Lang::Ja, Lang::Ko].map(han_locale), ["ja-jp", "ko-kr"]);
        assert_eq!([Lang::En, Lang::Zh, Lang::Fr].map(han_locale), ["zh-cn"; 3]);
    }
}
