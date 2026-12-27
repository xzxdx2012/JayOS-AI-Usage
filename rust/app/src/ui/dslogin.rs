use jayos_core::wide;
use std::cell::RefCell;

use serde_json::Value;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AcceleratorKeyPressedEventHandler, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, ExecuteScriptCompletedHandler,
    NavigationCompletedEventHandler, SourceChangedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};
use wv_windows::core::PWSTR as WvPwstr;

use crate::i18n::t;
use crate::state::Action;
use jayos_core::model::ProviderId;

const W: i32 = 480;
const H: i32 = 680;
const HOST: &str = "platform.deepseek.com";
const SIGN_IN: &str = "https://platform.deepseek.com/sign_in";
const WEBVIEW2: &str = "https://developer.microsoft.com/microsoft-edge/webview2/";
const READ_TOKEN: &str = "localStorage.getItem('userToken')";

struct Win {
    hwnd: HWND,
    controller: Option<ICoreWebView2Controller>,
}

thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
}

pub fn token_from_script_result(result: &str) -> Option<String> {
    token_from_stored(&serde_json::from_str::<String>(result.trim()).ok()?)
}

pub fn token_from_stored(stored: &str) -> Option<String> {
    let s = stored.trim();
    let found = match serde_json::from_str::<Value>(s) {
        Ok(Value::String(v)) => v,
        Ok(Value::Object(o)) => o
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        Err(_) if s != "undefined" => s.to_string(),
        _ => return None,
    };
    let found = found.trim().to_string();
    (!found.is_empty()).then_some(found)
}

pub fn open() {
    if let Some(h) = WIN.with_borrow(|w| w.as_ref().map(|w| w.hwnd)) {
        unsafe {
            let _ = SetForegroundWindow(h);
        }
        return;
    }
    let (sw, sh, scale) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN), windows::Win32::UI::HiDpi::GetDpiForSystem() as f32 / 96.0) };
    let (w, h) = (((W as f32 * scale) as i32).min(sw), ((H as f32 * scale) as i32).min(sh - 48));
    let title = wide(&t("Sign in to DeepSeek"));
    let at = (((sw - w) / 2).max(0), ((sh - h) / 2).max(0), w, h);
    let Some(hwnd) = super::kit::window(w!("JayOSDeepSeekLogin"), Some(proc), WINDOW_EX_STYLE(0), PCWSTR(title.as_ptr()), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, at) else { return };
    WIN.set(Some(Win { hwnd, controller: None }));
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    start_webview(hwnd);
}

fn close() {
    let Some(w) = WIN.take() else { return };
    unsafe {
        if let Some(c) = w.controller {
            let _ = c.Close();
        }
        let _ = DestroyWindow(w.hwnd);
    }
}

fn missing() {
    if WIN.with_borrow(Option::is_some) {
        close();
        super::system::notice(t("Microsoft Edge WebView2 is missing. Install it from the page that opens, then try again."), 15);
        super::system::post(super::system::Cmd::Url(WEBVIEW2.into()));
    }
}

fn start_webview(hwnd: HWND) {
    let dir = jayos_core::paths::app_data().join("webview2");
    let _ = std::fs::create_dir_all(&dir);
    let dir = wide(&dir.to_string_lossy());
    let handler =
        CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |err, env| {
            let Some(env) = env.filter(|_| err.is_ok()) else {
                missing();
                return Ok(());
            };
            if WIN.with_borrow(Option::is_none) {
                return Ok(());
            }
            let ch =
                CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |err, ctl| {
                    match ctl.filter(|_| err.is_ok()) {
                        Some(ctl) => attach(hwnd, ctl),
                        None => missing(),
                    }
                    Ok(())
                }));
            unsafe { env.CreateCoreWebView2Controller(wv_windows::Win32::Foundation::HWND(hwnd.0), &ch) }
        }));
    unsafe {
        let r = CreateCoreWebView2EnvironmentWithOptions(
            wv_windows::core::PCWSTR::null(),
            wv_windows::core::PCWSTR(dir.as_ptr()),
            None,
            &handler,
        );
        if r.is_err() {
            missing();
        }
    }
}

