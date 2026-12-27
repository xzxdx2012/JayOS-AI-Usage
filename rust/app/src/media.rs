use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel, sync_channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jayos_core::files::read_json;
use jayos_core::providers::http::url_encode;
use serde_json::Value;
use windows::Foundation::{AsyncOperationCompletedHandler, IAsyncOperation, TypedEventHandler};
use windows::Media::Control::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, IStream};
use windows::Win32::System::WinRT::{CreateStreamOverRandomAccessStream, RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId};
use windows::core::{Interface, PCWSTR, RuntimeType, w};

use crate::lyrics::{first_artist, get, get_json};
use crate::ui::draw::{premultiplied, wic};

const ART_MAX_PX: f32 = 192.0;

#[derive(Debug, PartialEq, Eq)]
pub struct Art {
    pub key: String,
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Controls {
    pub toggle: bool,
    pub next: bool,
    pub prev: bool,
}

impl Controls {
    pub const ALL: Controls = Controls { toggle: true, next: true, prev: true };

    pub fn any(self) -> bool {
        self.toggle || self.next || self.prev
    }

    pub fn allows(self, c: Cmd) -> bool {
        match c {
            Cmd::Toggle => self.toggle,
            Cmd::Next => self.next,
            Cmd::Prev => self.prev,
        }
    }

    fn of(s: &Session) -> Option<Controls> {
        let c = s.GetPlaybackInfo().and_then(|i| i.Controls()).ok()?;
        let on = |r: windows::core::Result<bool>| r.unwrap_or(false);
        Some(Controls { toggle: on(c.IsPlayPauseToggleEnabled()) || on(c.IsPlayEnabled()) || on(c.IsPauseEnabled()), next: on(c.IsNextEnabled()), prev: on(c.IsPreviousEnabled()) })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub controls: Controls,
    pub position: f64,
    pub updated_ms: i64,
    pub duration: f64,
    pub estimated: bool,
    pub key: String,
    pub ne_id: String,
    pub art: Option<Arc<Art>>,
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl Track {
    pub fn active(&self) -> bool {
        !self.title.is_empty() || !self.artist.is_empty()
    }

    pub fn position_at(&self, now_ms: i64) -> f64 {
        let mut pos = self.position;
        if self.playing && self.updated_ms > 0 {
            pos += ((now_ms - self.updated_ms) as f64 / 1000.0).max(0.0);
        }
        if self.duration > 0.0 {
            pos = pos.min(self.duration);
        }
        pos.max(0.0)
    }

    pub fn toggled(&self) -> Track {
        let now = now_ms();
        let playing = !self.playing;
        Track { position: self.position_at(now), playing, updated_ms: if playing { now } else { 0 }, ..self.clone() }
    }
}

pub fn format_time(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "--:--".into();
    }
    let s = secs.floor() as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

#[derive(Default)]
struct Clock {
    key: String,
    said: Option<(f64, i64)>,
    base: f64,
    since: Option<i64>,
}

impl Clock {
    fn at(&mut self, key: &str, said: Option<(f64, i64)>, playing: bool, now: i64) -> (f64, i64) {
        if key != self.key {
            *self = Clock { key: key.into(), ..Clock::default() };
        }
        if said.is_some() && said != self.said {
            let (pos, taken) = said.unwrap_or_default();
            self.said = said;
            self.base = pos;
            self.since = playing.then_some(if (1..=now).contains(&taken) { taken } else { now });
        } else if playing {
            self.since.get_or_insert(now);
        } else if let Some(since) = self.since.take() {
            self.base += (now - since).max(0) as f64 / 1000.0;
        }
        (self.base, self.since.unwrap_or(0))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Toggle,
    Next,
    Prev,
}

#[derive(Clone, Copy)]
enum Msg {
    Changed,
    Song,
    Sessions,
    Cmd(Cmd),
    Quit,
}

pub struct MediaClient {
    tx: Sender<Msg>,
    pub rx: Receiver<Option<Track>>,
}

impl MediaClient {
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let (out, out_rx) = channel();
        let tx2 = tx.clone();
        let _ = std::thread::Builder::new().name("jayos-media".into()).spawn(move || worker(tx2, rx, out, wake));
        Self { tx, rx: out_rx }
    }

    pub fn command(&self, c: Cmd) {
        let _ = self.tx.send(Msg::Cmd(c));
    }
}

impl Drop for MediaClient {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
    }
}

fn wait<T: RuntimeType + 'static>(op: windows::core::Result<IAsyncOperation<T>>, ms: u64) -> Option<T> {
    let op = op.ok()?;
    let (tx, rx) = sync_channel::<()>(1);
    op.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
        let _ = tx.try_send(());
        Ok(())
    }))
    .ok()?;
    rx.recv_timeout(Duration::from_millis(ms)).ok()?;
    op.GetResults().ok()
}

