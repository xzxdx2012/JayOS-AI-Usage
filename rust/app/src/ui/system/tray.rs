use jayos_core::wide;

use super::*;

pub(super) fn copy_w<const N: usize>(dst: &mut [u16; N], s: &str) {
    let w: Vec<u16> = s.encode_utf16().take(N - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

pub(super) fn tray_icon() -> Option<HICON> {
    let want = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as u32;
    let bits = crate::ui::kit::ico_image(want)?;
    unsafe { CreateIconFromResourceEx(bits, true, 0x0003_0000, want as i32, want as i32, LR_DEFAULTCOLOR).ok() }
}

fn notify(op: NOTIFY_ICON_MESSAGE, flags: NOTIFY_ICON_DATA_FLAGS, fill: impl FnOnce(&mut NOTIFYICONDATAW)) -> bool {
    let Some(hwnd) = main_hwnd() else { return false };
    let mut d = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: TRAY_ID, uFlags: flags, ..Default::default() };
    fill(&mut d);
    unsafe { Shell_NotifyIconW(op, &d) }.as_bool()
}

pub(super) fn tray_add() {
    let tip = sys(|s| s.tip.clone());
    let icon = tray_icon().unwrap_or_default();
    let put = |op| {
        notify(op, NIF_MESSAGE | NIF_ICON | NIF_TIP, |d| {
            (d.uCallbackMessage, d.hIcon) = (WM_APP_TRAY, icon);
            copy_w(&mut d.szTip, if tip.is_empty() { "AI Usage" } else { &tip });
        })
    };
    let ok = put(NIM_ADD) || put(NIM_MODIFY);
    if !icon.is_invalid() {
        let _ = unsafe { DestroyIcon(icon) };
    }
    sys(|s| s.tray = ok);
}

pub(super) fn tray_retry_due(s: &mut Sys) -> bool {
    if s.tray {
        return false;
    }
    s.tray_wait = (s.tray_wait + 1) % 6;
    s.tray_wait == 0
}

pub(in crate::ui) fn tray_ready() -> bool {
    sys(|s| s.tray)
}

pub(super) fn tray_remove() {
    if sys(|s| std::mem::take(&mut s.tray)) {
        notify(NIM_DELETE, NOTIFY_ICON_DATA_FLAGS(0), |_| {});
    }
}

pub fn tray_tip(snaps: &[ProviderSnapshot]) -> String {
    let Some(c) = snaps.iter().find(|s| s.id == ProviderId::Claude && !s.windows.is_empty()) else { return t("AI Usage") };
    let who = c.account.as_deref().map(crate::insights::privacy::account).unwrap_or_else(|| "Claude".into());
    let mut tip = format!("AI  {who}");
    for (label, short) in [("5h", "5h".to_string()), ("Week", t("Wk"))] {
        if let Some(w) = c.windows.iter().find(|w| w.label == label) {
            tip += &format!("  {short} {}%", w.used_pct.round() as i64);
        }
    }
    tip
}

pub(super) fn update_tray_tip(snaps: &[ProviderSnapshot]) {
    let tip = tray_tip(snaps);
    let old = sys(|s| std::mem::replace(&mut s.tip, tip.clone()));
    if tray_ready() && old != tip {
        notify(NIM_MODIFY, NIF_TIP, |d| copy_w(&mut d.szTip, &tip));
    }
}

pub(in crate::ui) fn balloon(title: &str, body: &str, warning: bool) -> bool {
    if !tray_ready() || unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s != QUNS_ACCEPTS_NOTIFICATIONS) {
        return false;
    }
    notify(NIM_MODIFY, NIF_INFO, |d| {
        copy_w(&mut d.szInfoTitle, title);
        copy_w(&mut d.szInfo, body);
        (d.dwInfoFlags, d.Anonymous.uTimeout) = if warning { (NIIF_WARNING, 5000) } else { (NIIF_INFO, 4000) };
    })
}

pub(super) fn tray_menu() {
    let Some(hwnd) = main_hwnd() else { return };
    let Some(cx) = with_app(|a| a.sys_ctx()) else { return };
    let mut ids: Vec<Id> = Vec::new();
    unsafe {
        let Ok(root) = CreatePopupMenu() else { return };
        add(root, MF_GRAYED, 0, &t("JayOS  Settings"));
        add(root, MF_SEPARATOR, 0, "");
        append_page(root, PageId::Root, &cx, &mut ids, 0);
        sys(|s| s.modal = true);
        let (x, y) = cursor_px().unwrap_or_default();
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(root, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, x, y, Some(0), hwnd, None);
        kit::tell(hwnd, WM_NULL, 0);
        let _ = DestroyMenu(root);
        sys(|s| s.modal = false);
        if let Some(id) = (cmd.0 as usize).checked_sub(1).and_then(|n| ids.get(n)) {
            exec(menu::activate(id, &cx));
        }
    }
}

fn add(m: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str) {
    let w = wide(text);
    unsafe {
        let _ = AppendMenuW(m, flags, id, PCWSTR(w.as_ptr()));
    }
}

fn append_page(m: HMENU, p: PageId, cx: &Ctx, ids: &mut Vec<Id>, depth: u32) {
    for (i, sec) in menu::page(p, cx).iter().enumerate() {
        if i > 0 {
            add(m, MF_SEPARATOR, 0, "");
        }
        for it in &sec.items {
            let text = menu_text(it);
            match (&it.kind, &it.id) {
                (Kind::Drill, Id::Page(p)) if depth < 4 => {
                    let Ok(sub) = (unsafe { CreatePopupMenu() }) else { continue };
                    append_page(sub, *p, cx, ids, depth + 1);
                    add(m, MF_POPUP, sub.0 as usize, &text);
                }
                (Kind::Disabled, _) => add(m, MF_GRAYED, 0, &text),
                (kind, id) => {
                    ids.push(id.clone());
                    let checked = matches!(kind, Kind::Switch(true) | Kind::Check(true));
                    add(m, if checked { MF_CHECKED } else { MF_STRING }, ids.len(), &text);
                }
            }
        }
    }
}

pub(super) fn menu_text(it: &menu::Item) -> String {
    let mut label = it.label.clone();
    if !it.value.is_empty() && !matches!(it.kind, Kind::Drill) {
        label = format!("{label}\t{}", it.value);
    }
    label.replace('&', "&&")
}
