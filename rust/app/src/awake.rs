use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};

#[derive(Default)]
pub struct KeepAwake(bool);

impl KeepAwake {
    pub fn update(&mut self, enabled: bool, any_working: bool) {
        let on = enabled && any_working;
        if on != std::mem::replace(&mut self.0, on) {
            unsafe {
                SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_only_while_enabled_and_working() {
        let mut k = KeepAwake::default();
        for (enabled, working) in [(true, false), (false, true), (true, true), (true, true), (true, false), (true, true), (false, true), (true, true)] {
            k.update(enabled, working);
            assert_eq!(k.0, enabled && working);
            let before = unsafe { SetThreadExecutionState(if k.0 { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }) };
            assert_eq!(before.contains(ES_SYSTEM_REQUIRED), k.0, "Windows was told");
        }
        k.update(false, false);
        assert!(!k.0);
    }
}
