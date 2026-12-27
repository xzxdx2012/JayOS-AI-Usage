use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, SystemTime};

use jayos_core::files::{drop_left_over, read_json, write_atomic};
use jayos_core::providers::http::{request, url_encode};
use serde_json::Value;

pub const LEAD_SECS: f64 = 0.25;
const MISS_TTL: Duration = Duration::from_secs(6 * 3600);
const CACHE_MAX_FILES: usize = 400;
const CACHE_KEEP_FILES: usize = 300;

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub t: f64,
    pub text: String,
}

pub fn parse_lrc(text: &str) -> Vec<Line> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let mut times = Vec::new();
        let mut lyric = String::new();
        let mut rest = raw;
        while let Some(i) = rest.find('[') {
            if let Some((t, len)) = time_tag(&rest[i..]) {
                lyric.push_str(&rest[..i]);
                times.push(t);
                rest = &rest[i + len..];
            } else {
                lyric.push_str(&rest[..=i]);
                rest = &rest[i + 1..];
            }
        }
        lyric.push_str(rest);
        out.extend(times.into_iter().map(|t| Line { t, text: lyric.trim().to_string() }));
    }
    out.sort_by(|a, b| a.t.total_cmp(&b.t));
    out
}

fn digits(s: &str, most: usize) -> Option<f64> {
    if s.len() <= most && s.bytes().all(|c| c.is_ascii_digit()) { s.parse().ok() } else { None }
}

fn time_tag(s: &str) -> Option<(f64, usize)> {
    let close = s.find(']')?;
    let (minutes, rest) = s[1..close].split_once(':')?;
    let (secs, frac) = rest.split_once(['.', ':']).unwrap_or((rest, "0"));
    let t = digits(minutes, 3)? * 60.0 + digits(secs, 2)? + digits(frac, 3)? / 10f64.powi(frac.len() as i32);
    Some((t, close + 1))
}

pub fn index_at(lines: &[Line], pos: f64) -> i32 {
    let p = pos + LEAD_SECS;
    let n = lines.partition_point(|l| l.t <= p);
    n as i32 - 1
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub synced: String,
    pub plain: String,
    pub instrumental: bool,
    pub source: String,
}

impl Found {
    pub fn found(&self) -> bool {
        !self.synced.is_empty() || !self.plain.is_empty() || self.instrumental
    }

    fn to_json(&self) -> Value {
        serde_json::json!({
            "synced": self.synced, "plain": self.plain, "instrumental": self.instrumental,
            "found": self.found(), "source": self.source,
        })
    }

    fn read(v: &Value, synced: &str, plain: &str, source: &str) -> Self {
        let text = |key: &str| v[key].as_str().unwrap_or("").to_string();
        Found { synced: text(synced), plain: text(plain), instrumental: v["instrumental"] == true, source: source.into() }
    }

    fn lrclib(v: &Value) -> Self {
        Self::read(v, "syncedLyrics", "plainLyrics", "lrclib")
    }

    pub fn lines(&self) -> Vec<Line> {
        let lines = parse_lrc(&self.synced);
        if lines.is_empty() && self.instrumental {
            return vec![Line { t: 0.0, text: crate::i18n::t("♪ Instrumental") }];
        }
        lines
    }
}

fn parse_netease(v: &Value) -> Option<Found> {
    let source = "netease".to_string();
    match v["lrc"]["lyric"].as_str() {
        Some(lrc) if !parse_lrc(lrc).is_empty() => Some(Found { synced: lrc.into(), source, ..Default::default() }),
        _ if v["nolyric"] == true => Some(Found { instrumental: true, source, ..Default::default() }),
        _ => None,
    }
}

fn parse_lrclib_get(v: &Value) -> Option<Found> {
    Some(Found::lrclib(v)).filter(|f| !f.synced.is_empty() || !f.plain.is_empty())
}

fn parse_lrclib_search(v: &Value) -> Option<Found> {
    let all: Vec<Found> = v.as_array()?.iter().map(Found::lrclib).collect();
    all.iter().find(|f| !f.synced.is_empty()).or(all.first()).cloned()
}

pub fn first_artist(artist: &str) -> &str {
    artist.split(['/', ',', '、', '&']).next().unwrap_or("").trim()
}

fn cache_file(dir: &Path, key: &str) -> PathBuf {
    let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325, |h: u64, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3));
    dir.join(format!("{hash:016x}.json"))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub key: String,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub duration: f64,
    pub ne_id: String,
}

