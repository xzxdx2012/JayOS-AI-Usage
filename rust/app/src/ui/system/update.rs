use super::*;

pub(super) fn start_update_check(manual: bool) -> bool {
    let Some(hwnd) = main_hwnd() else { return false };
    let busy = sys(|s| {
        s.manual |= manual;
        std::mem::replace(&mut s.checking, true)
    });
    if busy {
        return false;
    }
    let h = hwnd.0 as isize;
    let fixture = std::env::var_os("JAYOS_UPDATE_FIXTURE");
    let online = live();
    std::thread::spawn(move || {
        let fetch = move || match fixture {
            Some(p) => std::fs::read(p).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string())),
            None if online => crate::update::fetch_github(),
            None => Err("offline test run".into()),
        };
        let r = crate::update::check_with(fetch, crate::update::current());
        *jayos_core::lock(&UPDATE_RESULT) = Some(r);
        kit::tell(HWND(h as *mut _), WM_APP_UPDATE, 0);
    });
    true
}

pub(super) fn on_update_result() {
    let Some(r) = jayos_core::lock(&UPDATE_RESULT).take() else { return };
    let manual = sys(|s| {
        s.checking = false;
        if let Ok(rel) = &r {
            s.update = rel.clone();
        }
        std::mem::take(&mut s.manual)
    });
    if manual {
        match &r {
            Ok(Some(rel)) => notice(tf("Update to {0}", &[&rel.version]), 6),
            Ok(None) => notice(tf("Up to date ({0})", &[&crate::update::shown()]), 5),
            Err(_) => notice(t("Update check failed"), 6),
        }
    }
    with_app(|a| a.frame());
    exec(vec![Cmd::Sync]);
}

fn install_update(file: &SetupFile) -> std::result::Result<(), String> {
    use std::os::windows::process::CommandExt;
    let exe = crate::setup::download_path(&crate::setup::Env::real(), &crate::install::stamp());
    crate::update::download(file, &exe)?;
    let mut updater = std::process::Command::new(&exe).arg("update").creation_flags(0x0000_0008).spawn().map_err(|e| e.to_string())?;
    updater.wait().map(drop).map_err(|e| e.to_string())
}

pub(super) fn start_update(file: SetupFile) {
    let Some(hwnd) = main_hwnd() else { return };
    let h = hwnd.0 as isize;
    sys(|s| s.loading = true);
    std::thread::spawn(move || {
        let _ = install_update(&file);
        kit::tell(HWND(h as *mut _), WM_APP_UPDATE, 1);
    });
}

pub(super) fn on_update_failed() {
    sys(|s| {
        s.loading = false;
        if let Some(r) = &mut s.update {
            r.setup = None;
        }
    });
    notice(t("The update did not work. Click again to open the download page."), 8);
    with_app(|a| a.frame());
}

pub(super) fn schedule_update_check() {
    let on = with_app(|a| a.settings.auto_update_check).unwrap_or(false);
    let Some(hwnd) = main_hwnd() else { return };
    if on && (live() || std::env::var_os("JAYOS_UPDATE_FIXTURE").is_some()) {
        kit::arm(hwnd, T_UPDATE, crate::update::AUTO_FIRST_SECS * 1000);
    } else {
        kit::disarm(hwnd, T_UPDATE);
    }
}
