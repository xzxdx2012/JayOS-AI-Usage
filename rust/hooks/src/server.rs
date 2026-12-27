use std::ffi::c_void;
use std::fs::File;
use std::io::{self, BufReader};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

use jayos_core::model::HookRequest;
use windows::Win32::Foundation::{ERROR_NO_DATA, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    PeekNamedPipe,
};
use windows::core::{PCWSTR, PWSTR};

use crate::protocol::{self, Reply, RequestExtra, WireRequest};

pub struct Incoming {
    pub request: HookRequest,
    pub extra: RequestExtra,
    pub responder: Responder,
}

pub struct Responder {
    pipe: Option<File>,
    _slot: Arc<()>,
}

pub const READ_DEADLINE: Duration = Duration::from_secs(10);
pub const MAX_CONNECTIONS: usize = 64;

impl Responder {
    pub fn waits(&self) -> bool {
        self.pipe.is_some()
    }

    pub fn is_alive(&self) -> bool {
        let Some(p) = &self.pipe else { return false };
        let mut avail = 0u32;
        unsafe { PeekNamedPipe(HANDLE(p.as_raw_handle()), None, 0, None, Some(&mut avail), None).is_ok() }
    }

    pub fn answer(mut self, reply: Reply) {
        if let Some(mut pipe) = self.pipe.take() {
            std::thread::spawn(move || {
                if protocol::write_line(&mut pipe, &reply).is_ok() {
                    let _ = pipe.sync_all();
                }
            });
        }
    }
}

pub fn start(on_request: impl Fn() + Send + Sync + 'static) -> io::Result<mpsc::Receiver<Incoming>> {
    start_on(crate::pipe_name(), READ_DEADLINE, on_request)
}

pub fn start_on(pipe_name: &str, deadline: Duration, on_request: impl Fn() + Send + Sync + 'static) -> io::Result<mpsc::Receiver<Incoming>> {
    let name = jayos_core::wide(pipe_name);
    let mut next = Some(create_instance(&name, true)?);
    let (tx, rx) = mpsc::channel::<Incoming>();
    let on_request = Arc::new(on_request);
    let live = Arc::new(());
    std::thread::Builder::new().name("jayos-hook-pipe".into()).spawn(move || {
        loop {
            let Some(file) = next.take().or_else(|| create_instance(&name, false).ok()) else {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            };
            let connected = wait_for_client(&file);
            next = create_instance(&name, false).ok();
            if !connected || Arc::strong_count(&live) > MAX_CONNECTIONS {
                continue;
            }
            let (tx, on_request, slot) = (tx.clone(), on_request.clone(), live.clone());
            let _ = std::thread::Builder::new().name("jayos-hook-conn".into()).spawn(move || {
                if let Some(incoming) = read_request(file, slot, deadline)
                    && tx.send(incoming).is_ok()
                {
                    on_request();
                }
            });
        }
    })?;
    Ok(rx)
}

fn wait_for_client(pipe: &File) -> bool {
    match unsafe { ConnectNamedPipe(HANDLE(pipe.as_raw_handle()), None) } {
        Ok(()) => true,
        Err(e) => e.code() == ERROR_PIPE_CONNECTED.to_hresult() || e.code() == ERROR_NO_DATA.to_hresult(),
    }
}

fn create_instance(name: &[u16], first: bool) -> io::Result<File> {
    static SD: OnceLock<usize> = OnceLock::new();
    let sd = *SD.get_or_init(|| build_descriptor().unwrap_or(0));
    let security = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd as *mut c_void,
        bInheritHandle: false.into(),
    };
    let h = unsafe {
        CreateNamedPipeW(
            PCWSTR(name.as_ptr()),
            PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { FILE_FLAGS_AND_ATTRIBUTES(0) },
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            64 * 1024,
            64 * 1024,
            0,
            Some(&security),
        )
    };
    if h.is_invalid() {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_handle(h.0) })
}

pub(crate) fn own_sid() -> Option<String> {
    unsafe {
        let token = jayos_core::own_token(TOKEN_QUERY)?;
        let mut buf = [0u64; 32];
        let mut len = 0u32;
        GetTokenInformation(*token, TokenUser, Some(buf.as_mut_ptr().cast()), std::mem::size_of_val(&buf) as u32, &mut len).ok()?;
        let user = &*(buf.as_ptr().cast::<TOKEN_USER>());
        let mut sid_str = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut sid_str).ok()?;
        let sid = sid_str.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(sid_str.0.cast())));
        sid
    }
}

fn build_descriptor() -> Option<usize> {
    let wide = jayos_core::wide(&format!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{})", own_sid()?));
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(wide.as_ptr()), SDDL_REVISION_1, &mut sd, None).ok()?;
        Some(sd.0 as usize)
    }
}

fn read_request(file: File, slot: Arc<()>, deadline: Duration) -> Option<Incoming> {
    let wire: WireRequest = protocol::within(&file, deadline, || protocol::read_line(&mut BufReader::new(&file))).ok().flatten()?;
    (wire.v == protocol::VERSION).then(|| Incoming {
        request: wire.request,
        extra: wire.extra,
        responder: Responder { pipe: wire.wait.then_some(file), _slot: slot },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_that_already_left_is_still_read() {
        use std::io::{Read, Write};
        let name = format!(r"\\.\pipe\jayos-test-left-{}", std::process::id());
        let wide = jayos_core::wide(&name);
        let mut pipe = create_instance(&wide, true).unwrap();
        std::fs::OpenOptions::new().read(true).write(true).open(&name).unwrap().write_all(b"done\n").unwrap();
        assert!(wait_for_client(&pipe));
        let mut got = [0u8; 5];
        pipe.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"done\n");
    }
}