fn read_cache(dir: &Path, key: &str, now: SystemTime) -> Option<Found> {
    let p = cache_file(dir, key);
    let v: Value = read_json(&p)?;
    let f = Found::read(&v, "synced", "plain", v["source"].as_str().unwrap_or(""));
    let age = || now.duration_since(std::fs::metadata(&p).ok()?.modified().ok()?).ok();
    (f.found() || age()? < MISS_TTL).then_some(f)
}

fn write_cache(dir: &Path, key: &str, f: &Found) {
    let _ = write_atomic(&cache_file(dir, key), f.to_json().to_string().as_bytes());
    prune(dir, CACHE_MAX_FILES, CACHE_KEEP_FILES);
}

fn prune(dir: &Path, max: usize, keep: usize) {
    drop_left_over(dir);
    let mut files: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH), e.path()))
        .collect();
    if files.len() > max {
        files.sort();
        files.iter().rev().skip(keep).for_each(|(_, p)| {
            let _ = std::fs::remove_file(p);
        });
    }
}

pub fn get(url: &str, netease: bool) -> Option<Vec<u8>> {
    if std::env::var("JAYOS_NO_NET").is_ok_and(|v| v == "1") {
        return None;
    }
    let mut req = request(url).config().timeout_global(Some(Duration::from_secs(10))).build();
    req = if netease {
        req.header("User-Agent", "Mozilla/5.0").header("Referer", "https://music.163.com/")
    } else {
        req.header("User-Agent", "JayOS-AI-Usage overlay (local desktop app)")
    };
    let mut answer = req.call().ok().filter(|r| r.status().is_success())?;
    answer.body_mut().with_config().limit(4 * 1024 * 1024).read_to_vec().ok()
}

pub fn get_json(url: &str, netease: bool) -> Option<Value> {
    serde_json::from_slice(&get(url, netease)?).ok()
}

fn fetch(q: &Query) -> Option<Found> {
    if !q.ne_id.is_empty()
        && let Some(v) = get_json(&format!("https://music.163.com/api/song/lyric?id={}&lv=1&kv=1&tv=-1", url_encode(&q.ne_id)), true)
        && let Some(f) = parse_netease(&v)
        && !f.synced.is_empty()
    {
        return Some(f);
    }
    let mut query = format!("artist_name={}&track_name={}", url_encode(&q.artist), url_encode(&q.title));
    if !q.album.is_empty() {
        query.push_str(&format!("&album_name={}", url_encode(&q.album)));
    }
    if q.duration > 0.0 {
        query.push_str(&format!("&duration={}", q.duration.round() as i64));
    }
    if let Some(f) = get_json(&format!("https://lrclib.net/api/get?{query}"), false).as_ref().and_then(parse_lrclib_get) {
        return Some(f);
    }
    let search = format!("https://lrclib.net/api/search?track_name={}&artist_name={}", url_encode(&q.title), url_encode(first_artist(&q.artist)));
    get_json(&search, false).map(|v| parse_lrclib_search(&v).unwrap_or_default())
}

const TRIES: u32 = 10;
const AGAIN: Duration = Duration::from_secs(60);

pub struct Lyrics {
    tx: Sender<Query>,
    pub rx: Receiver<(String, Found)>,
}

impl Lyrics {
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        let (tx, qrx) = channel::<Query>();
        let (rtx, rx) = channel();
        std::thread::Builder::new()
            .name("jayos-lyrics".into())
            .spawn(move || {
                let mut tries = 0;
                let mut next = qrx.recv().ok();
                while let Some(q) = next {
                    let q = qrx.try_iter().last().unwrap_or(q);
                    let dir = jayos_core::paths::app_data().join("lyrics");
                    let f = read_cache(&dir, &q.key, SystemTime::now()).or_else(|| fetch(&q).inspect(|f| write_cache(&dir, &q.key, f)));
                    let again = f.is_none() && tries < TRIES;
                    if rtx.send((q.key.clone(), f.unwrap_or_default())).is_err() {
                        break;
                    }
                    wake();
                    let heard = if again { qrx.recv_timeout(AGAIN) } else { qrx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
                    (tries, next) = match heard {
                        Err(RecvTimeoutError::Timeout) => (tries + 1, Some(q)),
                        r => (0, r.ok()),
                    };
                }
            })
            .ok();
        Self { tx, rx }
    }

