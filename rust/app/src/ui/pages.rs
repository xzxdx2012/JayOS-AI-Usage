use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES};
use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_FLAGS, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::HSTRING;

use super::draw::{BOLD, REGULAR, SEMIBOLD, measure, premultiplied, wic};
use super::gfx::Gfx;
use super::motion::{Ease, ease, spring};
use super::settings::Settings;
use super::textcache::Face;
use crate::clipboard::History;
use crate::i18n::t;
use crate::lyrics::{self, Line, Lyrics};
use crate::media::{self, Cmd, MediaClient, Track};
use crate::shelf::{self, Shelf};

mod layout;
mod frame;
mod music;
mod shelf_page;
mod events;
mod input;

pub use layout::*;
pub use frame::*;
pub(in crate::ui) use input::drag_pending;
use music::*;
use shelf_page::*;

pub const WM_APP_PAGES: u32 = WM_APP + 40;
const TIMER_ANIM: usize = 40;
const TIMER_MEDIA: usize = 41;
const TIMER_RELAYOUT: usize = 42;
const TIMER_COPIED: usize = 43;

const SLIDE_MS: f32 = 440.0;
const SLIDE_DIST: f32 = 64.0;
const DOT_MS: f32 = 420.0;
const TITLE_MS: f32 = 360.0;
const TITLE_FADE_MS: f32 = 220.0;
const LYRIC_MS: f32 = 420.0;
const PILL_MS: f32 = 320.0;
const STEP_DEBOUNCE: Duration = Duration::from_millis(320);
const MEDIA_TICK_MS: u32 = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Page {
    #[default]
    Ai,
    Music,
    Shelf,
}

impl Page {
    pub fn title(self) -> String {
        match self {
            Page::Ai => t("AI Usage"),
            Page::Music => t("Music"),
            Page::Shelf => t("Shelf"),
        }
    }
}

pub fn nav_keys(s: &Settings) -> Vec<Page> {
    [(Page::Ai, true), (Page::Music, s.page_music), (Page::Shelf, s.page_shelf)].into_iter().filter(|k| k.1).map(|k| k.0).collect()
}

fn index_of(keys: &[Page], page: Page) -> usize {
    keys.iter().position(|k| *k == page).unwrap_or(0)
}

#[derive(Clone, Debug, PartialEq)]
pub enum PageHit {
    Go(Page),
    Step(i32),
    Media(Cmd),
    OpenMusic,
    ShelfOpen(usize),
    ShelfRemove(usize),
    ShelfClear,
    ClipCopy(usize),
}

#[derive(Clone, Copy)]
struct Anim {
    start: Instant,
    ms: f32,
}

impl Anim {
    fn new(ms: f32) -> Anim {
        Anim { start: Instant::now(), ms }
    }
}

fn progress(a: Option<Anim>) -> f32 {
    a.map_or(1.0, |a| a.start.elapsed().as_secs_f32() * 1000.0 / a.ms)
}

struct Slide {
    from: Page,
    dir: f32,
    anim: Anim,
}

struct Press {
    hit: PageHit,
    from: f32,
    to: f32,
    anim: Anim,
}

thread_local! {
    static BODY_MIN: Cell<f32> = const { Cell::new(0.0) };
}

pub fn shared_body(hero_h: f32) -> f32 {
    hero_h.max(BODY_MIN.with(|c| c.get()))
}

#[derive(Default)]
pub struct Pages {
    pub page: Page,
    shelf_row: usize,
    slide: Option<Slide>,
    dot: (f32, f32),
    dot_anim: Option<Anim>,
    title: Option<Anim>,
    last_step: Option<Instant>,
    hacc: i32,
    vacc: i32,
    press: Option<Press>,
    press_turned: bool,
    drag: Option<(usize, i32, i32)>,
    dragging_out: bool,
    drag_path: Option<PathBuf>,
    suppress_click: bool,
    drop_hover: bool,

    pub track: Option<Track>,
    media: Option<MediaClient>,
    lyrics: Option<Lyrics>,
    lyric_key: String,
    lines: Vec<Line>,
    seen: Option<(i32, i64)>,
    lyric: Option<Anim>,
    lyric_dir: f32,
    pill_line: Option<String>,
    pill: Option<Anim>,

    shelf: Shelf,
    clips: History,
    clip_listening: bool,

    demo: bool,
    hwnd: isize,
    pub(super) layout: Option<([bool; 7], usize, usize, crate::i18n::Lang)>,
    anim_timer: bool,
    media_timer: bool,
    art_bmp: RefCell<Option<(String, ID2D1Bitmap1)>>,
    icons: RefCell<HashMap<PathBuf, Option<ID2D1Bitmap1>>>,
}

