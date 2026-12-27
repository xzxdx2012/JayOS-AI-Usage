use std::path::PathBuf;

use crate::setup::{self, Env, Plan};

pub fn bin_path() -> PathBuf {
    jayos_core::paths::app_data().join("bin").join("jayos.exe")
}

pub fn stamp() -> String {
    chrono::Local::now().format("%Y%m%d%H%M%S").to_string()
}

pub fn install() -> Vec<String> {
    let me = std::env::current_exe().unwrap_or_default();
    let env = Env::real();
    if crate::oldver::find(&env).is_some() {
        return vec![crate::i18n::t("An old, not compatible JayOS is installed. Open the JayOS installer to remove it first.")];
    }
    let plan = Plan { autostart: !env.installed() || env.run_key.enabled(), ..Plan::everything() };
    let lines = setup::install_all(&env, &plan, &me, &stamp());
    if lines.iter().any(|l| l.text == setup::CLOSED) {
        setup::launch(&env);
    }
    lines.iter().map(setup::Line::render).collect()
}

pub fn update() -> Vec<String> {
    let me = std::env::current_exe().unwrap_or_default();
    let env = Env::real();
    crate::i18n::set_lang(crate::ui::settings::Settings::load().language);
    let lines = setup::install_all(&env, &Plan::as_it_is(&env), &me, &stamp());
    setup::launch(&env);
    lines.iter().filter(|l| l.mark == setup::Mark::Fail).map(setup::Line::render).collect()
}

pub fn install_hooks(tool: &str) -> i32 {
    use jayos_hooks::register;
    let Some(agent) = register::MANAGED.into_iter().find(|a| a.key() == tool) else { return 2 };
    let bin = bin_path();
    let exe = if bin.is_file() { bin } else { std::env::current_exe().unwrap_or(bin) };
    match register::install(agent, &register::HookFiles::for_user(), &exe) {
        Ok(r) => {
            println!("{}", if r { "changed" } else { "already installed" });
            0
        }
        Err(e) => {
            eprintln!("not installed: {e}");
            1
        }
    }
}
