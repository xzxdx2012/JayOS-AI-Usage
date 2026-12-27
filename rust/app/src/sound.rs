use std::path::{Path, PathBuf};

use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_MEMORY, SND_NODEFAULT};
use windows::core::{HSTRING, PCWSTR};

pub const NONE: &str = "none";
pub const DEFAULT: &str = "default";

pub const SYSTEM: [(&str, &str); 5] = [
    ("Windows Notify System Generic.wav", "System notify"),
    ("Windows Notify Messaging.wav", "Message"),
    ("Windows Notify Calendar.wav", "Calendar"),
    ("Windows Proximity Notification.wav", "Proximity"),
    ("chimes.wav", "Chimes"),
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    pub system: Vec<&'static str>,
    pub user: Vec<String>,
}

fn media_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Media")
}

pub fn user_dir() -> PathBuf {
    jayos_core::paths::app_data().join("sounds")
}

fn is_wav(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav"))
}

fn wavs_in(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && is_wav(p)).collect();
    out.sort();
    out
}

pub fn library() -> Library {
    library_in(&media_dir(), &user_dir())
}

fn library_in(media: &Path, user: &Path) -> Library {
    Library {
        system: SYSTEM.iter().map(|s| s.0).filter(|f| media.join(f).is_file()).collect(),
        user: wavs_in(user).iter().filter_map(|p| Some(p.file_name()?.to_str()?.to_string())).collect(),
    }
}

pub fn effective(choice: &str, lib: &Library) -> String {
    let there = choice == NONE
        || choice.strip_prefix("win:").is_some_and(|f| lib.system.contains(&f))
        || choice.strip_prefix("user:").is_some_and(|f| lib.user.iter().any(|u| u == f));
    if there { choice.to_string() } else { DEFAULT.to_string() }
}

fn resolve(choice: &str, media: &Path, user: &Path) -> Option<PathBuf> {
    let c = effective(choice, &library_in(media, user));
    c.strip_prefix("win:").map(|f| media.join(f)).or_else(|| c.strip_prefix("user:").map(|f| user.join(f)))
}

fn muted() -> bool {
    cfg!(test) || std::env::var_os("JAYOS_OFFSCREEN").is_some() || std::env::var_os("JAYOS_DEMO").is_some()
}

pub fn play(choice: &str, urgent: bool) {
    static REQUEST: &[u8] = include_bytes!("../assets/request.wav");
    static DONE: &[u8] = include_bytes!("../assets/done.wav");
    if muted() || choice == NONE {
        return;
    }
    let flags = SND_ASYNC | SND_NODEFAULT;
    let chime = if urgent { REQUEST } else { DONE };
    unsafe {
        let _ = match resolve(choice, &media_dir(), &user_dir()) {
            Some(file) => PlaySoundW(&HSTRING::from(file.as_path()), None, SND_FILENAME | flags),
            None => PlaySoundW(PCWSTR(chime.as_ptr().cast()), None, SND_MEMORY | flags),
        };
    }
}

pub fn import(paths: &[PathBuf], dir: &Path) {
    let files = paths.iter().flat_map(|p| if p.is_dir() { wavs_in(p) } else { vec![p.clone()] });
    for src in files.filter(|p| p.is_file() && is_wav(p)) {
        let (Some(stem), Ok(data)) = (src.file_stem().and_then(|s| s.to_str()), std::fs::read(&src)) else { continue };
        let _ = std::fs::create_dir_all(dir);
        for n in 1..100 {
            let name = if n == 1 { format!("{stem}.wav") } else { format!("{stem} ({n}).wav") };
            let dest = dir.join(name);
            match std::fs::read(&dest) {
                Ok(old) if old == data => break,
                Ok(_) => continue,
                Err(_) => {
                    let _ = std::fs::write(&dest, &data);
                    break;
                }
            }
        }
    }
}

pub fn remove(name: &str, dir: &Path) {
    if Path::new(name).file_name().is_some_and(|f| f == name) && is_wav(Path::new(name)) {
        if !muted() {
            unsafe {
                let _ = PlaySoundW(PCWSTR::null(), None, SND_ASYNC);
            }
        }
        let _ = std::fs::remove_file(dir.join(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jayos_core::files::Temp;

    #[test]
    fn choices_resolve_and_fall_back_to_the_chime() {
        let (media, user) = (Temp::new("sound-media"), Temp::new("sound-user"));
        std::fs::write(media.join("chimes.wav"), "a").unwrap();
        std::fs::write(user.join("mine.wav"), "b").unwrap();
        let r = |c: &str| resolve(c, &media, &user);
        assert_eq!(r("win:chimes.wav"), Some(media.join("chimes.wav")));
        assert_eq!(r("user:mine.wav"), Some(user.join("mine.wav")));
        for chime in [DEFAULT, "user:gone.wav", "win:Windows Notify Calendar.wav", "user:..\\media\\chimes.wav", "junk"] {
            assert_eq!(r(chime), None, "{chime}");
        }
        assert_eq!(effective(NONE, &library_in(&media, &user)), NONE);
        assert_eq!(library_in(&media, &user), Library { system: vec!["chimes.wav"], user: vec!["mine.wav".into()] });
    }

    #[test]
    fn imports_files_and_folders_and_removes() {
        let (from, dir) = (Temp::new("sound-from"), Temp::new("sound-to"));
        let folder = from.join("pack");
        std::fs::create_dir_all(folder.join("deeper")).unwrap();
        std::fs::write(from.join("a.wav"), "1").unwrap();
        std::fs::write(from.join("notes.txt"), "x").unwrap();
        std::fs::write(folder.join("a.wav"), "2").unwrap();
        std::fs::write(folder.join("b.WAV"), "3").unwrap();
        std::fs::write(folder.join("deeper").join("c.wav"), "4").unwrap();
        let paths = vec![from.join("a.wav"), from.join("notes.txt"), folder];
        import(&paths, &dir);
        import(&paths, &dir);
        let names = library_in(&from, &dir).user;
        assert_eq!(names, vec!["a (2).wav", "a.wav", "b.wav"]);
        remove("..\\from\\a.wav", &dir);
        assert!(from.join("a.wav").is_file(), "only names inside the folder");
        remove("a.wav", &dir);
        assert_eq!(library_in(&from, &dir).user, vec!["a (2).wav", "b.wav"]);
    }
}
