use super::*;

pub(super) fn register_hotkeys(s: &Settings) {
    if !live() {
        return;
    }
    if let Some(hwnd) = main_hwnd() {
        let taken = crate::hotkeys::register(hwnd, &s.toggle_hotkey, &s.refresh_hotkey);
        if !taken.is_empty() {
            let body = tf("{0} is in use by another app. Pick another one in Settings, System, Hotkeys.", &[&taken.join(", ")]);
            if !balloon(&t("Hotkey not available"), &body, true) {
                notice(body, 8);
            }
        }
        sys(|x| x.hotkeys_taken = taken);
    }
}

pub(super) extern "system" fn sys_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match (msg, wp.0) {
        (WM_APP_TRAY, _) => match lp.0 as u32 & 0xFFFF {
            WM_LBUTTONDBLCLK => sys(|s| s.skip_up = true),
            WM_LBUTTONUP if !sys(|s| std::mem::take(&mut s.skip_up)) => toggle_visible(),
            WM_RBUTTONUP | WM_CONTEXTMENU => tray_menu(),
            _ => {}
        },
        (WM_APP_CMD, _) => exec(sys(|s| std::mem::take(&mut s.queue))),
        (WM_APP_UPDATE, 0) => on_update_result(),
        (WM_APP_UPDATE, _) => on_update_failed(),
        (WM_HOTKEY, id) => match id as i32 {
            crate::hotkeys::ID_TOGGLE => toggle_visible(),
            crate::hotkeys::ID_REFRESH => _ = with_app(|a| a.backend.act(Action::Refresh(None))),
            _ => {}
        },
        (WM_TIMER, T_DATA) => {
            if sys(tray_retry_due) {
                tray_add();
            }
            with_app(|a| a.sys_data_tick());
        }
        (WM_TIMER, T_UPDATE) => {
            kit::arm(hwnd, T_UPDATE, crate::update::AUTO_EVERY_SECS * 1000);
            if with_app(|a| a.settings.auto_update_check) == Some(true) && update_available().is_none() {
                start_update_check(false);
            }
        }
        (WM_TIMER, T_TIDY) => {
            kit::arm(hwnd, T_TIDY, crate::mailtidy::EVERY_SECS * 1000);
            crate::mailtidy::run();
        }
        (WM_TIMER, T_NOTICE) => {
            let expired = sys(|s| {
                let over = s.notice.as_ref().is_none_or(|n| n.1.is_some_and(|until| Instant::now() >= until));
                s.notice.take_if(|_| over);
                over
            });
            if expired {
                kit::disarm(hwnd, T_NOTICE);
                with_app(|a| a.frame());
            }
        }
        (WM_TIMER | WM_CLOSE, _) => {}
        (m, _) if m != 0 && sys(|s| s.taskbar_created == m) => {
            sys(|s| s.tray = false);
            tray_add();
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}
