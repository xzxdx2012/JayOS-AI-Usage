use std::mem::discriminant;
use std::path::PathBuf;

use jayos_core::wide;
use serde_json::{Value, json};
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::WindowsAndMessaging::{IDOK, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_OKCANCEL, MB_TOPMOST, MB_YESNO, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MessageBoxW};
use windows::core::{PCWSTR, PWSTR, w};

use super::settings::{Settings, hex6};
use crate::i18n::{t, tf};

pub const MARKER: &str = "JayOSSettingsExport";
pub const FORMAT: u64 = 1;
pub const MAX_BYTES: usize = 256 * 1024;
const LOCAL_ONLY: [&str; 3] = ["AlertState", "BrandImage", "AutoAllow"];

pub fn export_doc(s: &Settings, now: chrono::DateTime<chrono::Utc>) -> Value {
    let mut v = s.to_json();
    if let Some(o) = v.as_object_mut() {
        for k in LOCAL_ONLY {
            o.remove(k);
        }
    }
    json!({
        MARKER: FORMAT,
        "app": "JayOS AI Usage",
        "version": crate::update::current(),
        "exportedAt": now.to_rfc3339(),
        "settings": v,
    })
}

const TOO_BIG: &str = "This file is too large to be a settings file.";
const NOT_JSON: &str = "This file is not valid JSON.";
const NO_SETTINGS: &str = "No JayOS settings were found in this file.";
const NEWER: &str = "This file was made by a newer JayOS. Please update first.";

fn hex_colour(v: &Value) -> bool {
    v.as_str().and_then(|s| hex6(s.strip_prefix('#')?)).is_some()
}

fn value_ok(key: &str, v: &Value) -> bool {
    match key {
        "PanelBg" => hex_colour(v),
        "PanelBgRecent" => v.as_array().is_some_and(|a| a.len() <= 8 && a.iter().all(hex_colour)),
        "Language" => v.as_str().is_some_and(|l| ["en", "zh", "ja", "fr", "ko"].contains(&l)),
        "LastCard" => v.is_null() || v.as_str().and_then(super::settings::provider).is_some(),
        "Sections" => v.as_object().is_some_and(|o| o.iter().all(|(k, on)| super::settings::provider(k).is_some() && on.is_boolean())),
        "ToggleOverlayHotkey" | "RefreshHotkey" => v.as_str().is_some_and(|s| s.is_empty() || (s.len() <= 40 && crate::hotkeys::parse(s).is_some())),
        "ThemeCustom" => v.as_str().is_some_and(|s| s.is_empty() || s.len() <= 1024 && super::look::theme::import(s).is_some()),
        "StateHttpPort" => v.as_u64().is_some_and(|p| (1024..=65535).contains(&p)),
        "AiRequestRemind" => v.as_u64().is_some_and(|n| n <= 600),
        _ => match v {
            Value::String(s) => s.len() <= 200,
            Value::Array(a) => a.len() <= 64,
            _ => true,
        },
    }
}

pub fn parse_import(bytes: &[u8]) -> Result<serde_json::Map<String, Value>, &'static str> {
    if bytes.len() > MAX_BYTES {
        return Err(TOO_BIG);
    }
    let v: Value = serde_json::from_slice(jayos_core::files::strip_bom(bytes)).map_err(|_| NOT_JSON)?;
    let src = match v.get(MARKER) {
        Some(f) => {
            if f.as_u64().is_none_or(|f| f > FORMAT) {
                return Err(NEWER);
            }
            v.get("settings").cloned().unwrap_or(Value::Null)
        }
        None => v,
    };
    let Some(src) = src.as_object() else { return Err(NO_SETTINGS) };
    let ours = Settings::default().to_json();
    let mut out = serde_json::Map::new();
    for (k, val) in src {
        if LOCAL_ONLY.contains(&k.as_str()) {
            continue;
        }
        let Some(def) = ours.get(k) else { continue };
        let typed = discriminant(def) == discriminant(val) || (k == "LastCard" && (val.is_null() || val.is_string()));
        if typed && value_ok(k, val) {
            out.insert(k.clone(), val.clone());
        }
    }
    if out.is_empty() {
        return Err(NO_SETTINGS);
    }
    Ok(out)
}