type Session = GlobalSystemMediaTransportControlsSession;
type Manager = GlobalSystemMediaTransportControlsSessionManager;

fn is_playing(s: &Session) -> bool {
    s.GetPlaybackInfo().and_then(|p| p.PlaybackStatus()).is_ok_and(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
}

fn app_id(s: &Session) -> String {
    s.SourceAppUserModelId().map(|h| h.to_string_lossy()).unwrap_or_default()
}

fn is_netease(s: &Session) -> bool {
    app_id(s).to_ascii_lowercase().contains("cloudmusic")
}

fn filetime_to_unix_ms(t: i64) -> i64 {
    (t - 116_444_736_000_000_000) / 10_000
}

fn decode(stream: &IStream, key: &str) -> Option<Art> {
    unsafe {
        let wic = wic().ok()?;
        let frame = wic.CreateDecoderFromStream(stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad).ok()?.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        let s = (ART_MAX_PX / w.max(h) as f32).min(1.0);
        let [w, h] = [w, h].map(|side| ((side as f32 * s).round() as u32).max(1));
        let scaler = wic.CreateBitmapScaler().ok()?;
        scaler.Initialize(&frame, w, h, WICBitmapInterpolationModeHighQualityCubic).ok()?;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        premultiplied(&wic, &scaler).ok()?.CopyPixels(std::ptr::null(), w * 4, &mut pixels).ok()?;
        let mut hash = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&pixels, &mut hash);
        Some(Art { key: format!("{key}#{:x}", std::hash::Hasher::finish(&hash)), w, h, pixels })
    }
}

fn session_art(props: &GlobalSystemMediaTransportControlsSessionMediaProperties, key: &str) -> Option<Art> {
    let ras = wait(props.Thumbnail().ok()?.OpenReadAsync(), 4000)?;
    decode(&unsafe { CreateStreamOverRandomAccessStream(&ras) }.ok()?, key)
}

#[derive(Clone, Debug, Default, PartialEq)]
struct NeTrack {
    id: String,
    name: String,
    artists: String,
    duration: f64,
    album: String,
    pic_url: String,
}

impl NeTrack {
    fn read(v: &Value, artists: &str, album: &str, ms: &str) -> Self {
        let text = |v: &Value| v.as_str().unwrap_or("").to_string();
        let names: Vec<&str> = v[artists].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect();
        NeTrack {
            id: v["id"].as_i64().map_or_else(|| text(&v["id"]), |n| n.to_string()),
            name: text(&v["name"]),
            artists: names.join("/"),
            duration: v[ms].as_f64().unwrap_or(0.0) / 1000.0,
            album: text(&v[album]["name"]),
            pic_url: text(&v[album]["picUrl"]),
        }
    }
}

fn parse_ne_queue(v: &Value) -> Vec<NeTrack> {
    v["list"].as_array().into_iter().flatten().filter_map(|e| e.get("track")).map(|t| NeTrack::read(t, "artists", "album", "duration")).collect()
}

