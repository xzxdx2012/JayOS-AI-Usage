use windows::Win32::System::Memory::*;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::*;

const HELD: usize = 48 << 20;

pub fn tight() -> bool {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() && is_tight(m.dwMemoryLoad, m.ullAvailPhys)
}

fn is_tight(load: u32, free: u64) -> bool {
    load >= 88 || free < 1 << 30
}

pub fn hold(on: bool) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static ON: AtomicBool = AtomicBool::new(false);
    if ON.swap(on, Ordering::Relaxed) == on {
        return;
    }
    let (min, flags) = if on { (HELD, QUOTA_LIMITS_HARDWS_MIN_ENABLE) } else { (1 << 20, QUOTA_LIMITS_HARDWS_MIN_DISABLE) };
    allow_working_set();
    let done = unsafe {
        SetProcessWorkingSetSizeEx(GetCurrentProcess(), min, 512 << 20, flags | QUOTA_LIMITS_HARDWS_MAX_DISABLE)
    };
    if done.is_err() {
        ON.store(false, Ordering::Relaxed);
    }
}

fn allow_working_set() {
    use windows::Win32::Security::*;
    let Some(token) = jayos_core::own_token(TOKEN_ADJUST_PRIVILEGES) else { return };
    let mut p = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
    p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    unsafe {
        if LookupPrivilegeValueW(None, SE_INC_WORKING_SET_NAME, &mut p.Privileges[0].Luid).is_ok() {
            let _ = AdjustTokenPrivileges(*token, false, Some(&p), 0, None, None);
        }
    }
}

pub fn first_in_line() {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
    hold(tight());
}

pub fn give_back() {
    unsafe {
        if let Ok(heap) = GetProcessHeap() {
            HeapCompact(heap, HEAP_FLAGS(0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tight_means_nearly_full() {
        assert!(!is_tight(60, 12 << 30));
        assert!(is_tight(90, 3 << 30));
        assert!(is_tight(80, 700 << 20), "a small PC");
    }

    #[test]
    fn the_working_set_can_be_held_and_let_go() {
        let min = || unsafe {
            let (mut lo, mut hi, mut flags) = (0, 0, 0);
            let _ = GetProcessWorkingSetSizeEx(GetCurrentProcess(), &mut lo, &mut hi, &mut flags);
            (lo, flags & QUOTA_LIMITS_HARDWS_MIN_ENABLE.0 != 0)
        };
        hold(true);
        assert_eq!(min(), (HELD, true));
        hold(false);
        assert!(!min().1);
    }
}
