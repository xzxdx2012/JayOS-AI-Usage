use super::*;
use crate::clipboard;
use crate::dragdrop;
use crate::lyrics::Query;
use crate::ui::draw;
use crate::ui::{App, State};

impl App {
    pub(super) fn speed(&self) -> f32 {
        if self.settings.anim_fast { crate::ui::motion::FAST_FACTOR } else { 1.0 }
    }

    pub(super) fn kick_anim(&mut self) {
        if !self.pages.anim_timer {
            self.pages.anim_timer = true;
            self.arm_timer(TIMER_ANIM, crate::ui::shell::window::FRAME_MS);
        }
    }

    pub(super) fn expanded(&self) -> bool {
        matches!(self.state, State::Expanded | State::Expanding)
    }

    fn on_page(&self, page: Page) -> bool {
        self.expanded() && self.pages.page == page
    }

    pub(in crate::ui) fn pages_before_frame(&mut self) {
        let notch_visible = matches!(self.state, State::Notch | State::Hold | State::Collapsing);
        let music_visible = self.on_page(Page::Music);
        let compact = draw::is_compact(&self.view);
        let s = &self.settings;
        let pg = &mut self.pages;
        let keys = nav_keys(s);
        if !keys.contains(&pg.page) {
            pg.page = Page::Ai;
            pg.slide = None;
            pg.dot_anim = None;
        }
        if progress(pg.dot_anim) >= 1.0 {
            pg.rest_dot(index_of(&keys, pg.page));
        }
        if !pg.demo {
            let want_media = s.page_music || s.notch_now_playing;
            if want_media && pg.media.is_none() {
                pg.media = Some(MediaClient::start(pg.waker()));
            } else if !want_media && pg.media.is_some() {
                pg.media = None;
                pg.track = None;
            }
            let want_clip = s.clipboard_history && s.page_shelf;
            if want_clip != pg.clip_listening {
                pg.clip_listening = want_clip;
                clipboard::listen(self.hwnd, want_clip);
                if !want_clip {
                    pg.clips.clear();
                }
            }
        }
        self.sync_lyrics();
        let s = &self.settings;
        let pg = &mut self.pages;
        let pill_lyrics = notch_visible && s.notch_now_playing && s.notch_lyrics && s.synced_lyrics && !pg.lines.is_empty();
        let want_tick = pg.playing() && (music_visible || pill_lyrics);
        if want_tick != pg.media_timer {
            pg.media_timer = want_tick;
            if want_tick {
                self.arm_timer(TIMER_MEDIA, MEDIA_TICK_MS);
            } else {
                self.disarm_timer(TIMER_MEDIA);
            }
        }
        let s = &self.settings;
        let pg = &mut self.pages;
        if (!want_tick || pg.pill_line.is_none()) && pg.active() {
            pg.pill_line = Some(pg.notch_text(s));
        }
        let on = [compact, compact && pg.page == Page::Ai, s.page_music, s.page_shelf, s.clipboard_history, pg.active(), pg.lines.is_empty()];
        let layout = Some((on, pg.shelf.files.len(), pg.clips.items.len(), crate::i18n::lang()));
        if layout != pg.layout {
            pg.layout = layout;
            self.pages_relayout(compact);
        }
    }

    fn pages_relayout(&mut self, compact: bool) {
        let s = &self.settings;
        let pg = &self.pages;
        let inner = draw::panel_w(&self.view) - 2.0 * draw::GUTTER;
        let music = if s.page_music { music_height(pg.active(), !pg.lines.is_empty()) } else { 0.0 };
        let shelf = if s.page_shelf { pg.shelf_height(&self.gfx, s, inner) } else { 0.0 };
        let h = body_min(compact, pg.page, music.max(shelf));
        let old = BODY_MIN.replace(h);
        if (old - h).abs() > 0.5 && self.expanded() {
            if h < old {
                self.shell.timers.seen = false;
                self.shell.timers.leave = 0.0;
            }
            crate::ui::kit::tell(self.hwnd, WM_APP_PAGES, 1);
        }
    }

    pub(in crate::ui) fn on_pages_msg(&mut self, wp: usize) {
        if wp == 1 {
            if self.motion.is_some() {
                self.arm_timer(TIMER_RELAYOUT, 120);
            } else if self.expanded() {
                self.retarget();
            }
            return;
        }
        let track = self.pages.media.as_ref().and_then(|m| m.rx.try_iter().last());
        let found = self.pages.lyrics.as_ref().and_then(|l| l.rx.try_iter().last());
        let mut changed = track.is_some();
        if let Some(t) = track {
            self.pages.track = t;
            self.sync_lyrics();
        }
        if let Some((key, f)) = found
            && key == self.pages.lyric_key
        {
            self.pages.new_song(key);
            self.pages.lines = f.lines();
            changed = true;
        }
        if changed {
            self.media_changed();
        }
    }

