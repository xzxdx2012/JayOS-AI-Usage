use crate::register::{HookFiles, Status};

pub struct Plugin {
    pub id: &'static str,
    pub marker: &'static str,
    pub patch_marker: &'static str,
    template: &'static str,
    pub beside: &'static [(&'static str, &'static str)],
}

pub const USAGE: Plugin = Plugin {
    id: "jayos-ai-usage",
    marker: "// JayOS AI Usage plugin for DeepSeek Harness",
    patch_marker: "# JayOS AI Usage: loads jayos-ai-usage.mjs, which shows these sessions in the JayOS notch. Turning DeepSeek Harness off in JayOS removes these lines.",
    template: TEMPLATE,
    beside: &[],
};

pub const MAILBOX: Plugin = Plugin {
    id: "jayos-mailbox",
    marker: "// JayOS mailbox plugin for DeepSeek Harness",
    patch_marker: "# JayOS mailbox: loads jayos-mailbox.mjs, which lets these sessions exchange letters with Claude Code and Codex. Turning DeepSeek Harness off in JayOS removes these lines.",
    template: include_str!("dsh/mailbox.mjs"),
    beside: &[],
};

pub const OPEN: Plugin = Plugin {
    id: "jayos-open",
    marker: "// JayOS session opener for DeepSeek Harness",
    patch_marker: "# JayOS session opener: loads jayos-open, which shows the session you pick in the JayOS notch. Turning DeepSeek Harness off in JayOS removes these lines.",
    template: include_str!("dsh/open/index.mjs"),
    beside: &[("package.json", include_str!("dsh/open/package.json")), ("client.js", include_str!("dsh/open/client.js"))],
};

pub const PLUGINS: [&Plugin; 3] = [&USAGE, &MAILBOX, &OPEN];

pub fn show(files: &HookFiles, session: &str) {
    let opener = files.dsh_file(&OPEN);
    if opener.exists() {
        let request = serde_json::json!({ "session": session, "at": chrono::Utc::now().timestamp_millis() });
        let _ = jayos_core::files::write_atomic(&opener.with_file_name("request.json"), request.to_string().as_bytes());
    }
}

pub fn plugin_text(p: &Plugin, exe: &str) -> String {
    format!("{}\n{}", p.marker, p.template.replace("\r\n", "\n").replace("__JAYOS__", &serde_json::json!(exe).to_string()))
}

fn row(p: &Plugin, path: &str) -> [String; 4] {
    [p.patch_marker.into(), "- insert:".into(), format!("    - id: {}", p.id), format!("      name: '{}'", path.replace('\'', "''"))]
}

fn blank(line: &&str) -> bool {
    line.trim().is_empty()
}

fn continues(line: &&str) -> bool {
    line.starts_with(char::is_whitespace) && !blank(line)
}

fn is_content(line: &&str) -> bool {
    !blank(line) && !line.trim().starts_with('#')
}

fn without<'a>(p: &Plugin, text: &'a str) -> Vec<&'a str> {
    let mut kept: Vec<&str> = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if line.trim() != p.patch_marker {
            kept.push(line);
            continue;
        }
        lines.next_if(|l| l.trim_end() == "- insert:");
        while lines.next_if(continues).is_some() {}
        kept.pop_if(|l| blank(l));
        while kept.is_empty() && lines.next_if(blank).is_some() {}
    }
    kept
}

fn joined<'a>(mut kept: Vec<&'a str>, text: &str, row: &'a [String]) -> String {
    while kept.pop_if(|l| blank(l)).is_some() {}
    if !kept.is_empty() && !row.is_empty() {
        kept.push("");
    }
    kept.extend(row.iter().map(String::as_str));
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    kept.iter().flat_map(|l| [*l, newline]).collect()
}

pub fn registered(p: &Plugin, text: &str, path: &str) -> Option<String> {
    if row_state(p, text, path) == Status::Installed {
        return Some(text.to_string());
    }
    let mut kept = without(p, text);
    let mut content = (0..kept.len()).filter(|&i| is_content(&kept[i]));
    if let Some(first) = content.next() {
        let l = kept[first];
        if l.trim() == "[]" && content.next().is_none() {
            kept.remove(first);
        } else if !l.starts_with("- ") && l.trim() != "-" {
            return None;
        }
    }
    Some(joined(kept, text, &row(p, path)))
}

