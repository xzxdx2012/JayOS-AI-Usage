pub mod commands;
mod decorate;
pub mod events;
pub mod privacy;
pub mod status;
pub mod unused;
pub mod wsl;

use crate::i18n::tf;

pub use decorate::decorate;

pub const WM_APP_STATUS: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 60;
pub const WM_APP_WSL: u32 = WM_APP_STATUS + 1;

pub fn span(secs: i64) -> String {
    match crate::view::dhm(secs) {
        (0, 0, m) => tf("{0}m", &[&m.max(1)]),
        (0, h, m) => tf("{0}h {1}m", &[&h, &m]),
        (d, h, _) => tf("{0}d {1}h", &[&d, &h]),
    }
}
