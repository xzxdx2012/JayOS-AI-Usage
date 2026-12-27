use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};

use jayos_core::model::ProviderId;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
const SMALL: u64 = 1_000_000;
const SCRIPT: &str = "[Console]::OutputEncoding = [Text.Encoding]::UTF8
$ProgressPreference = 'SilentlyContinue'
$global:biggest = 0
function Show-Load($size, $file) {
  Set-StrictMode -Off
  if ($size -lt $global:biggest) { return }
  $global:biggest = $size
  [Console]::WriteLine('@@get ' + $size + ' ' + $file)
}
function Write-Host {
  Set-StrictMode -Off
  if (-not $OutFile -or $totalBytes -le 0) { return }
  if ($totalRead -ge $totalBytes) { [Console]::WriteLine('@@got') } elseif ($totalBytes -ne $global:biggest) { Show-Load $totalBytes $OutFile }
}
function Invoke-WebRequest {
  Set-StrictMode -Off
  $f = [array]::IndexOf($args, '-OutFile'); $u = [array]::IndexOf($args, '-Uri')
  if ($f -lt 0 -or $u -lt 0) { return Microsoft.PowerShell.Utility\\Invoke-WebRequest @args }
  $n = 0
  try { $q = [Net.WebRequest]::Create([string]$args[$u + 1]); $q.Method = 'HEAD'; $q.Timeout = 8000; $a = $q.GetResponse(); $n = $a.ContentLength; $a.Close() } catch {}
  Show-Load $n $args[$f + 1]
  Microsoft.PowerShell.Utility\\Invoke-WebRequest @args
  [Console]::WriteLine('@@got')
}
function Get-Setup($url, $silent) {
  $exe = Join-Path $env:TEMP ('jayos-' + $PID + '-setup.exe')
  try {
    Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $exe
    if ((Get-AuthenticodeSignature $exe).Status -ne 'Valid') { throw 'The download is damaged' }
    $setup = Start-Process $exe $silent -PassThru
    $setup.WaitForExit()
  } finally { Remove-Item $exe -ErrorAction Ignore }
}
try { COMMAND } catch { [Console]::WriteLine('@@err ' + $_); exit 1 }";

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    Starting,
    Loading { file: PathBuf, total: u64 },
    Finishing,
    Failed(String),
}

struct Job {
    id: ProviderId,
    pid: u32,
    stage: Stage,
}

static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());

fn jobs() -> MutexGuard<'static, Vec<Job>> {
    JOBS.lock().unwrap_or_else(|e| e.into_inner())
}

fn after(now: &Stage, line: &str) -> Option<Stage> {
    let (word, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
    match (word, now) {
        ("@@err", _) => Some(Stage::Failed(rest.chars().take(140).collect())),
        (_, Stage::Failed(_)) => None,
        ("@@get", _) => {
            let (total, file) = rest.split_once(' ')?;
            let total = total.parse().unwrap_or(0);
            (total == 0 || total >= SMALL).then(|| Stage::Loading { file: file.into(), total })
        }
        ("@@got", Stage::Loading { .. }) => Some(Stage::Finishing),
        _ => None,
    }
}

fn spawn(command: &str) -> std::io::Result<Child> {
    let mut cmd = Command::new("powershell.exe");
    if let Ok(path) = std::env::join_paths(jayos_core::providers::util::tool_dirs()) {
        cmd.env("PATH", path);
    }
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &SCRIPT.replace("COMMAND", command)])
        .env("CODEX_NON_INTERACTIVE", "1")
        .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
}

fn follow(pid: u32, out: impl Read) {
    for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
        if let Some(job) = jobs().iter_mut().find(|j| j.pid == pid)
            && let Some(stage) = after(&job.stage, &String::from_utf8_lossy(&line))
        {
            job.stage = stage;
        }
    }
}

pub fn start(id: ProviderId, command: &str, installed: fn(ProviderId) -> bool) {
    let mut list = jobs();
    if list.iter().any(|j| j.id == id && !matches!(j.stage, Stage::Failed(_))) {
        return;
    }
    list.retain(|j| j.id != id);
    let mut child = match spawn(command) {
        Ok(child) => child,
        Err(e) => return list.push(Job { id, pid: 0, stage: Stage::Failed(e.to_string()) }),
    };
    let pid = child.id();
    list.push(Job { id, pid, stage: Stage::Starting });
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || follow(pid, out));
    }
    std::thread::spawn(move || {
        let _ = child.wait();
        let ok = installed(id);
        let mut list = jobs();
        if ok {
            list.retain(|j| j.pid != pid);
        } else if let Some(job) = list.iter_mut().find(|j| j.pid == pid && !matches!(j.stage, Stage::Failed(_))) {
            job.stage = Stage::Failed(String::new());
        }
    });
}

