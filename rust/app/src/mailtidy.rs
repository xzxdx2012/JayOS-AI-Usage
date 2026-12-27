use std::path::PathBuf;
use std::time::SystemTime;

use jayos_hooks::mailbox::{self as mb, Config};

use crate::recycle;

pub const FIRST_SECS: u32 = 120;
pub const EVERY_SECS: u32 = 3600;
const ARCHIVE: &str = "归档";

pub fn learn_titles() {
    mb::learn_titles(&mb::config_path(), |m| crate::harness::title(&m.session).filter(|_| m.agent == "deepseek"));
}

pub fn run() {
    std::thread::spawn(|| {
        learn_titles();
        mb::tidy(&mb::config_path(), &mb::listening_sessions(), &mb::stored(), SystemTime::now(), |cfg, paths| {
            if recycle::has_bin(&cfg.dir) {
                recycle::recycle(paths);
                paths.iter().all(|p| !p.exists())
            } else {
                archive(cfg, paths)
            }
        });
    });
}

fn archive(cfg: &Config, paths: &[PathBuf]) -> bool {
    paths.iter().all(|p| {
        let Ok(inside) = p.strip_prefix(&cfg.dir) else { return false };
        let mut at = cfg.dir.join(ARCHIVE).join(inside);
        if at.exists() {
            at.set_extension(chrono::Local::now().format("%Y%m%d%H%M%S.old").to_string());
        }
        let _ = at.parent().map(std::fs::create_dir_all);
        std::fs::rename(p, at).is_ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_archive_keeps_every_letter() {
        let d = jayos_core::files::Temp::new("archive");
        let cfg = Config { dir: d.to_path_buf(), ..Config::default() };
        let inbox = d.join("A");
        for n in ["one", "two"] {
            std::fs::create_dir_all(&inbox).unwrap();
            std::fs::write(inbox.join("001_x.md"), n).unwrap();
            assert!(archive(&cfg, &[inbox.join("001_x.md")]));
        }
        assert_eq!(std::fs::read_dir(d.join(ARCHIVE).join("A")).unwrap().count(), 2);
        assert!(archive(&cfg, std::slice::from_ref(&inbox)) && !inbox.exists());
        assert!(!archive(&cfg, &[std::env::temp_dir().join("elsewhere")]));
    }
}