fn parse_ne_search(v: &Value, title: &str) -> Option<NeTrack> {
    let songs = v["result"]["songs"].as_array()?;
    let hit = songs.iter().find(|s| s["name"] == title).or(songs.first())?;
    Some(NeTrack::read(hit, "ar", "al", "dt"))
}

fn find_in_queue<'a>(q: &'a [NeTrack], title: &str, artist: &str) -> Option<&'a NeTrack> {
    let named = || q.iter().filter(|t| !title.is_empty() && t.name == title);
    named().find(|t| t.artists.contains(first_artist(artist))).or_else(|| named().next())
}

fn split_ne_title(t: &str) -> Option<(String, String)> {
    let (title, artist) = t.rsplit_once(" - ")?;
    Some((title.trim().to_string(), artist.trim().to_string()))
}

fn windows_of(class: PCWSTR) -> impl Iterator<Item = (u32, String)> {
    let next = move |after| unsafe { FindWindowExW(None, after, class, None) }.ok();
    std::iter::successors(next(None), move |h| next(Some(*h))).map(|h| {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        (pid, crate::focus::title_of(h))
    })
}

fn ne_window() -> Option<String> {
    let names_a_song = |title: &str| title.contains(" - ");
    let mut main = None;
    for (pid, title) in windows_of(w!("OrpheusBrowserHost")) {
        if names_a_song(&title) {
            return Some(title);
        }
        main.get_or_insert(pid);
    }
    let main = main?;
    windows_of(w!("icon")).take(200).find(|(pid, title)| *pid == main && names_a_song(title)).map(|(_, title)| title)
}

fn ne_audio_peak(known: &mut HashMap<u32, bool>) -> Option<f32> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let speakers = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).ok()?;
        let sessions = |i| speakers.Item(i).ok()?.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok()?.GetSessionEnumerator().ok();
        let lists: Vec<IAudioSessionEnumerator> = (0..speakers.GetCount().ok()?).filter_map(sessions).collect();
        let peak = |(list, i): (&IAudioSessionEnumerator, i32)| {
            let s = list.GetSession(i).ok()?;
            let pid = s.cast::<IAudioSessionControl2>().ok()?.GetProcessId().ok()?;
            let ours = *known.entry(pid).or_insert_with(|| jayos_core::process_image(pid).is_some_and(|p| p.to_ascii_lowercase().ends_with("cloudmusic.exe")));
            if ours { s.cast::<IAudioMeterInformation>().ok()?.GetPeakValue().ok() } else { None }
        };
        lists.iter().flat_map(|l| (0..l.GetCount().unwrap_or(0)).map(move |i| (l, i))).filter_map(peak).reduce(f32::max)
    }
}

struct Answer<T>(Option<T>, Instant);

impl<T: Clone> Answer<T> {
    fn new(found: Option<T>) -> Self {
        Answer(found, Instant::now())
    }

    fn still(&self, now: Instant) -> Option<Option<T>> {
        (self.0.is_some() || now < self.1 + ASK_AGAIN).then(|| self.0.clone())
    }
}

#[derive(Default)]
struct NeState {
    queue_stamp: Option<(SystemTime, u64)>,
    queue: Vec<NeTrack>,
    online: HashMap<String, Answer<NeTrack>>,
    art: Option<(String, Answer<Arc<Art>>)>,
    clock: Clock,
    last_sound: i64,
    pids: HashMap<u32, bool>,
}

impl NeState {
    fn queue(&mut self) -> &[NeTrack] {
        let p = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join(r"NetEase\CloudMusic\webdata\file\playingList");
        if let Ok(m) = std::fs::metadata(&p) {
            let stamp = Some((m.modified().unwrap_or(UNIX_EPOCH), m.len()));
            if self.queue_stamp != stamp {
                self.queue_stamp = stamp;
                self.queue = read_json(&p).map(|v| parse_ne_queue(&v)).unwrap_or_default();
            }
        }
        &self.queue
    }