pub fn cancel(id: ProviderId) {
    let mut list = jobs();
    let Some(i) = list.iter().position(|j| j.id == id && matches!(j.stage, Stage::Starting | Stage::Loading { .. })) else { return };
    let job = list.remove(i);
    std::thread::spawn(move || {
        let _ = Command::new("taskkill.exe").args(["/T", "/F", "/PID", &job.pid.to_string()]).creation_flags(CREATE_NO_WINDOW).status();
        if let Stage::Loading { file, .. } = job.stage {
            let _ = jayos_core::files::patiently(|| std::fs::remove_file(&file));
        }
    });
}

pub fn stage(id: ProviderId) -> Option<Stage> {
    jobs().iter().find(|j| j.id == id).map(|j| j.stage.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_progress_lines() {
        let big = Stage::Loading { file: "C:\\Users\\Ann Lee\\claude.exe".into(), total: 328_540_832 };
        let failed = Stage::Failed("no network".into());
        assert_eq!(after(&Stage::Starting, "@@get 328540832 C:\\Users\\Ann Lee\\claude.exe\r"), Some(big.clone()));
        assert_eq!(after(&Stage::Starting, "@@get -1 C:\\a"), Some(Stage::Loading { file: "C:\\a".into(), total: 0 }));
        assert_eq!(after(&Stage::Starting, "@@get 512 C:\\sums"), None, "a checksum list is not worth a bar");
        assert_eq!(after(&Stage::Starting, "@@got"), None);
        assert_eq!(after(&big, "@@got"), Some(Stage::Finishing));
        assert_eq!(after(&big, "@@err no network"), Some(failed.clone()));
        assert_eq!(after(&failed, "@@get 328540832 C:\\a"), None);
        assert_eq!(after(&Stage::Starting, "==> Installing Codex CLI"), None);
    }

    fn failure(id: ProviderId, command: &str) -> String {
        start(id, command, |_| false);
        assert!(stage(id).is_some());
        let end = std::time::Instant::now() + std::time::Duration::from_secs(40);
        loop {
            match stage(id) {
                Some(Stage::Failed(why)) => return why,
                now => assert!(std::time::Instant::now() < end, "{now:?}"),
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    #[test]
    fn a_failed_command_says_why() {
        assert_eq!(failure(ProviderId::Grok, "throw 'no network'"), "no network");
    }

    fn said(script: &str) -> Vec<String> {
        let out = Command::new("powershell.exe").args(["-NoProfile", "-Command", &SCRIPT.replace("COMMAND", script)]).creation_flags(CREATE_NO_WINDOW).output().unwrap();
        String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect()
    }

    #[test]
    fn a_script_with_its_own_download_shows_progress_too() {
        let script = "function Get-It($OutFile, $totalBytes) { foreach ($totalRead in 1, $totalBytes) { Write-Host 'x' -NoNewline } }
            Get-It C:\\big 9000000; Get-It C:\\small 5000000";
        assert_eq!(said(script), ["@@get 9000000 C:\\big", "@@got", "@@got"]);
    }

    #[test]
    fn a_strict_script_runs_to_its_end() {
        let dir = jayos_core::files::Temp::new("strict");
        let (from, to) = (dir.join("from.bin"), dir.join("to.bin"));
        std::fs::write(&from, "x").unwrap();
        let url = format!("file:///{}", from.display().to_string().replace('\\', "/"));
        let script = format!(
            "iex 'Set-StrictMode -Version Latest; $ErrorActionPreference = \"Stop\"
            function Step {{ Write-Host \"==> Installing\" -ForegroundColor Cyan }}
            Step; Write-Host \"\"; Invoke-WebRequest -UseBasicParsing -Uri \"{url}\" -OutFile \"{}\"; Write-Host done; [Console]::WriteLine(\"end\")'",
            to.display()
        );
        let said = said(&script);
        assert_eq!(said.last().map(String::as_str), Some("end"), "{said:?}");
        assert_eq!(std::fs::read(&to).unwrap(), b"x");
    }

    #[test]
    fn an_unsigned_setup_is_never_run() {
        let page = std::env::temp_dir().join(format!("jayos-unsigned-{}.exe", std::process::id()));
        std::fs::write(&page, "MZ").unwrap();
        let url = format!("file:///{}", page.display().to_string().replace('\\', "/"));
        assert_eq!(failure(ProviderId::Cursor, &format!("Get-Setup '{url}' '/S'")), "The download is damaged");
        let _ = std::fs::remove_file(page);
    }
}