fn track_key(t: Option<&Track>) -> String {
    t.filter(|t| t.active()).map(|t| format!("{}#{}", t.key, t.ne_id)).unwrap_or_default()
}

impl Pages {
    pub fn new(hwnd: HWND, settings: &Settings) -> Self {
        let page = match std::env::var("JAYOS_PAGE").unwrap_or_default().as_str() {
            "music" if settings.page_music => Page::Music,
            "shelf" if settings.page_shelf => Page::Shelf,
            _ => Page::Ai,
        };
        let demo = crate::demo::on();
        let mut pg = Self { page, demo, hwnd: hwnd.0 as isize, ..Self::default() };
        if demo {
            let d = crate::demo::pages_demo();
            pg.lyric_key = track_key(d.track.as_ref());
            (pg.track, pg.shelf, pg.clips, pg.lines) = (d.track, Shelf::memory(d.files), d.clips, d.lyrics);
        } else {
            pg.shelf = Shelf::load_from(jayos_core::paths::app_data().join("shelf.json"));
        }
        pg
    }

    fn waker(&self) -> impl Fn() + Send + 'static {
        let h = self.hwnd;
        move || super::kit::tell(HWND(h as *mut _), WM_APP_PAGES, 0)
    }

    pub fn active(&self) -> bool {
        self.track.as_ref().is_some_and(Track::active)
    }

    fn playing(&self) -> bool {
        self.track.as_ref().is_some_and(|t| t.active() && t.playing)
    }

    fn position(&self) -> f64 {
        self.track.as_ref().map(|t| t.position_at(media::now_ms())).unwrap_or(0.0)
    }

    fn lyric_index(&self) -> i32 {
        lyrics::index_at(&self.lines, self.position())
    }

    fn notch_text(&self, s: &Settings) -> String {
        let Some(tr) = &self.track else {
            return String::new();
        };
        let line = self.lines.get(self.lyric_index() as usize).filter(|_| s.notch_lyrics && s.synced_lyrics);
        match line {
            Some(l) if l.text.is_empty() => "♪".into(),
            Some(l) => l.text.clone(),
            None => tr.title.clone(),
        }
    }

    fn pill_title_w(s: &Settings) -> f32 {
        if s.notch_lyrics && s.synced_lyrics { 176.0 } else { 112.0 }
    }

    pub fn pill_width(&self, s: &Settings) -> f32 {
        if s.notch_now_playing && self.active() { Self::pill_title_w(s) + 41.0 } else { 0.0 }
    }

    fn dot_pos(&self) -> f32 {
        self.dot.0 + (self.dot.1 - self.dot.0) * spring(progress(self.dot_anim))
    }

    fn press_scale(&self, h: &PageHit) -> f32 {
        self.press.as_ref().filter(|p| p.hit == *h).map_or(1.0, |p| p.from + (p.to - p.from) * spring(progress(Some(p.anim))))
    }

    fn animating(&self) -> bool {
        let press = self.press.as_ref().map(|p| p.anim);
        self.sliding() || [self.dot_anim, self.title, self.lyric, self.pill, press].into_iter().any(|a| progress(a) < 1.0)
    }

    fn layer(&self, pg: Page) -> Option<(f32, f32)> {
        let Some(s) = self.slide.as_ref().filter(|_| self.sliding()) else { return (pg == self.page).then_some((1.0, 0.0)) };
        let q = progress(Some(s.anim));
        let (e, a) = (spring(q), ease(Ease::Out, q / 0.55));
        if pg == self.page { Some((a, SLIDE_DIST * s.dir * (1.0 - e))) } else { (pg == s.from).then_some((1.0 - a, -SLIDE_DIST * s.dir * e)) }
    }

    fn sliding(&self) -> bool {
        progress(self.slide.as_ref().map(|s| s.anim)) < 1.0
    }

    fn new_song(&mut self, key: String) {
        self.lyric_key = key;
        self.lines.clear();
        self.seen = None;
        self.pill_line = None;
    }

    fn rest_dot(&mut self, idx: usize) {
        self.dot_anim = None;
        self.dot = (idx as f32, idx as f32);
    }

    pub(in crate::ui) fn forget_device(&self) {
        self.art_bmp.take();
        self.icons.borrow_mut().clear();
    }

    fn art(&self, g: &Gfx) -> Option<ID2D1Bitmap1> {
        let art = self.track.as_ref()?.art.clone()?;
        if let Some((k, b)) = &*self.art_bmp.borrow()
            && *k == art.key
        {
            return Some(b.clone());
        }
        let b = g.bitmap(art.w, art.h, &art.pixels).ok()?;
        *self.art_bmp.borrow_mut() = Some((art.key.clone(), b.clone()));
        Some(b)
    }

    fn icon(&self, g: &Gfx, path: &PathBuf) -> Option<ID2D1Bitmap1> {
        if let Some(b) = self.icons.borrow().get(path) {
            return b.clone();
        }
        let b = file_icon(g, path);
        self.icons.borrow_mut().insert(path.clone(), b.clone());
        b
    }

    fn chip_widths(&self, g: &Gfx) -> Vec<f32> {
        let cross = measure(g, Face::Page, "×", 14.0, REGULAR);
        let name = |p| measure(g, Face::Page, &shelf::display_name(p), 12.0, REGULAR).min(150.0);
        self.shelf.files.iter().map(|p| 8.0 + 20.0 + 7.0 + name(p) + 8.0 + cross + 2.0 + 6.0).collect()
    }

    fn chips(&self, g: &Gfx, inner: f32) -> (Vec<(f32, f32)>, Vec<f32>, f32) {
        let widths = self.chip_widths(g);
        let (mut places, h) = wrap_chips(&widths, inner);
        let up = self.shelf_row.min(rows_below(h)) as f32 * CHIP_ROW;
        places.iter_mut().for_each(|p| p.1 -= up);
        (places, widths, h.clamp(AREA_MIN, AREA_MAX))
    }

    fn scroll_shelf(&mut self, g: &Gfx, s: &Settings, inner: f32, down: bool) -> bool {
        let last = rows_below(wrap_chips(&self.chip_widths(g), shelf_col(s, inner) - 24.0).1);
        let row = self.shelf_row.min(last);
        self.shelf_row = if down { (row + 1).min(last) } else { row.saturating_sub(1) };
        last > 0
    }

    fn shelf_height(&self, g: &Gfx, s: &Settings, inner: f32) -> f32 {
        let area = self.chips(g, shelf_col(s, inner) - 24.0).2;
        let clips = if s.clipboard_history { clip_list_h(self.clips.items.len()) } else { 0.0 };
        CARD_HEAD + area.max(clips) + CARD_PAD_B
    }
}

