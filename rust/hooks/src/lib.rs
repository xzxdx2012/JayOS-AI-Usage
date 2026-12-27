pub mod client;
pub mod dsh;
pub mod mail;
pub mod mailbox;
pub mod protocol;
pub mod register;
pub mod server;
pub mod text;

pub fn pipe_name() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| format!(r"\\.\pipe\jayos-ai-usage-hooks-v1-{}", server::own_sid().unwrap_or_default()))
}
