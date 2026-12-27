use std::path::Path;

use crate::install::bin_path;
use crate::setup;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RegGetValueW};
use windows::core::HSTRING;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "JayOS";

#[derive(Clone, Debug)]
pub struct RunKey {
    pub subkey: String,
}

impl RunKey {
    pub fn current() -> Self {
        let given = std::env::var("JAYOS_RUN_KEY").ok().filter(|k| !k.is_empty());
        Self { subkey: given.unwrap_or_else(|| if crate::demo::on() { r"Software\JayOS\DemoRun" } else { RUN_KEY }.into()) }
    }

    pub fn get(&self) -> Option<String> {
        setup::get_sz(&self.subkey, VALUE)
    }

    fn approval(&self) -> Option<String> {
        self.subkey.strip_suffix(r"\Run").map(|base| format!(r"{base}\Explorer\StartupApproved\Run"))
    }

    pub fn enabled(&self) -> bool {
        self.get().is_some_and(|v| !v.trim().is_empty()) && !self.approval().is_some_and(|k| switched_off(&k))
    }

    pub fn approve(&self) -> Result<(), String> {
        self.approval().map_or(Ok(()), |k| setup::delete_value(&k, VALUE))
    }

    pub fn set(&self, exe: Option<&Path>) -> Result<(), String> {
        match exe {
            Some(p) => setup::set_sz(&self.subkey, VALUE, &format!("\"{}\"", p.display())),
            None => setup::delete_value(&self.subkey, VALUE),
        }
    }
}

fn switched_off(approval: &str) -> bool {
    let mut state = [0u8; 12];
    let mut size = state.len() as u32;
    let read = unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(approval), &HSTRING::from(VALUE), RRF_RT_REG_BINARY, None, Some(state.as_mut_ptr().cast()), Some(&mut size)) };
    read == ERROR_SUCCESS && state[0] & 1 == 1
}

pub fn set_enabled(on: bool) -> Result<(), String> {
    let key = RunKey::current();
    key.set(on.then(bin_path).as_deref())?;
    if on { key.approve() } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_an_injected_key() {
        use windows::Win32::System::Registry::REG_BINARY;
        let s = setup::Sandbox::new("autostart");
        let k = &s.env.run_key;
        assert!(!k.enabled());
        k.set(Some(Path::new(r"C:\Program Files\JayOS\jayos.exe"))).unwrap();
        assert!(k.enabled());
        assert_eq!(k.get().as_deref(), Some(r#""C:\Program Files\JayOS\jayos.exe""#));
        k.set(None).unwrap();
        assert!(!k.enabled());
        k.set(None).unwrap();
        k.set(Some(Path::new("jayos.exe"))).unwrap();
        for (first, on) in [(2, true), (3, false)] {
            setup::set_value(&k.approval().unwrap(), VALUE, REG_BINARY, &[first, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(k.enabled(), on);
        }
        k.approve().unwrap();
        assert!(k.enabled());
        assert_eq!(RunKey { subkey: RUN_KEY.into() }.approval().as_deref(), Some(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"));
        assert_eq!(RunKey { subkey: r"Software\JayOS\DemoRun".into() }.approval(), None);
    }
}
