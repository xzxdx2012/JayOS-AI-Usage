#![windows_subsystem = "windows"]

mod alerts;
mod answered;
mod awake;
mod autostart;
mod clipboard;
mod demo;
mod desk;
mod dragdrop;
mod effects;
mod export;
mod feed;
mod focus;
mod getcli;
mod harness;
mod hotkeys;
mod i18n;
mod insights;
mod install;
mod lyrics;
mod mailtidy;
mod mailwatch;
mod media;
mod oldver;
mod openapp;
mod recycle;
mod runtime;
mod setup;
mod sessions;
mod shelf;
mod sound;
mod state;
mod ui;
mod update;
mod usage;
mod view;

#[cfg(test)]
pub fn snap(id: jayos_core::model::ProviderId, label: &str, used_pct: f32, reset: chrono::DateTime<chrono::Utc>) -> jayos_core::model::ProviderSnapshot {
    let mut s = jayos_core::model::ProviderSnapshot::new(id, jayos_core::model::ProviderStatus::Ok);
    s.windows = vec![jayos_core::model::UsageWindow { label: label.into(), used_pct, resets_at: Some(reset) }];
    s
}

use std::sync::Arc;
use std::sync::atomic::AtomicIsize;

use jayos_core::model::AgentKind;

fn command(args: &[String]) -> Option<i32> {
    use jayos_hooks::client;
    use ui::setup::{Mode, run};
    let quiet = args.iter().any(|a| a == "--quiet");
    let second = args.get(1).map(String::as_str);
    let forced = std::env::var("JAYOS_FORCE").unwrap_or_default();
    Some(match args.first().map(String::as_str) {
        Some("hook") if second == Some("claude-mail") => client::run_listener(),
        Some("hook") => client::run_as(&client::Caller::parse(&args[1..])),
        Some("report") => client::report(&args[1..]),
        Some("mail") => jayos_hooks::mail::cli(&args[1..]),
        Some("open") => focus::open(second.unwrap_or_default()),
        Some("json") => export::run_json_cli(&args[1..]),
        Some("usage") => usage::run_cli(&args[1..]),
        Some("setup") => run(Mode::Setup),
        Some(a) if a.eq_ignore_ascii_case("/S") || a.to_ascii_uppercase().starts_with("/D=") => run(Mode::Setup),
        Some("uninstall") if !quiet => run(Mode::Uninstall),
        Some("uninstall") => {
            setup::uninstall_all(&setup::Env::real(), true);
            0
        }
        Some("update") => {
            let failed = install::update();
            if !failed.is_empty() {
                show_report(&failed.join("\n"));
            }
            i32::from(!failed.is_empty())
        }
        Some("install") => match second.filter(|a| !a.starts_with('-')) {
            Some(agent) => install::install_hooks(agent),
            None => {
                let report = install::install();
                if !quiet {
                    show_report(&report.join("\n"));
                }
                0
            }
        },
        Some(_) => return None,
        None if stdin_is_pipe() => client::run_as(&client::Caller::of(AgentKind::Claude)),
        None if forced == "setup" => run(Mode::Setup),
        None if forced == "uninstall" => run(Mode::Uninstall),
        None if forced.is_empty() && std::env::var_os("JAYOS_DEMO").is_none() && !running_from_install_dir() => run(Mode::Setup),
        None => return None,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(command(&args).unwrap_or_else(start));
}

fn start() -> i32 {
    let hwnd = Arc::new(AtomicIsize::new(0));
    if demo::on() {
        return ui::run(Box::new(demo::Demo::new()), hwnd).unwrap_or(1);
    }
    if running_from_install_dir() && relaunch_unelevated() {
        return 0;
    }
    jayos_core::stats::count_wsl(ui::settings::Settings::load().wsl_logs);
    let rt = runtime::Runtime::start(runtime::Waker(hwnd.clone()));
    if rt.hooks.is_none() {
        setup::show_running();
        return 0;
    }
    if running_from_install_dir() && let Some(dir) = install::bin_path().parent() {
        setup::cleanup_old(dir);
    }
    let _ = std::thread::Builder::new().name("jayos-courier".into()).stack_size(256 * 1024).spawn(|| jayos_hooks::mailbox::courier(|| true));
    let waker = runtime::Waker(hwnd.clone());
    mailwatch::start(move || waker.wake());
    ui::run(Box::new(rt), hwnd).unwrap_or(1)
}

fn running_from_install_dir() -> bool {
    std::env::current_exe().is_ok_and(|p| p.to_string_lossy().eq_ignore_ascii_case(&install::bin_path().to_string_lossy()))
}

fn relaunch_unelevated() -> bool {
    if !is_elevated() {
        return false;
    }
    let stamp = jayos_core::paths::app_data().join("unelevate.stamp");
    let fresh = std::fs::metadata(&stamp)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() < 15));
    if fresh {
        return false;
    }
    let _ = std::fs::write(&stamp, b"");
    let Ok(exe) = std::env::current_exe() else { return false };
    openapp::explore(exe)
}

fn is_elevated() -> bool {
    use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    let Some(token) = jayos_core::own_token(TOKEN_QUERY) else { return false };
    let mut e = TOKEN_ELEVATION::default();
    let mut len = 0u32;
    let ok = unsafe { GetTokenInformation(*token, TokenElevation, Some((&mut e as *mut TOKEN_ELEVATION).cast()), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut len) }.is_ok();
    ok && e.TokenIsElevated != 0
}

fn stdin_is_pipe() -> bool {
    use windows::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
    use windows::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE};
    unsafe { GetStdHandle(STD_INPUT_HANDLE).is_ok_and(|h| !h.is_invalid() && GetFileType(h) == FILE_TYPE_PIPE) }
}

fn show_report(text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
    let t = jayos_core::wide(text);
    unsafe {
        MessageBoxW(None, windows::core::PCWSTR(t.as_ptr()), windows::core::w!("JayOS"), MB_OK | MB_ICONINFORMATION);
    }
}