    fn track(&mut self, title: &str, artist: &str) -> Option<NeTrack> {
        if let Some(t) = find_in_queue(self.queue(), title, artist) {
            return Some(t.clone());
        }
        let k = format!("{title}|{artist}");
        if let Some(hit) = self.online.get(&k).and_then(|a| a.still(Instant::now())) {
            return hit;
        }
        let q = url_encode(format!("{title} {}", first_artist(artist)).trim());
        let hit = get_json(&format!("https://music.163.com/api/cloudsearch/pc?s={q}&type=1&limit=5"), true).and_then(|v| parse_ne_search(&v, title));
        if self.online.len() > 200 {
            self.online.clear();
        }
        self.online.insert(k, Answer::new(hit.clone()));
        hit
    }

    fn art(&mut self, t: &NeTrack) -> Option<Arc<Art>> {
        if t.pic_url.is_empty() {
            return None;
        }
        if let Some((url, art)) = &self.art
            && *url == t.pic_url
            && let Some(art) = art.still(Instant::now())
        {
            return art;
        }
        let url = format!("{}?param=300y300", t.pic_url.replacen("http:", "https:", 1));
        let art = get(&url, true).and_then(|b| decode(&unsafe { SHCreateMemStream(Some(&b)) }?, &t.pic_url)).map(Arc::new);
        self.art = Some((t.pic_url.clone(), Answer::new(art.clone())));
        art
    }

    fn sample_audio(&mut self) {
        if ne_audio_peak(&mut self.pids).is_some_and(|p| p > 0.0005) {
            self.last_sound = now_ms();
        }
    }

    fn sounding(&self) -> bool {
        now_ms() - self.last_sound < 1500
    }
}

#[derive(Default)]
struct Watch {
    mgr: Option<Manager>,
    tokens: (i64, i64),
    hooked: Vec<(Session, i64, i64, i64)>,
    shown: Option<Session>,
    art: Option<Arc<Art>>,
    art_key: String,
    art_looks: u8,
    clock: Clock,
    ne: NeState,
    ne_fallback: bool,
}

fn tell<S: RuntimeType + 'static, A: RuntimeType + 'static>(tx: &Sender<Msg>, msg: Msg) -> TypedEventHandler<S, A> {
    let tx = tx.clone();
    TypedEventHandler::new(move |_, _| {
        let _ = tx.send(msg);
        Ok(())
    })
}

impl Watch {
    fn connect(&mut self, tx: &Sender<Msg>) {
        self.mgr = wait(Manager::RequestAsync(), 6000);
        if let Some(m) = &self.mgr {
            self.tokens.0 = m.SessionsChanged(&tell(tx, Msg::Sessions)).unwrap_or(0);
            self.tokens.1 = m.CurrentSessionChanged(&tell(tx, Msg::Changed)).unwrap_or(0);
        }
        self.rehook(tx);
    }

    fn rehook(&mut self, tx: &Sender<Msg>) {
        self.unhook();
        for s in self.mgr.iter().filter_map(|m| m.GetSessions().ok()).flatten() {
            let a = s.MediaPropertiesChanged(&tell(tx, Msg::Song));
            let b = s.PlaybackInfoChanged(&tell(tx, Msg::Changed));
            let c = s.TimelinePropertiesChanged(&tell(tx, Msg::Changed));
            if let (Ok(a), Ok(b), Ok(c)) = (a, b, c) {
                self.hooked.push((s, a, b, c));
            }
        }
    }

    fn unhook(&mut self) {
        for (s, a, b, c) in self.hooked.drain(..) {
            let _ = s.RemoveMediaPropertiesChanged(a);
            let _ = s.RemovePlaybackInfoChanged(b);
            let _ = s.RemoveTimelinePropertiesChanged(c);
        }
    }

