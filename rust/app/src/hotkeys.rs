use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const ID_TOGGLE: i32 = 0x4A01;
pub const ID_REFRESH: i32 = 0x4A02;

pub const TOGGLE_PRESETS: [&str; 4] = ["Ctrl+Alt+F6", "Ctrl+Alt+F11", "Ctrl+Alt+Shift+F6", "Ctrl+Alt+Shift+F11"];
pub const REFRESH_PRESETS: [&str; 4] = ["Ctrl+Alt+F5", "Ctrl+Alt+F10", "Ctrl+Alt+Shift+F5", "Ctrl+Alt+Shift+F12"];

pub fn parse(combo: &str) -> Option<(u32, u32)> {
    let mut mods = 0u32;
    let mut key = None;
    for part in combo.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL.0,
            "alt" => mods |= MOD_ALT.0,
            "shift" => mods |= MOD_SHIFT.0,
            "win" => mods |= MOD_WIN.0,
            k => {
                if key.replace(vk(k)?).is_some() {
                    return None;
                }
            }
        }
    }
    key.filter(|_| mods != 0).map(|k| (mods, k))
}

fn vk(k: &str) -> Option<u32> {
    match (k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()), k.as_bytes()) {
        (Some(n @ 1..=24), _) => Some(VK_F1.0 as u32 + n - 1),
        (_, [b]) if b.is_ascii_alphanumeric() => Some(b.to_ascii_uppercase() as u32),
        _ => None,
    }
}

pub fn register(hwnd: HWND, toggle: &str, refresh: &str) -> Vec<String> {
    let mut failed = Vec::new();
    unregister(hwnd);
    unsafe {
        for (id, combo) in [(ID_TOGGLE, toggle), (ID_REFRESH, refresh)] {
            if let Some((mods, key)) = parse(combo)
                && RegisterHotKey(Some(hwnd), id, HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT, key).is_err()
            {
                failed.push(combo.to_string());
            }
        }
    }
    failed
}

pub fn unregister(hwnd: HWND) {
    for id in [ID_TOGGLE, ID_REFRESH] {
        let _ = unsafe { UnregisterHotKey(Some(hwnd), id) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_combination_is_reported() {
        const C: &str = "Ctrl+Alt+Shift+F23";
        let (ready, done) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let other = std::thread::spawn(move || {
            let failed = register(HWND::default(), C, "");
            ready.0.send(failed).unwrap();
            let _ = done.1.recv();
            unregister(HWND::default());
        });
        assert!(ready.1.recv().unwrap().is_empty());
        assert_eq!(register(HWND::default(), C, "Ctrl+Alt+Shift+F22"), [C]);
        done.0.send(()).unwrap();
        other.join().unwrap();
        assert!(register(HWND::default(), C, "").is_empty(), "free again");
        unregister(HWND::default());
    }

    #[test]
    fn parses_the_presets() {
        assert_eq!(parse("Ctrl+Alt+F6"), Some((MOD_CONTROL.0 | MOD_ALT.0, VK_F6.0 as u32)));
        assert_eq!(parse("Ctrl+Alt+Shift+F12"), Some((MOD_CONTROL.0 | MOD_ALT.0 | MOD_SHIFT.0, VK_F12.0 as u32)));
        for p in TOGGLE_PRESETS.iter().chain(REFRESH_PRESETS.iter()) {
            assert!(parse(p).is_some(), "{p}");
        }
        assert_eq!(parse(""), None);
        assert_eq!(parse("F6"), None, "needs a modifier");
        assert_eq!(parse("Ctrl+Alt+F6+F7"), None);
        assert_eq!(parse("Ctrl+Alt+F99"), None);
        assert_eq!(parse("ctrl + alt + k"), Some((MOD_CONTROL.0 | MOD_ALT.0, b'K' as u32)));
    }
}