    fn sync_lyrics(&mut self) {
        let pg = &mut self.pages;
        let key = lyrics_wanted(pg.track.as_ref(), self.settings.synced_lyrics);
        if pg.demo || key == pg.lyric_key {
            return;
        }
        pg.new_song(key.clone());
        if let Some(tr) = pg.track.clone().filter(|_| !key.is_empty()) {
            let wake = pg.waker();
            let query = Query { key, artist: tr.artist, title: tr.title, album: tr.album, duration: tr.duration, ne_id: tr.ne_id };
            pg.lyrics.get_or_insert_with(|| Lyrics::start(wake)).request(query);
        }
    }

    fn media_changed(&mut self) {
        let old_w = self.notch_w;
        self.rebuild_view();
        self.pages.pill_line = Some(self.pages.notch_text(&self.settings));
        self.pages.layout = None;
        if matches!(self.state, State::Notch) && (self.notch_w - old_w).abs() > 0.5 && self.motion.is_none() {
            self.retarget();
        } else {
            self.frame();
        }
    }

    fn pages_media_tick(&mut self) {
        let on_page = self.on_page(Page::Music);
        let folded = !self.expanded();
        let pg = &mut self.pages;
        let now = (pg.lyric_index(), pg.position().floor() as i64);
        let seen = pg.seen.replace(now);
        let mut dirty = on_page && seen != Some(now);
        let mut moves = false;
        if on_page
            && !self.reduce_motion
            && let Some(dir) = lyric_turn(seen, now.0)
        {
            pg.lyric = Some(Anim::new(LYRIC_MS));
            pg.lyric_dir = dir;
            moves = true;
        }
        let text = Some(pg.notch_text(&self.settings));
        if folded && pg.pill_line != text {
            if std::mem::replace(&mut pg.pill_line, text).is_some() {
                pg.pill = Some(Anim::new(PILL_MS));
                moves = true;
            }
            dirty = true;
        }
        if moves {
            self.kick_anim();
        }
        if dirty && self.motion.is_none() {
            self.frame();
        }
    }

    pub(in crate::ui) fn pages_timer(&mut self, id: usize) {
        match id {
            TIMER_ANIM => {
                self.pages.anim_timer = self.pages.animating();
                self.tick(TIMER_ANIM, self.pages.anim_timer);
            }
            TIMER_MEDIA => self.pages_media_tick(),
            TIMER_RELAYOUT => {
                if self.motion.is_none() {
                    self.disarm_timer(TIMER_RELAYOUT);
                    if self.expanded() {
                        self.retarget();
                    }
                }
            }
            TIMER_COPIED => {
                self.disarm_timer(TIMER_COPIED);
                self.frame();
            }
            _ => {}
        }
    }

    pub(in crate::ui) fn pages_start(&mut self) {
        if dragdrop::ole_init() {
            dragdrop::register_if(self.hwnd, || crate::ui::with_app(|a| a.settings.page_shelf) == Some(true), |ev| {
                crate::ui::with_app(|a| a.pages_drop(ev));
            });
        }
        self.pages_before_frame();
    }
}

fn lyrics_wanted(track: Option<&Track>, synced: bool) -> String {
    if synced { track_key(track) } else { String::new() }
}

fn lyric_turn(seen: Option<(i32, i64)>, line: i32) -> Option<f32> {
    let old = seen?.0;
    (old != line).then_some(if line > old { 1.0 } else { -1.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_lyric_line_glides_in_whenever_it_starts() {
        assert_eq!(lyric_turn(None, 3), None, "nothing shown yet");
        assert_eq!(lyric_turn(Some((3, 12)), 3), None);
        assert_eq!(lyric_turn(Some((3, 12)), 4), Some(1.0), "also in the middle of a second");
        assert_eq!(lyric_turn(Some((3, 12)), 1), Some(-1.0));
    }

    #[test]
    fn the_lyrics_switch_works_in_the_middle_of_a_song() {
        let song = Track { key: "a".into(), title: "Song".into(), ..Default::default() };
        assert!(song.active());
        assert_eq!(lyrics_wanted(Some(&song), true), track_key(Some(&song)));
        assert_ne!(lyrics_wanted(Some(&song), true), lyrics_wanted(Some(&song), false));
        assert_eq!(lyrics_wanted(None, true), "");
    }
}