    pub fn request(&self, q: Query) {
        let _ = self.tx.send(q);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LRC: &str = "[ar:Someone]\n[ti:Song]\n[00:01.50]First line\n[00:05.2]Second\n[00:03.00][00:09.000]Twice\n\n[01:02:345]Late\n[00:12.00]";

    #[test]
    fn parses_lrc_tags_and_sorts() {
        let l = parse_lrc(LRC);
        let all: Vec<_> = l.iter().map(|x| (x.t, x.text.as_str())).collect();
        assert_eq!(all, [(1.5, "First line"), (3.0, "Twice"), (5.2, "Second"), (9.0, "Twice"), (12.0, ""), (62.345, "Late")]);
    }

    #[test]
    fn keeps_cjk_text_and_rejects_bad_tags() {
        let l = parse_lrc("[00:10.00]后来 我总算学会了\n[ab:cd]x\n[0000:10]y\n[00:100]z");
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].text, "后来 我总算学会了");
    }

    #[test]
    fn line_timing_shows_a_quarter_second_early() {
        let l = parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c");
        for (pos, line) in [(0.0, -1), (0.74, -1), (0.75, 0), (1.8, 1), (2.76, 2), (600.0, 2)] {
            assert_eq!(index_at(&l, pos), line, "{pos}");
        }
        assert_eq!(index_at(&[], 5.0), -1);
    }

    #[test]
    fn parses_netease_answers() {
        let hit: Value = serde_json::json!({ "lrc": { "version": 3, "lyric": "[00:00.00] 作词 : 某人\n[00:12.34]歌词" }, "code": 200 });
        let f = parse_netease(&hit).unwrap();
        assert_eq!(f.source, "netease");
        assert_eq!(f.lines().len(), 2);
        let none: Value = serde_json::json!({ "nolyric": true, "code": 200 });
        assert!(parse_netease(&none).unwrap().instrumental);
        let plain: Value = serde_json::json!({ "lrc": { "lyric": "no tags here" }, "code": 200 });
        assert_eq!(parse_netease(&plain), None);
    }

    #[test]
    fn parses_lrclib_answers() {
        let get: Value = serde_json::json!({ "id": 1, "trackName": "x", "syncedLyrics": "[00:01.00]hi", "plainLyrics": "hi", "instrumental": false });
        let f = parse_lrclib_get(&get).unwrap();
        assert_eq!(f.lines()[0].text, "hi");
        let notfound: Value = serde_json::json!({ "code": 404, "name": "TrackNotFound", "message": "Failed" });
        assert_eq!(parse_lrclib_get(&notfound), None);
        let search: Value = serde_json::json!([
            { "plainLyrics": "plain only", "syncedLyrics": null },
            { "plainLyrics": "p", "syncedLyrics": "[00:02.00]synced" }
        ]);
        assert_eq!(parse_lrclib_search(&search).unwrap().synced, "[00:02.00]synced");
        let plain_only: Value = serde_json::json!([{ "plainLyrics": "plain only" }]);
        let f = parse_lrclib_search(&plain_only).unwrap();
        assert!(f.found() && f.lines().is_empty());
        assert_eq!(parse_lrclib_search(&serde_json::json!([])), None);
    }

    #[test]
    fn first_artists() {
        assert_eq!(first_artist("周杰伦/费玉清"), "周杰伦");
        assert_eq!(first_artist("A, B & C"), "A");
    }

    #[test]
    fn cache_keeps_hits_and_expires_misses() {
        let dir = jayos_core::files::Temp::new("lyrics-test");
        let hit = Found { synced: "[00:01.00]a".into(), source: "lrclib".into(), ..Default::default() };
        write_cache(&dir, "k1", &hit);
        write_cache(&dir, "k2", &Found::default());
        let now = SystemTime::now();
        assert_eq!(read_cache(&dir, "k1", now), Some(hit.clone()));
        assert_eq!(read_cache(&dir, "k2", now), Some(Found::default()));
        let later = now + Duration::from_secs(7 * 3600);
        assert_eq!(read_cache(&dir, "k1", later), Some(hit));
        assert_eq!(read_cache(&dir, "k2", later), None);
        assert_eq!(read_cache(&dir, "missing", now), None);
    }

    #[test]
    fn prune_bounds_the_folder() {
        let dir = jayos_core::files::Temp::new("lyrics-prune");
        for i in 0..12 {
            std::fs::write(dir.join(format!("{i}.json")), "{}").unwrap();
        }
        for _ in 0..2 {
            prune(&dir, 10, 6);
            assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 6);
        }
    }
}