pub fn merged(current: &Settings, keys: &serde_json::Map<String, Value>) -> Settings {
    let mut s = current.clone();
    s.apply(&Value::Object(keys.clone()));
    s.alert_state = current.alert_state.clone();
    s.brand_image = current.brand_image.clone();
    s
}

pub(super) fn ask_files(save: bool, title: &str, filter: &str, more: OPEN_FILENAME_FLAGS, ext: PCWSTR) -> Vec<PathBuf> {
    let mut file = vec![0u16; 32768];
    if save {
        let name: Vec<u16> = "jayos-settings.json".encode_utf16().collect();
        file[..name.len()].copy_from_slice(&name);
    }
    let filter: Vec<u16> = filter.encode_utf16().collect();
    let title = wide(title);
    let must = if save { OFN_OVERWRITEPROMPT } else { OFN_FILEMUSTEXIST };
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        lpstrDefExt: ext,
        Flags: must | more | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    let ok = super::system::modal(|owner| {
        ofn.hwndOwner = owner.unwrap_or_default();
        unsafe { if save { GetSaveFileNameW(&mut ofn).as_bool() } else { GetOpenFileNameW(&mut ofn).as_bool() } }
    });
    if ok { picked(&file, more.contains(OFN_ALLOWMULTISELECT)) } else { Vec::new() }
}

fn settings_dialog(save: bool) -> Option<PathBuf> {
    let filter = format!("{} (*.json)\0*.json\0{} (*.*)\0*.*\0\0", t("JSON file"), t("All files"));
    let title = t(if save { "Export settings…" } else { "Import settings…" });
    ask_files(save, &title, &filter, OPEN_FILENAME_FLAGS(0), w!("json")).pop()
}

pub(super) fn wav_dialog() -> Vec<PathBuf> {
    let filter = format!("{} (*.wav)\0*.wav\0\0", t("Sound files"));
    ask_files(false, &t("Add sound files…"), &filter, OFN_EXPLORER | OFN_ALLOWMULTISELECT, PCWSTR::null())
}

fn picked(buf: &[u16], many: bool) -> Vec<std::path::PathBuf> {
    let most = if many { usize::MAX } else { 1 };
    let parts: Vec<String> = buf.split(|c| *c == 0).take_while(|p| !p.is_empty()).take(most).map(String::from_utf16_lossy).collect();
    match parts.split_first() {
        Some((one, [])) => vec![one.into()],
        Some((dir, names)) => names.iter().map(|n| std::path::Path::new(dir).join(n)).collect(),
        None => Vec::new(),
    }
}

fn ask(title: &str, text: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let title = wide(title);
    let msg = wide(text);
    super::system::modal(|owner| unsafe { MessageBoxW(owner, PCWSTR(msg.as_ptr()), PCWSTR(title.as_ptr()), flags | MB_TOPMOST) })
}

pub(super) fn message(title: &str, text: &str, question: bool) -> bool {
    ask(title, text, if question { MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 } else { MB_OK | MB_ICONWARNING }) == IDYES
}

pub(super) fn agreed(title: &str, text: &str) -> bool {
    ask(title, text, MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2) == IDOK
}

pub fn export_dialog() {
    let Some(s) = super::with_app(|a| a.settings.clone()) else { return };
    let Some(path) = settings_dialog(true) else { return };
    let text = serde_json::to_vec_pretty(&export_doc(&s, chrono::Utc::now())).unwrap_or_default();
    if std::fs::write(&path, text).is_ok() {
        super::system::notice(t("Settings exported"), 4);
    } else {
        message("JayOS", &t("The settings file could not be written."), false);
    }
}