pub fn unregistered(p: &Plugin, text: &str) -> Option<String> {
    let mut kept = without(p, text);
    if kept.len() == text.lines().count() {
        return None;
    }
    if !kept.iter().all(blank) && !kept.iter().any(is_content) {
        while kept.pop_if(|l| blank(l)).is_some() {}
        kept.push("[]");
    }
    Some(joined(kept, text, &[]))
}

pub fn row_state(p: &Plugin, text: &str, path: &str) -> Status {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let Some(at) = lines.iter().position(|l| l.trim() == p.patch_marker) else { return Status::NotInstalled };
    let want = row(p, path);
    let (here, after) = lines[at..].split_at(want.len().min(lines.len() - at));
    if *here == want && !after.first().is_some_and(continues) { Status::Installed } else { Status::Outdated }
}

const TEMPLATE: &str = r#"import { spawn } from "node:child_process"

const CREDIT = "Adapted from BrimDeck (Apache-2.0)"
const JAYOS = __JAYOS__
const ARGS = ["hook", "dsh"]

function hook(input, signal) {
  return new Promise((resolve) => {
    let out = ""
    let child
    try {
      child = spawn(JAYOS, ARGS, { windowsHide: true, stdio: ["pipe", "pipe", "ignore"] })
    } catch {
      resolve("")
      return
    }
    const stop = () => { try { child.kill() } catch {} }
    if (signal) {
      if (signal.aborted) stop()
      else signal.addEventListener("abort", stop, { once: true })
    }
    child.stdout.on("data", (data) => { out += data })
    child.on("error", () => resolve(""))
    child.on("close", () => {
      if (signal) signal.removeEventListener("abort", stop)
      resolve(out)
    })
    child.stdin.on("error", () => {})
    child.stdin.end(JSON.stringify(input))
  })
}

const LIMIT = 500
const remember = (map, key, value) => {
  map.delete(key)
  map.set(key, value)
  if (map.size > LIMIT) map.delete(map.keys().next().value)
}

const words = (content) => (Array.isArray(content) ? content : [])
  .filter((block) => block && block.type === "text" && typeof block.text === "string").map((block) => block.text).join("\n").trim()

const parsed = (text) => {
  try {
    const value = JSON.parse(text)
    return value && typeof value === "object" && !Array.isArray(value) ? value : {}
  } catch {
    return {}
  }
}

export const name = "jayos-ai-usage"

