use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification};
use windows::Win32::System::Threading::WaitForSingleObject;

#[derive(Default)]
pub struct Watch {
    dir: PathBuf,
    handle: Option<HANDLE>,
}

impl Watch {
    pub fn wait(&mut self, dir: &Path, most: Duration) -> bool {
        let fresh = self.dir != dir;
        if fresh {
            self.close();
            self.dir = dir.to_path_buf();
        }
        if self.handle.is_none() && dir.is_dir() {
            let wide = jayos_core::wide(&dir.as_os_str().to_string_lossy());
            self.handle = unsafe { FindFirstChangeNotificationW(windows::core::PCWSTR(wide.as_ptr()), true, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE) }.ok();
        }
        let Some(h) = self.handle else {
            std::thread::sleep(most);
            return true;
        };
        let changed = unsafe { WaitForSingleObject(h, most.as_millis() as u32) } == WAIT_OBJECT_0;
        if changed {
            std::thread::sleep(Duration::from_millis(150));
            if unsafe { FindNextChangeNotification(h) }.is_err() {
                self.close();
            }
        }
        changed || fresh
    }

    fn close(&mut self) {
        if let Some(h) = self.handle.take() {
            unsafe {
                let _ = FindCloseChangeNotification(h);
            }
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wakes_for_a_letter_in_an_inbox_and_sleeps_otherwise() {
        let d = crate::mailbox::tests::tmp("watch");
        let mut w = Watch::default();
        let ms = Duration::from_millis;
        assert!(w.wait(&d, ms(10)), "a new folder counts as changed");
        assert!(!w.wait(&d, ms(100)));
        std::fs::write(d.join("给GPT").join("001.md"), "x").unwrap();
        assert!(w.wait(&d, ms(3000)));
        while w.wait(&d, ms(200)) {}
        assert!(!w.wait(&d, ms(100)));
        assert!(w.wait(&d.join("gone"), ms(10)), "no such folder: cannot tell");
    }
}
