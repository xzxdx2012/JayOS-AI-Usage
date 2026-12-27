use std::collections::HashMap;
use std::path::Path;

pub type Stored = HashMap<String, Vec<String>>;

fn walk(dir: &Path, depth: u32, out: &mut Vec<String>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        out.push(e.file_name().to_string_lossy().into_owned());
        if depth > 0 && e.file_type()?.is_dir() {
            walk(&e.path(), depth - 1, out)?;
        }
    }
    Ok(())
}

fn names(dir: &Path, depth: u32, also: Option<&Path>) -> Option<Vec<String>> {
    let mut out = Vec::new();
    walk(dir, depth, &mut out).ok()?;
    if let Some(d) = also.filter(|d| d.exists()) {
        walk(d, depth, &mut out).ok()?;
    }
    out.iter().any(|n| n.contains(".jsonl")).then_some(out)
}

pub fn stored() -> Stored {
    stored_in(&jayos_core::paths::claude_dir(), &jayos_core::paths::codex_dir(), &jayos_core::paths::dsh_dir())
}

fn stored_in(claude: &Path, codex: &Path, dsh: &Path) -> Stored {
    [
        ("claude", names(&claude.join("projects"), 1, None)),
        ("codex", names(&codex.join("sessions"), 3, Some(&codex.join("archived_sessions")))),
        ("deepseek", names(&dsh.join("sessions"), 2, None)),
    ]
    .into_iter()
    .filter_map(|(a, n)| Some((a.to_string(), n?)))
    .collect()
}

pub fn deleted(stored: &Stored, agent: &str, session: &str) -> bool {
    let its_file = |n: &String| n.contains(session) && (agent == "deepseek" || n.contains(".jsonl"));
    stored.get(agent).is_some_and(|all| !all.iter().any(its_file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_without_its_file_is_deleted() {
        let d = crate::mailbox::tests::tmp("stored");
        let put = |p: &str| {
            let p = d.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        };
        let look = || stored_in(&d.join("c"), &d.join("x"), &d.join("h"));
        assert!(look().is_empty() && !deleted(&look(), "claude", "s1"), "no folder: nobody can tell");
        std::fs::create_dir_all(d.join("c/projects/p")).unwrap();
        assert!(!deleted(&look(), "claude", "s1"), "an empty folder says nothing");
        put("c/projects/p/s1.jsonl");
        put("c/projects/p/s5.desktop-released.json");
        put("x/sessions/2026/12/24/rollout-2026-12-24T01-02-03-s2.jsonl");
        put("x/archived_sessions/rollout-s3.jsonl");
        put("h/sessions/w/session-s4/session.v4.jsonl.zstd");
        let s = look();
        for (a, id) in [("claude", "s1"), ("codex", "s2"), ("codex", "s3"), ("deepseek", "session-s4"), ("claude", ""), ("grok", "s9")] {
            assert!(!deleted(&s, a, id), "{a} {id}");
        }
        for (a, id) in [("claude", "s2"), ("claude", "s5"), ("codex", "s9"), ("deepseek", "session-s9")] {
            assert!(deleted(&s, a, id), "{a} {id}");
        }
    }
}