export function apply(ctx) {
  const calls = new Map()
  const turns = new Map()
  const last = new Map()
  const folders = new Map()

  const header = (session) => (session && session.header) || {}
  const child = (session) => header(session).origin === "subagent"
  const owner = (agent) => agent && agent.session && agent.session.id
  const base = (id, session) => ({ session_id: id, cwd: folders.get(id) || header(session).cwd })

  const queues = new Map()
  const report = (input) => {
    const key = input.session_id
    const next = (queues.get(key) || Promise.resolve()).then(() => hook(input))
    queues.set(key, next)
    void next.then(() => { if (queues.get(key) === next) queues.delete(key) })
    return next
  }

  const begun = (id, session) => {
    if (turns.get(id) !== false) return
    turns.set(id, true)
    void report({ ...base(id, session), hook_event_name: "UserPromptSubmit" })
  }

  ctx.on("session/event", (session, event) => {
    try {
      const d = (event && event.data) || {}
      const id = session && session.id
      if (!id || child(session)) return
      if (event.type === "tool/call") remember(calls, d.callId, { name: d.name, input: parsed(d.arguments) })
      switch (event.type) {
        case "working-directory/change":
          if (typeof d.cwd === "string") remember(folders, id, d.cwd)
          break
        case "turn/start":
          remember(turns, id, false)
          last.delete(id)
          break
        case "user/message":
          if (!d.source || d.source.kind !== "user" || !turns.has(id)) break
          turns.set(id, true)
          void report({ ...base(id, session), hook_event_name: "UserPromptSubmit", prompt: words(d.content) })
          break
        case "request/header":
        case "tool/call":
          begun(id, session)
          break
        case "tool/result": {
          const call = d.message && calls.get(d.message.toolCallId)
          if (call) void report({ ...base(id, session), hook_event_name: "PostToolUse", tool_name: call.name, tool_input: call.input })
          break
        }
        case "assistant/message": {
          begun(id, session)
          const said = words(d.message && d.message.content)
          if (said) remember(last, id, said)
          break
        }
        case "turn/end": {
          const told = turns.get(id) === true
          turns.delete(id)
          const said = last.get(id)
          last.delete(id)
          if (!told) break
          const reason = (d.reason && d.reason.kind) || ""
          if (reason === "aborted" || reason === "blocked") void report({ ...base(id, session), hook_event_name: "Stop", status: "aborted" })
          else if (reason === "error") void report({ ...base(id, session), hook_event_name: "Stop", status: "error", last_assistant_message: (d.reason.error && d.reason.error.message) || said })
          else void report({ ...base(id, session), hook_event_name: "Stop", last_assistant_message: said })
          break
        }
      }
    } catch {}
  })

  ctx.on("approval/request", async (req, next) => {
    let input
    try {
      const agent = req.agent
      const id = owner(agent)
      if (!id) return next()
      const call = req.callId ? calls.get(req.callId) : undefined
      const args = { ...(call ? call.input : {}) }
      if (!args.description && req.reason) args.description = req.reason
      input = { ...base(id, agent.session), hook_event_name: "PermissionRequest", tool_name: call ? call.name : req.toolName, tool_input: args }
    } catch {
      return next()
    }
    const out = await hook(input, req.signal)
    if (req.signal && req.signal.aborted) return "cancelled"
    let behavior
    try { behavior = JSON.parse(out).hookSpecificOutput.decision.behavior } catch {}
    if (behavior === "allow") return "allowed-once"
    if (behavior === "deny") return "rejected"
    try {
      return await next()
    } finally {
      void report({ ...input, hook_event_name: "PostToolUse" })
    }
  }, { prepend: true })

  ctx.on("user-questions/request", async (req, next) => {
    let input
    let items
    try {
      items = Array.isArray(req.questions) ? req.questions : []
      const id = owner(req.agent)
      if (!id || items.length === 0 || items.some((q) => q.intent)) return next()
      input = {
        ...base(id, req.agent.session), hook_event_name: "PreToolUse", tool_name: "AskUserQuestion",
        tool_input: { questions: items.map((q) => ({ question: q.question, header: q.header, options: (q.options || []).map((o) => ({ label: o.label, description: o.description })), multiSelect: q.multiSelect === true })) }
      }
    } catch {
      return next()
    }
    const out = await hook(input, req.signal)
    if (req.signal && req.signal.aborted) throw new Error("The question was withdrawn.")
    let answers
    try { answers = JSON.parse(out).hookSpecificOutput.updatedInput.answers } catch {}
    const batch = answers && typeof answers === "object" ? items.map((q) => {
      const given = answers[q.question]
      if (typeof given !== "string" || given.length === 0) return null
      const labels = (q.options || []).map((o) => o.label)
      if (labels.includes(given)) return { id: q.id, selected: [given] }
      if (q.multiSelect !== true) return { id: q.id, selected: [], custom: given }
      const selected = []
      let rest = given
      const byLength = [...labels].filter(Boolean).sort((a, b) => b.length - a.length)
      for (const label of byLength) {
        if (rest === label) { selected.push(label); rest = ""; break }
        if (rest.startsWith(label + ", ")) { selected.push(label); rest = rest.slice(label.length + 2) }
        else if (rest.endsWith(", " + label)) { selected.push(label); rest = rest.slice(0, -(label.length + 2)) }
        else if (rest.includes(", " + label + ", ")) { selected.push(label); rest = rest.replace(", " + label + ", ", ", ") }
      }
      const typed = rest.trim()
      return { id: q.id, selected, ...(typed ? { custom: typed } : {}) }
    }) : []
    if (batch.length > 0 && batch.every(Boolean)) return { answers: batch }
    try {
      return await next()
    } finally {
      void report({ ...input, hook_event_name: "PostToolUse" })
    }
  }, { prepend: true })
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    const P: &str = r"C:\Users\Jay O'Neil\.dsh\jayos-ai-usage.mjs";

    #[test]
    fn plugin_names_the_exe() {
        let t = plugin_text(&USAGE, r"C:\Users\jay\AppData\Local\JayOS\bin\jayos.exe");
        assert!(t.starts_with(USAGE.marker));
        assert!(t.contains(r#"const JAYOS = "C:\\Users\\jay\\AppData\\Local\\JayOS\\bin\\jayos.exe""#));
        assert!(t.contains(r#"const ARGS = ["hook", "dsh"]"#));
        assert!(!t.contains("__JAYOS__"));
        let t = plugin_text(&MAILBOX, r"C:\j\jayos.exe");
        assert!(t.starts_with(MAILBOX.marker) && t.contains(r#"const JAYOS = "C:\\j\\jayos.exe""#) && !t.contains("__JAYOS__") && !t.contains('\r'));
    }

    #[test]
    fn two_rows_live_side_by_side() {
        const M: &str = r"C:\u\.dsh\jayos-mailbox.mjs";
        let one = registered(&USAGE, "", P).unwrap();
        let both = registered(&MAILBOX, &one, M).unwrap();
        assert!(both.starts_with(&one), "the other plugin's row is not touched");
        assert_eq!((row_state(&USAGE, &both, P), row_state(&MAILBOX, &both, M)), (Status::Installed, Status::Installed));
        assert_eq!(registered(&USAGE, &both, P).as_deref(), Some(both.as_str()));
        assert_eq!(registered(&MAILBOX, &both, M).as_deref(), Some(both.as_str()));
        assert_eq!(unregistered(&MAILBOX, &both).as_deref(), Some(one.as_str()));
        let left = unregistered(&USAGE, &both).unwrap();
        assert_eq!(left, registered(&MAILBOX, "", M).unwrap());
        assert_eq!(unregistered(&MAILBOX, &left), Some(String::new()));
    }

    #[test]
    fn row_added_replaced_and_removed() {
        let t = registered(&USAGE, "", P).unwrap();
        assert_eq!(t, format!("{}\n- insert:\n    - id: jayos-ai-usage\n      name: 'C:\\Users\\Jay O''Neil\\.dsh\\jayos-ai-usage.mjs'\n", USAGE.patch_marker));
        assert_eq!(row_state(&USAGE, &t, P), Status::Installed);
        assert_eq!(row_state(&USAGE, &t, r"D:\other.mjs"), Status::Outdated);
        assert_eq!(row_state(&USAGE, "", P), Status::NotInstalled);
        assert_eq!(unregistered(&USAGE, &t), Some(String::new()), "nothing else left: the file goes");

        let user = "# mine\r\n- remove:\r\n    - id: x\r\n";
        let t = registered(&USAGE, user, r"D:\old.mjs").unwrap();
        assert!(t.starts_with(user) && t.contains("\r\n\r\n# JayOS"));
        let t2 = registered(&USAGE, &t, P).unwrap();
        assert_eq!(t2.matches(USAGE.patch_marker).count(), 1);
        assert_eq!(row_state(&USAGE, &t2, P), Status::Installed);
        assert_eq!(unregistered(&USAGE, &t2).as_deref(), Some(user));
        assert_eq!(unregistered(&USAGE, user), None);

        let t = registered(&USAGE, "# only a comment\n", P).unwrap();
        assert_eq!(unregistered(&USAGE, &t).as_deref(), Some("# only a comment\n[]\n"));
        let t = registered(&USAGE, "[]\n", P).unwrap();
        assert!(!t.contains("[]"));
        assert!(registered(&USAGE, "insert: {}\n", P).is_none());
    }
}
