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

pub(super) fn schedule_update_check() {
    let on = with_app(|a| a.settings.auto_update_check).unwrap_or(false);
    let Some(hwnd) = main_hwnd() else { return };
    if on && (live() || std::env::var_os("JAYOS_UPDATE_FIXTURE").is_some()) {
        kit::arm(hwnd, T_UPDATE, crate::update::AUTO_FIRST_SECS * 1000);
    } else {
        kit::disarm(hwnd, T_UPDATE);
    }
}