fn fit(hwnd: HWND) {
    WIN.with_borrow(|w| {
        let Some(c) = w.as_ref().and_then(|w| w.controller.as_ref()) else { return };
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(hwnd, &mut rc);
            let _ = c.SetBounds(wv_windows::Win32::Foundation::RECT { left: rc.left, top: rc.top, right: rc.right, bottom: rc.bottom });
        }
    });
}

fn attach(hwnd: HWND, ctl: ICoreWebView2Controller) {
    unsafe {
        let Ok(view) = ctl.CoreWebView2() else { return };
        let _ = ctl.SetIsVisible(true);
        WIN.with_borrow_mut(|w| {
            if let Some(win) = w {
                win.controller = Some(ctl.clone());
            }
        });
        fit(hwnd);

        let mut tok = Default::default();
        let esc = AcceleratorKeyPressedEventHandler::create(Box::new(|_, args| {
            if let Some(a) = args {
                let (mut kind, mut key) = (COREWEBVIEW2_KEY_EVENT_KIND(0), 0u32);
                a.KeyEventKind(&mut kind)?;
                a.VirtualKey(&mut key)?;
                if key == 0x1B && kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN {
                    a.SetHandled(true)?;
                    close();
                }
            }
            Ok(())
        }));
        let _ = ctl.add_AcceleratorKeyPressed(&esc, &mut tok);

        let arrived = |view: Option<ICoreWebView2>| {
            let Some(view) = view else { return Ok(()) };
            let mut uri = WvPwstr::null();
            view.Source(&mut uri)?;
            if take_pwstr(uri).strip_prefix("https://").is_some_and(|r| r.split(['/', '?', '#']).next() == Some(HOST)) {
                read_token(&view);
            }
            Ok(())
        };
        let _ = view.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(move |view, _| arrived(view))), &mut tok);
        let _ = view.add_SourceChanged(&SourceChangedEventHandler::create(Box::new(move |view, _| arrived(view))), &mut tok);
        let url = wide(SIGN_IN);
        let _ = view.Navigate(wv_windows::core::PCWSTR(url.as_ptr()));
    }
}

fn read_token(view: &ICoreWebView2) {
    let done = ExecuteScriptCompletedHandler::create(Box::new(|err, result| {
        err?;
        let file = jayos_core::providers::deepseek::token_file();
        if let Some(token) = token_from_script_result(&result)
            && jayos_core::secret::read_string(&file).as_deref() != Some(token.as_str())
            && jayos_core::secret::write_string(&file, &token).is_ok()
        {
            super::with_app(|a| a.backend.act(Action::Refresh(Some(ProviderId::DeepSeek))));
            close();
        }
        Ok(())
    }));
    let script = wide(READ_TOKEN);
    unsafe {
        let _ = view.ExecuteScript(wv_windows::core::PCWSTR(script.as_ptr()), &done);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => fit(hwnd),
        WM_KEYDOWN if wp.0 == 0x1B => close(),
        WM_CLOSE => close(),
        WM_DESTROY => drop(WIN.with_borrow_mut(|w| w.take_if(|x| x.hwnd == hwnd))),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_object_value() {
        let r = r#""{\"value\":\"abc123\",\"__version\":\"0\"}""#;
        assert_eq!(token_from_script_result(r).as_deref(), Some("abc123"));
    }

    #[test]
    fn raw_and_json_string() {
        assert_eq!(
            token_from_script_result(r#""rawtoken""#).as_deref(),
            Some("rawtoken")
        );
        assert_eq!(token_from_stored(r#""quoted""#).as_deref(), Some("quoted"));
        assert_eq!(token_from_stored("  spaced  ").as_deref(), Some("spaced"));
    }

    #[test]
    fn nothing_to_find() {
        for r in [
            "null",
            r#""""#,
            r#""null""#,
            r#""{}""#,
            r#""{\"value\":\"\"}""#,
            r#""{\"value\":5}""#,
            "",
            "42",
        ] {
            assert_eq!(token_from_script_result(r), None, "{r}");
        }
    }
}
