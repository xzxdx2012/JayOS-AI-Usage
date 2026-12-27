use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufRead, Read, Write};
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use jayos_core::model::{HookAnswer, HookRequest};
use jayos_core::providers::util::hash_of;
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::IO::CancelIoEx;

pub const VERSION: u32 = 1;

pub const MAX_LINE: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WireRequest {
    pub v: u32,
    pub request: HookRequest,
    #[serde(default)]
    pub extra: RequestExtra,
    pub wait: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    Done,
    Ask,
    Permission,
    Idle,
    Input,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestExtra {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice_kind: Option<NoticeKind>,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub truncated: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub in_app: bool,
    pub mono: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub grants: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<Question>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub chain: Vec<u32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub app_session: String,
    #[serde(skip)]
    pub origin: Option<Origin>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tool_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tool_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub transcript: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub call: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allow_options: Vec<AllowOption>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AllowOption {
    pub kind: AllowKind,
    pub what: String,
    pub scope: Scope,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllowKind {
    Rule,
    Folder,
    Mode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Session,
    Project,
    ProjectShared,
    User,
}

impl Scope {
    pub fn from_destination(d: &str) -> Option<Scope> {
        Some(match d {
            "session" | "cliArg" => Scope::Session,
            "localSettings" => Scope::Project,
            "projectSettings" => Scope::ProjectShared,
            "userSettings" => Scope::User,
            _ => return None,
        })
    }
}

pub fn call_stamp(tool: &str, input: &serde_json::Value) -> String {
    let mut input = input.clone();
    input.sort_all_objects();
    format!("{:016x}", hash_of(&format!("{tool}\u{1f}{input}")))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    DeepSeek,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub question: String,
    #[serde(default)]
    pub header: String,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    #[serde(default)]
    pub multi_select: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reply", content = "data", rename_all = "snake_case")]
pub enum Reply {
    Answer(HookAnswer),
    Questions(BTreeMap<String, String>),
    AllowWith(u32),
}

pub fn within<T>(pipe: &File, limit: Duration, talk: impl FnOnce() -> T) -> T {
    let raw = pipe.as_raw_handle() as usize;
    let (done, over) = mpsc::channel::<()>();
    let watchdog = std::thread::spawn(move || {
        let mut left = limit;
        while over.recv_timeout(left) == Err(RecvTimeoutError::Timeout) {
            let _ = unsafe { CancelIoEx(HANDLE(raw as RawHandle), None) };
            left = Duration::from_millis(50);
        }
    });
    let got = talk();
    drop(done);
    let _ = watchdog.join();
    got
}

pub fn write_line<T: Serialize>(w: &mut impl Write, value: &T) -> io::Result<()> {
    let mut buf = serde_json::to_vec(value).map_err(io::Error::other)?;
    buf.push(b'\n');
    w.write_all(&buf)?;
    w.flush()
}

pub fn read_line<T: for<'de> Deserialize<'de>>(r: &mut impl BufRead) -> io::Result<Option<T>> {
    let mut buf = Vec::new();
    let mut limited = r.by_ref().take(MAX_LINE as u64 + 1);
    let n = limited.read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > MAX_LINE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
    }
    if buf.last() != Some(&b'\n') {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "partial line"));
    }
    serde_json::from_slice(&buf).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jayos_core::model::{AgentKind, HookRequestKind};

    #[test]
    fn line_round_trip() {
        let req = WireRequest {
            v: VERSION,
            request: HookRequest {
                id: "ab".repeat(16),
                agent: AgentKind::Claude,
                session: "s".into(),
                cwd: "C:\\x".into(),
                kind: HookRequestKind::Permission { tool: "Bash".into(), detail: "ls\n".into(), can_always_allow: true },
            },
            extra: RequestExtra { title: "Run a command".into(), ..Default::default() },
            wait: true,
        };
        let mut buf = Vec::new();
        write_line(&mut buf, &req).unwrap();
        assert_eq!(buf.iter().filter(|b| **b == b'\n').count(), 1, "exactly one newline");
        let back: WireRequest = read_line(&mut &buf[..]).unwrap().unwrap();
        assert_eq!(back, req);

        let reply = Reply::Answer(HookAnswer::Deny { message: Some("no".into()) });
        let mut buf = Vec::new();
        write_line(&mut buf, &reply).unwrap();
        let back: Reply = read_line(&mut &buf[..]).unwrap().unwrap();
        assert_eq!(back, reply);
    }

    #[test]
    fn stamps_ignore_key_order() {
        let a: serde_json::Value = serde_json::from_str(r#"{"command":"ls","description":"x","n":[1,{"b":1,"a":2}]}"#).unwrap();
        let b: serde_json::Value = serde_json::from_str(r#"{"n":[1,{"a":2,"b":1}],"description":"x","command":"ls"}"#).unwrap();
        assert_eq!(call_stamp("Bash", &a), call_stamp("Bash", &b));
        assert_ne!(call_stamp("Bash", &a), call_stamp("Edit", &a));
        assert_eq!(call_stamp("Bash", &a).len(), 16);
    }

    #[test]
    fn old_wire_requests_still_parse() {
        let line = r#"{"v":1,"request":{"id":"ab","agent":"claude","session":"s","cwd":"C:/x","kind":"permission","tool":"Bash","detail":"ls","can_always_allow":true},"extra":{"title":"Run a command","truncated":false,"mono":true,"grants":["g"],"repeat":false},"wait":true}"#;
        let w: WireRequest = serde_json::from_str(line).unwrap();
        assert!(w.extra.allow_options.is_empty() && w.extra.tool_name.is_empty());
        let r: Reply = serde_json::from_str(r#"{"reply":"answer","data":{"answer":"allow"}}"#).unwrap();
        assert_eq!(r, Reply::Answer(HookAnswer::Allow));
        assert_eq!(serde_json::to_string(&Reply::AllowWith(2)).unwrap(), r#"{"reply":"allow_with","data":2}"#);
    }

    #[test]
    fn eof_and_partial() {
        let r: io::Result<Option<Reply>> = read_line(&mut &b""[..]);
        assert!(r.unwrap().is_none());
        let r: io::Result<Option<Reply>> = read_line(&mut &b"{\"reply\""[..]);
        assert!(r.is_err());
    }
}
