use std::path::{Path, PathBuf};

fn skipped(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["docker-desktop", "rancher-desktop"].iter().any(|s| n.starts_with(s))
}

pub fn parse_list(bytes: &[u8]) -> Vec<String> {
    let text = if bytes.len() >= 2 && bytes.len().is_multiple_of(2) && bytes.iter().skip(1).step_by(2).filter(|b| **b == 0).count() * 2 >= bytes.len() / 2 {
        let w: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&w)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\0').to_string())
        .filter(|l| !l.is_empty() && !skipped(l))
        .collect()
}

fn vm_running() -> bool {
    jayos_core::processes().iter().any(|p| ["vmmem", "vmmemwsl"].iter().any(|n| p.2.eq_ignore_ascii_case(n)))
}

fn running_distros() -> Vec<String> {
    use std::os::windows::process::CommandExt;
    if !vm_running() {
        return Vec::new();
    }
    let out = std::process::Command::new("wsl.exe").args(["--list", "--running", "--quiet"]).creation_flags(0x0800_0000).output();
    out.ok().filter(|o| o.status.success()).map(|o| parse_list(&o.stdout)).unwrap_or_default()
}

pub fn roots_in(distro_root: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut homes = vec![distro_root.join("root")];
    if let Ok(rd) = std::fs::read_dir(distro_root.join("home")) {
        homes.extend(rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()));
    }
    let logs = |at: &str| homes.iter().map(|h| h.join(at)).filter(|p| p.is_dir()).collect();
    (logs(r".claude\projects"), logs(r".codex\sessions"))
}

pub fn roots(on: bool) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut claude, mut codex) = (Vec::new(), Vec::new());
    for d in if on { running_distros() } else { Vec::new() } {
        let (a, b) = roots_in(&PathBuf::from(format!(r"\\wsl.localhost\{d}")));
        claude.extend(a);
        codex.extend(b);
    }
    (claude, codex)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wsl_list_output() {
        let utf16: Vec<u8> = "Ubuntu-24.04\r\ndocker-desktop\r\nDebian\r\n\r\n".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(parse_list(&utf16), vec!["Ubuntu-24.04", "Debian"]);
        assert_eq!(parse_list(b"Arch\nrancher-desktop-data\n"), vec!["Arch"]);
        assert!(parse_list(&[]).is_empty());
    }

    #[test]
    fn finds_root_and_home_logs() {
        let d = jayos_core::files::Temp::new("wsl");
        std::fs::create_dir_all(d.join("root/.claude/projects")).unwrap();
        std::fs::create_dir_all(d.join("home/me/.codex/sessions")).unwrap();
        std::fs::create_dir_all(d.join("home/me/.claude/projects")).unwrap();
        std::fs::create_dir_all(d.join("home/other")).unwrap();
        let (c, x) = roots_in(&d);
        assert_eq!(c.len(), 2);
        assert_eq!(x, vec![d.join("home").join("me").join(".codex").join("sessions")]);
    }
}