    fn pick(&self) -> Result<Option<Session>, Busy> {
        let Some(mgr) = &self.mgr else { return Ok(None) };
        let all: Vec<Session> = mgr.GetSessions().map_err(|_| Busy)?.into_iter().collect();
        let shown = self.shown.as_ref().map(app_id);
        let wanted: [&dyn Fn(&Session) -> bool; 4] = [&|s| is_playing(s) && is_netease(s), &is_playing, &|s| shown.as_ref().is_some_and(|id| *id == app_id(s)), &is_netease];
        let found = wanted.iter().find_map(|fits| all.iter().find(|s| fits(s)).cloned());
        Ok(found.or_else(|| mgr.GetCurrentSession().ok()))
    }

    fn read(&mut self) -> Result<Option<Track>, Busy> {
        let s = self.pick()?;
        self.shown = s.clone();
        let session_playing = s.as_ref().is_some_and(is_playing);
        let session_ne = s.as_ref().is_some_and(is_netease);
        let was = std::mem::take(&mut self.ne_fallback);
        if !session_ne
            && !session_playing
            && let Some(window) = ne_window()
            && let Some((title, artist)) = split_ne_title(&window)
        {
            if !was {
                self.ne.sample_audio();
            }
            if s.is_none() || was || self.ne.sounding() {
                self.ne_fallback = true;
                return Ok(Some(self.read_ne(&window, title, artist)));
            }
        }
        let Some(s) = s else { return Ok(None) };
        let props = wait(s.TryGetMediaPropertiesAsync(), 4000).ok_or(Busy)?;
        let controls = Controls::of(&s).ok_or(Busy)?;
        let text = |r: windows::core::Result<windows::core::HSTRING>| r.map(|h| h.to_string_lossy()).unwrap_or_default();
        let (title, artist, mut album) = (text(props.Title()), text(props.Artist()), text(props.AlbumTitle()));
        if title.is_empty() && artist.is_empty() {
            return Ok(None);
        }
        let key = format!("{artist}|{title}|{album}");
        if key != self.art_key {
            self.art_key = key.clone();
            self.art = None;
            self.art_looks = 0;
        }
        if self.art_looks < ART_LOOKS {
            self.art_looks += 1;
            if let Some(a) = session_art(&props, &key)
                && self.art.as_ref().is_none_or(|old| old.key != a.key)
            {
                self.art = Some(Arc::new(a));
            }
        }
        let mut art = self.art.clone();
        let mut duration = 0.0;
        let mut said = None;
        if let Ok(tl) = s.GetTimelineProperties() {
            let ticks = |r: windows::core::Result<windows::Foundation::TimeSpan>| r.map_or(0, |t| t.duration);
            let start = ticks(tl.StartTime());
            let secs = |t: i64| ((t - start) as f64 / 1e7).max(0.0);
            duration = secs(ticks(tl.EndTime()));
            let position = secs(ticks(tl.Position()));
            let updated = tl.LastUpdatedTime().map_or(0, |t| filetime_to_unix_ms(t.universal_time));
            said = (duration > 0.0 || position > 0.0).then_some((position, updated));
        }
        let mut ne_id = String::new();
        if session_ne && let Some(t) = self.ne.track(&title, &artist) {
            if duration <= 0.0 {
                duration = t.duration;
            }
            if art.is_none() {
                art = self.ne.art(&t);
            }
            if album.is_empty() {
                album = t.album;
            }
            ne_id = t.id;
        }
        let (position, updated_ms) = self.clock.at(&key, said, session_playing, now_ms());
        Ok(Some(Track { app: app_id(&s), title, artist, album, playing: session_playing, controls, position, updated_ms, duration, estimated: said.is_none(), key, ne_id, art }))
    }

    fn read_ne(&mut self, window: &str, title: String, artist: String) -> Track {
        let now = now_ms();
        let playing = self.ne.sounding();
        let (position, updated_ms) = self.ne.clock.at(window, None, playing, if playing { now } else { self.ne.last_sound });
        let t = self.ne.track(&title, &artist).unwrap_or_default();
        let art = self.ne.art(&t);
        Track {
            app: "cloudmusic.exe".into(),
            key: format!("{artist}|{title}|{}", t.album),
            title,
            artist,
            album: t.album,
            playing,
            controls: Controls::default(),
            position,
            updated_ms,
            duration: t.duration,
            estimated: true,
            ne_id: t.id,
            art,
        }
    }