pub fn import_dialog() {
    let Some(path) = settings_dialog(false) else { return };
    let bytes = match std::fs::metadata(&path) {
        Ok(m) if m.len() as usize > MAX_BYTES => Err(TOO_BIG),
        _ => std::fs::read(&path).map_err(|_| NOT_JSON),
    };
    let keys = match bytes.and_then(|b| parse_import(&b)) {
        Ok(k) => k,
        Err(e) => {
            message("JayOS", &t(e), false);
            return;
        }
    };
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if !message("JayOS", &tf("Import {0} settings from {1}? Your current settings are backed up first.", &[&keys.len(), &name]), true) {
        return;
    }
    let dir = jayos_core::paths::app_data();
    let own = dir.join("ui-state.json");
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    if own.is_file() && std::fs::copy(&own, dir.join(format!("ui-state.json.before-import-{stamp}.bak"))).is_err() {
        message("JayOS", &t("The current settings could not be backed up, so nothing was imported."), false);
        return;
    }
    super::with_app(|a| {
        let s = merged(&a.settings, &keys);
        a.apply_settings(s);
    });
    super::system::notice(t("Settings imported"), 4);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_select_dialog_result() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(picked(&w("C:\\x\\a.wav\0\0"), true), vec![std::path::PathBuf::from(r"C:\x\a.wav")]);
        assert_eq!(picked(&w("C:\\x\0a.wav\0b.wav\0\0"), true), vec![std::path::PathBuf::from(r"C:\x\a.wav"), r"C:\x\b.wav".into()]);
        assert_eq!(picked(&w("D:\\a.json\0ings.json\0\0"), false), vec![std::path::PathBuf::from(r"D:\a.json")], "what was left of the suggested name is not a second file");
    }

    #[test]
    fn export_round_trips_without_local_keys() {
        let mut s = Settings { compact: true, panel_bg: 0x121F3A, brand_image: Some(r"C:\Users\me\brand.png".into()), ..Settings::default() };
        s.alert_state = json!({ "five_hour": { "80": true } });
        s.toggle_hotkey = "Ctrl+Alt+F6".into();
        let doc = export_doc(&s, chrono::Utc::now());
        let text = doc.to_string();
        assert!(!text.contains("AlertState") && !text.contains("brand.png"));
        assert_eq!(doc[MARKER], FORMAT);
        let keys = parse_import(text.as_bytes()).unwrap();
        let back = merged(&Settings::default(), &keys);
        assert!(back.compact);
        assert_eq!(back.panel_bg, 0x121F3A);
        assert_eq!(back.toggle_hotkey, "Ctrl+Alt+F6");
        assert_eq!(back.brand_image, None, "kept from the current settings");
        assert_eq!(back.alert_state, Settings::default().alert_state);
    }

    #[test]
    fn import_validates_types_and_values() {
        let file = json!({
            MARKER: 1,
            "settings": {
                "Compact": "yes",
                "ShowGraph": true,
                "PanelBg": "red",
                "Language": "xx",
                "ToggleOverlayHotkey": "F6",
                "RefreshHotkey": "",
                "StateHttpPort": 80,
                "Sections": { "claude": false, "nope": true },
                "AlertState": { "x": 1 },
                "SomethingElse": 1,
                "LastCard": "codex"
            }
        });
        let keys = parse_import(file.to_string().as_bytes()).unwrap();
        let mut got: Vec<&str> = keys.keys().map(String::as_str).collect();
        got.sort();
        assert_eq!(got, vec!["LastCard", "RefreshHotkey", "ShowGraph"]);
        let mut raw = vec![0xEF, 0xBB, 0xBF];
        raw.extend_from_slice(br#"{"Language":"ja","StateHttp":true,"StateHttpPort":8099}"#);
        let keys = parse_import(&raw).unwrap();
        let s = merged(&Settings::default(), &keys);
        assert_eq!(s.language, crate::i18n::Lang::Ja);
        assert!(s.state_http);
        assert_eq!(s.state_port, 8099);
    }

    #[test]
    fn import_errors() {
        assert_eq!(parse_import(b"not json"), Err(NOT_JSON));
        assert_eq!(parse_import(b"[1,2]"), Err(NO_SETTINGS));
        assert_eq!(parse_import(br#"{"foo":1}"#), Err(NO_SETTINGS));
        assert_eq!(parse_import(format!("{{\"{MARKER}\":9,\"settings\":{{}}}}").as_bytes()), Err(NEWER));
        assert_eq!(parse_import(&vec![b' '; MAX_BYTES + 1]), Err(TOO_BIG));
        crate::i18n::set_test_lang(Some(crate::i18n::Lang::Zh));
        for e in [TOO_BIG, NOT_JSON, NO_SETTINGS, NEWER] {
            assert_ne!(t(e), e, "translated");
        }
        crate::i18n::set_test_lang(None);
    }
}
