use std::path::PathBuf;

fn folder(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from)
}

pub fn home() -> PathBuf {
    folder("USERPROFILE").or_else(|| folder("HOME")).unwrap_or_else(|| ".".into())
}

pub fn app_data() -> PathBuf {
    let base = folder("JAYOS_DATA_DIR").or_else(|| Some(folder("LOCALAPPDATA")?.join("JayOS"))).unwrap_or_else(|| home().join(".jayos"));
    let _ = std::fs::create_dir_all(&base);
    base
}

pub fn claude_dir() -> PathBuf {
    folder("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home().join(".claude"))
}

pub fn codex_dir() -> PathBuf {
    folder("CODEX_HOME").unwrap_or_else(|| home().join(".codex"))
}

pub fn dsh_dir() -> PathBuf {
    folder("DSH_HOME").filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(".dsh"))
}

pub fn gemini_dir() -> PathBuf {
    home().join(".gemini")
}
