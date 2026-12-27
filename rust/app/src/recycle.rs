use std::path::{Path, PathBuf};

use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, PCWSTR};

pub fn recycle(paths: &[PathBuf]) {
    if paths.is_empty() {
        return;
    }
    let from: Vec<u16> = paths.iter().flat_map(|p| p.to_string_lossy().encode_utf16().chain([0]).collect::<Vec<_>>()).chain([0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_SILENT | FOF_NOERRORUI).0 as u16,
        ..Default::default()
    };
    unsafe {
        let _ = SHFileOperationW(&mut op);
    }
}

pub fn has_bin(path: &Path) -> bool {
    use jayos_core::providers::util::registry_dword;
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW};
    use windows::Win32::System::Registry::HKEY_CURRENT_USER;
    const DRIVE_FIXED: u32 = 3;
    const BIN: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume";
    const POLICY: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    let (mut root, mut volume) = ([0u16; 260], [0u16; 64]);
    let fixed = unsafe {
        GetVolumePathNameW(&HSTRING::from(path), &mut root).is_ok()
            && GetDriveTypeW(PCWSTR(root.as_ptr())) == DRIVE_FIXED
            && GetVolumeNameForVolumeMountPointW(PCWSTR(root.as_ptr()), &mut volume).is_ok()
    };
    let volume = String::from_utf16_lossy(&volume);
    let guid = volume.find('{').and_then(|a| volume.find('}').map(|b| volume[a..=b].to_string()));
    let off = |sub: &str, name: &str| registry_dword(HKEY_CURRENT_USER, sub, name).is_some_and(|v| v != 0);
    fixed && guid.is_some_and(|g| !off(&format!(r"{BIN}\{g}"), "NukeOnDelete")) && !off(POLICY, "NoRecycleFiles")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_drives_have_a_bin() {
        assert!(!has_bin(Path::new(r"\\server\share\x")));
        assert!(!has_bin(Path::new("")));
    }
}
