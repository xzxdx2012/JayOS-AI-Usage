use std::path::Path;

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData};

fn convert(data: &[u8], call: impl FnOnce(&CRYPT_INTEGER_BLOB, &mut CRYPT_INTEGER_BLOB) -> windows::core::Result<()>) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
    let mut out = CRYPT_INTEGER_BLOB::default();
    call(&input, &mut out).ok()?;
    unsafe {
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Some(bytes)
    }
}

pub fn unprotect(cipher: &[u8]) -> Option<Vec<u8>> {
    convert(cipher, |i, o| unsafe { CryptUnprotectData(i, None, None, None, None, 0, o) })
}

pub fn read_string(path: &Path) -> Option<String> {
    let plain = String::from_utf8(unprotect(&std::fs::read(path).ok()?)?).ok()?;
    Some(plain.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn write_string(path: &Path, value: &str) -> std::io::Result<()> {
    let data = convert(value.as_bytes(), |i, o| unsafe { CryptProtectData(i, None, None, None, None, 0, o) }).ok_or_else(|| std::io::Error::other("protect failed"))?;
    crate::files::write_atomic(path, &data)
}

#[cfg(test)]
mod tests {
    #[test]
    fn roundtrip() {
        let dir = crate::files::Temp::new("secret");
        let p = dir.join("s.dat");
        super::write_string(&p, "hello-secret").unwrap();
        assert_ne!(std::fs::read(&p).unwrap(), b"hello-secret".to_vec());
        assert_eq!(super::read_string(&p).as_deref(), Some("hello-secret"));
    }
}