    fn command(&mut self, c: Cmd) {
        if self.ne_fallback {
            return;
        }
        let Some(s) = self.shown.clone().or_else(|| self.pick().ok().flatten()) else { return };
        let op = match c {
            Cmd::Toggle => s.TryTogglePlayPauseAsync(),
            Cmd::Next => s.TrySkipNextAsync(),
            Cmd::Prev => s.TrySkipPreviousAsync(),
        };
        wait(op, 3000);
    }
}

struct Busy;

const ASK_AGAIN: Duration = Duration::from_secs(60);
const GONE_AFTER: Duration = Duration::from_millis(2500);

#[derive(Default)]
struct Shown {
    track: Option<Track>,
    again: bool,
    gone: Option<Instant>,
}

impl Shown {
    fn take(&mut self, t: Option<Track>, now: Instant) -> Result<bool, Busy> {
        if t.is_some() {
            self.gone = None;
        } else if self.track.is_some() && now.duration_since(*self.gone.get_or_insert(now)) < GONE_AFTER {
            return Err(Busy);
        }
        let news = std::mem::take(&mut self.again) || self.track != t;
        self.track = t;
        Ok(news)
    }
}

const ART_LOOKS: u8 = 4;
const MANAGER_AGAIN: Duration = Duration::from_secs(10);