fn shelf_col(s: &Settings, inner: f32) -> f32 {
    if s.clipboard_history { (inner - 10.0) / 2.0 } else { inner }
}

fn file_icon(g: &Gfx, path: &std::path::Path) -> Option<ID2D1Bitmap1> {
    unsafe {
        let mut info = SHFILEINFOW::default();
        let (attrs, by_name) = if !shelf::far(path) && path.exists() {
            (FILE_FLAGS_AND_ATTRIBUTES(0), SHGFI_FLAGS(0))
        } else {
            (if path.extension().is_some() { FILE_ATTRIBUTE_NORMAL } else { FILE_ATTRIBUTE_DIRECTORY }, SHGFI_USEFILEATTRIBUTES)
        };
        let flags = SHGFI_ICON | SHGFI_LARGEICON | by_name;
        let r = SHGetFileInfoW(&HSTRING::from(path.as_os_str()), attrs, Some(&mut info), std::mem::size_of::<SHFILEINFOW>() as u32, flags);
        if r == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let pixels = wic().and_then(|wic| premultiplied(&wic, &wic.CreateBitmapFromHICON(info.hIcon)?.into()));
        let _ = DestroyIcon(info.hIcon);
        g.dc.CreateBitmapFromWicBitmap(&pixels.ok()?, None).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_order_follows_the_toggles() {
        let mut s = Settings::default();
        assert_eq!(nav_keys(&s), vec![Page::Ai, Page::Music, Page::Shelf]);
        s.page_music = false;
        assert_eq!(nav_keys(&s), vec![Page::Ai, Page::Shelf]);
        s.page_shelf = false;
        assert_eq!(nav_keys(&s), vec![Page::Ai]);
        s.page_music = true;
        assert_eq!(nav_keys(&s), vec![Page::Ai, Page::Music]);
    }

    #[test]
    fn compact_panel_makes_room_for_music_and_shelf() {
        use jayos_core::model::{ProviderId, ProviderSnapshot, ProviderStatus};
        let s = ProviderSnapshot::new(ProviderId::Claude, ProviderStatus::Ok);
        let o = Settings { compact: true, ..Default::default() };
        let v = crate::view::View { cards: vec![crate::view::card_with(&s, &o, chrono::Utc::now())], syncing: false, relay: None };
        let short = crate::ui::draw::panel_height(&v);
        BODY_MIN.with(|c| c.set(182.0));
        assert_eq!(crate::ui::draw::panel_height(&v), short + 62.0);
        BODY_MIN.with(|c| c.set(0.0));
    }
}