fn worker(tx: Sender<Msg>, rx: Receiver<Msg>, out: Sender<Option<Track>>, wake: impl Fn()) {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let mut w = Watch::default();
    w.connect(&tx);
    let mut next_connect = Instant::now() + MANAGER_AGAIN;
    let mut shown = Shown::default();
    let mut rechecks: Vec<Instant> = Vec::new();
    let mut next_poll = Instant::now();
    let mut next_audio = Instant::now();
    let ms = Duration::from_millis;
    loop {
        let now = Instant::now();
        if w.mgr.is_none() && now >= next_connect {
            w.connect(&tx);
            next_connect = Instant::now() + MANAGER_AGAIN;
        }
        let waiting = rechecks.len();
        rechecks.retain(|t| *t > now);
        shown.again |= waiting > 0 && rechecks.is_empty();
        let mut due = now >= next_poll || rechecks.len() < waiting;
        if w.ne_fallback && now >= next_audio {
            next_audio = now + ms(250);
            w.ne.sample_audio();
            due = true;
        }
        if due {
            match w.read().and_then(|t| shown.take(t, now)) {
                Err(Busy) => next_poll = now + ms(500),
                Ok(news) => {
                    next_poll = now + ms(if w.ne_fallback { 1000 } else { 2000 });
                    if news {
                        if out.send(shown.track.clone()).is_err() {
                            break;
                        }
                        wake();
                    }
                }
            }
        }
        let mut wake_at = rechecks.iter().copied().fold(next_poll, Instant::min);
        if w.ne_fallback {
            wake_at = wake_at.min(next_audio);
        }
        match rx.recv_timeout(wake_at.saturating_duration_since(Instant::now())) {
            Ok(Msg::Quit) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Msg::Cmd(c)) => {
                w.command(c);
                let n = Instant::now();
                rechecks.extend([120, 400, 1000].map(|after| n + ms(after)));
            }
            Ok(Msg::Sessions) => {
                w.rehook(&tx);
                next_poll = Instant::now() + ms(40);
            }
            Ok(msg @ (Msg::Changed | Msg::Song)) => {
                if matches!(msg, Msg::Song) {
                    w.art_looks = 0;
                }
                next_poll = next_poll.min(Instant::now() + ms(40));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
    w.unhook();
    if let Some(m) = &w.mgr {
        let _ = m.RemoveSessionsChanged(w.tokens.0);
        let _ = m.RemoveCurrentSessionChanged(w.tokens.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_counts_played_time_only() {
        let mut c = Clock::default();
        assert_eq!(c.at("a", Some((10.0, 1000)), true, 3000), (10.0, 1000));
        assert_eq!(c.at("a", Some((10.0, 1000)), true, 9000), (10.0, 1000));
        assert_eq!(c.at("a", Some((10.0, 1000)), false, 11_000), (20.0, 0));
        assert_eq!(c.at("a", Some((10.0, 1000)), true, 71_000), (20.0, 71_000));
        assert_eq!(c.at("a", Some((50.0, 80_000)), true, 80_100), (50.0, 80_000));
        assert_eq!(c.at("a", Some((55.0, 90_000)), false, 90_100), (55.0, 0));
        assert_eq!(c.at("b", Some((3.0, -11_644_473_600_000)), true, 100_000), (3.0, 100_000));
        assert_eq!(c.at("c", None, true, 200_000), (0.0, 200_000));
        assert_eq!(c.at("c", None, false, 204_000), (4.0, 0));
    }

    #[test]
    fn position_advances_only_while_playing() {
        let mut t = Track { title: "x".into(), position: 10.0, updated_ms: 1_000_000, duration: 30.0, playing: true, ..Default::default() };
        assert!((t.position_at(1_005_000) - 15.0).abs() < 1e-9);
        assert!((t.position_at(1_100_000) - 30.0).abs() < 1e-9);
        assert!((t.position_at(999_000) - 10.0).abs() < 1e-9);
        t.playing = false;
        assert!((t.position_at(1_005_000) - 10.0).abs() < 1e-9);
        assert!(t.active());
        assert!(!Track::default().active());
    }

    #[test]
    fn toggling_keeps_the_position() {
        let t = Track { title: "x".into(), position: 3.0, updated_ms: now_ms() - 2000, playing: true, ..Default::default() };
        let p = t.toggled();
        assert!(!p.playing && p.updated_ms == 0 && (p.position - 5.0).abs() < 0.2);
        assert!(p.toggled().playing);
    }

    #[test]
    fn a_short_silence_keeps_the_song() {
        let (t, mut s) = (Instant::now(), Shown::default());
        let mut at = |ms, title: &str| s.take((!title.is_empty()).then(|| Track { title: title.into(), ..Default::default() }), t + Duration::from_millis(ms)).ok();
        assert_eq!(at(0, ""), Some(false), "nothing was shown: nothing to keep");
        assert_eq!(at(0, "a"), Some(true));
        assert_eq!(at(1000, "a"), Some(false));
        assert_eq!(at(2000, ""), None);
        assert_eq!(at(4000, ""), None);
        assert_eq!(at(4600, ""), Some(true));
        assert_eq!(at(4700, ""), Some(false));
    }

    #[test]
    fn a_player_closed_right_after_a_command_leaves_the_notch() {
        let (t, song) = (Instant::now(), Track { title: "a".into(), ..Default::default() });
        let mut s = Shown { track: Some(song.clone()), ..Default::default() };
        s.again = true;
        assert!(s.take(None, t).is_err());
        assert_eq!(s.take(None, t + GONE_AFTER).ok(), Some(true));
        let mut s = Shown { track: Some(song.clone()), again: true, gone: None };
        assert_eq!(s.take(Some(song.clone()), t).ok(), Some(true), "told again: the button had guessed");
        assert_eq!(s.take(Some(song), t).ok(), Some(false));
    }

    #[test]
    fn a_failed_request_is_made_again_later() {
        let (found, failed) = (Answer::new(Some(1)), Answer::<i32>::new(None));
        assert_eq!((found.still(failed.1), failed.still(failed.1)), (Some(Some(1)), Some(None)));
        assert_eq!((found.still(failed.1 + ASK_AGAIN * 2), failed.still(failed.1 + ASK_AGAIN)), (Some(Some(1)), None));
    }

    #[test]
    fn covers_are_scaled_down() {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.unwrap();
        let art = decode(&unsafe { SHCreateMemStream(Some(include_bytes!("../assets/claude.png"))) }.unwrap(), "k").unwrap();
        assert!(art.key.starts_with("k#") && art.w.max(art.h) <= ART_MAX_PX as u32);
        assert_eq!(art.pixels.len() as u32, art.w * art.h * 4);
    }

    #[test]
    fn formats_times() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(187.9), "3:07");
        assert_eq!(format_time(3725.0), "62:05");
        assert_eq!(format_time(-1.0), "--:--");
    }

    #[test]
    fn netease_queue_and_search() {
        let q: Value = serde_json::json!({ "list": [
            { "track": { "id": 1, "name": "晴天", "duration": 269000, "artists": [{ "name": "周杰伦" }], "album": { "name": "叶惠美", "picUrl": "http://p1/x.jpg" } } },
            { "track": { "id": 2, "name": "晴天", "duration": 200000, "artists": [{ "name": "别人" }], "album": { "name": "翻唱" } } },
            { "other": 1 }
        ]});
        let tracks = parse_ne_queue(&q);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].duration, 269.0);
        assert_eq!(tracks[0].pic_url, "http://p1/x.jpg");
        assert_eq!(find_in_queue(&tracks, "晴天", "别人").unwrap().id, "2");
        assert_eq!(find_in_queue(&tracks, "晴天", "周杰伦/费玉清").unwrap().id, "1");
        assert_eq!(find_in_queue(&tracks, "雨天", ""), None);

        let s: Value = serde_json::json!({ "result": { "songs": [
            { "id": 9, "name": "Other", "dt": 1000, "ar": [{ "name": "A" }], "al": { "name": "Al", "picUrl": "u" } },
            { "id": 10, "name": "Wanted", "dt": 245500, "ar": [{ "name": "B" }, { "name": "C" }], "al": { "name": "Al2", "picUrl": "u2" } }
        ]}, "code": 200 });
        let hit = parse_ne_search(&s, "Wanted").unwrap();
        assert_eq!((hit.id.as_str(), hit.artists.as_str(), hit.duration), ("10", "B/C", 245.5));
        assert_eq!(parse_ne_search(&s, "Nope").unwrap().id, "9");
        assert_eq!(parse_ne_search(&serde_json::json!({ "code": 200 }), "x"), None);
    }

    #[test]
    fn splits_netease_window_titles() {
        assert_eq!(split_ne_title("晴天 - 周杰伦"), Some(("晴天".into(), "周杰伦".into())));
        assert_eq!(split_ne_title("A - B - C"), Some(("A - B".into(), "C".into())));
        assert_eq!(split_ne_title("网易云音乐"), None);
        assert_eq!(split_ne_title("no dash"), None);
    }

    #[test]
    #[ignore = "controls the player that is running"]
    fn live_media_control() {
        unsafe { std::env::set_var("JAYOS_NO_NET", "1") };
        let c = MediaClient::start(|| {});
        let until = |what: &str, ok: &dyn Fn(&Track) -> bool| {
            let end = Instant::now() + Duration::from_secs(8);
            while Instant::now() < end {
                if let Ok(Some(t)) = c.rx.recv_timeout(Duration::from_millis(500))
                    && ok(&t)
                {
                    println!("{what}: {} playing={} {:?}", t.title, t.playing, t.controls);
                    return t;
                }
            }
            panic!("{what}: nothing happened");
        };
        let first = until("start", &|t| t.playing && t.controls == Controls::ALL);
        c.command(Cmd::Toggle);
        until("pause", &|t| !t.playing);
        c.command(Cmd::Toggle);
        until("resume", &|t| t.playing);
        c.command(Cmd::Next);
        until("next", &|t| t.title != first.title);
        c.command(Cmd::Prev);
        until("back", &|t| t.title == first.title);
    }

    #[test]
    fn filetime_conversion() {
        assert_eq!(filetime_to_unix_ms(116_444_736_000_000_000), 0);
        assert_eq!(filetime_to_unix_ms(116_444_736_000_000_000 + 10_000_000), 1000);
    }
}
