use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::mailbox::{self as mb, Config, Member};

pub const ROSTER: &str = "通讯录.md";

fn clean(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_control() || "\\/:*?\"<>|'‘’".contains(c) { '_' } else { c }).collect();
    t.trim().trim_matches('.').to_string()
}

fn own_words(prompt: &str) -> &str {
    let mut s = prompt.trim_start();
    while s.starts_with('<') {
        let Some(end) = s.find('>') else { break };
        let tag = s[1..end].split_whitespace().next().unwrap_or_default();
        if tag.is_empty() || !tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            break;
        }
        let close = format!("</{tag}>");
        match s.find(&close) {
            Some(i) => s = s[i + close.len()..].trim_start(),
            None => return "",
        }
    }
    let request = s.starts_with("# ").then(|| s.split_once("\n## My request")?.1.split_once(':')).flatten();
    request.map_or(s, |(_, words)| words.trim_start())
}

pub fn prompt_name(prompt: &str) -> String {
    let flat: String = own_words(prompt).split_whitespace().collect::<Vec<_>>().join(" ");
    clean(&flat.chars().take(16).collect::<String>())
}

fn now_stamp() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn new_name(members: &[Member], agent: &str, session: &str, cwd: &str, prompt: &str) -> (String, bool) {
    let base = Path::new(cwd).file_name().map(|n| clean(&n.to_string_lossy())).filter(|n| !n.is_empty()).unwrap_or_else(|| "agent".into());
    let tag = mb::agent_tag(agent);
    let plain = format!("{base}-{tag}");
    if mb::unique_name(members, session, &plain) == plain {
        return (plain, false);
    }
    let words = prompt_name(prompt);
    let wanted = if words.is_empty() { plain } else { format!("{words}-{tag}") };
    (mb::unique_name(members, session, &wanted), words.is_empty())
}

pub fn register(path: &Path, agent: &str, session: &str, cwd: &str, prompt: &str, pid: u32) -> Option<Config> {
    let cfg = Config::update(path, |c| {
        if !session.is_empty() && c.member_of(session).is_none() && c.ready() {
            let (name, auto) = new_name(&c.members, agent, session, cwd, prompt);
            c.members.push(Member { pid, auto, last_seen: now_stamp(), ..Member::new(&name, agent, session) });
        }
    })?;
    cfg.member_of(session).is_some().then_some(cfg)
}

fn touch(path: &Path, session: &str, pid: u32, event: &str, prompt: &str) -> Option<Config> {
    Config::update(path, |c| {
        let all = c.members.clone();
        let Some(m) = c.member_mut(session) else { return };
        let words = prompt_name(prompt);
        let named = event == "UserPromptSubmit" && m.auto && !words.is_empty();
        if named {
            m.rename(&mb::unique_name(&all, session, &format!("{words}-{}", mb::agent_tag(&m.agent))));
            m.auto = false;
        }
        let moved = pid != 0 && m.pid != pid;
        if moved {
            m.pid = pid;
        }
        if named || moved || !mb::seen_within(&m.last_seen, chrono::Utc::now(), 60) {
            m.last_seen = now_stamp();
        }
    })
}

pub(crate) fn write_roster(cfg: &Config) {
    if !cfg.dir.is_dir() {
        return;
    }
    let mut s = String::from("# 通讯录\n\n这台电脑上的 Claude Code、Codex 和 DeepSeek Harness 会话都在这里。给谁写信，就寄到谁的收件夹。\n\n| 名字 | 会话标题 | 谁 | 收件夹 | 状态 |\n|---|---|---|---|---|\n");
    for m in &cfg.members {
        let who = mb::agent_label(&m.agent);
        s += &format!("| {} | {} | {who} | {}\\ | {} |\n", m.name, m.title, cfg.inbox_dir(m).display(), if m.on { "开" } else { "关" });
    }
    s += &format!("\n## 怎么寄\n\n命令行：`{} mail send --to <名字> [--from <自己的名字>] [--reply-to <编号>] [--subject <标题>] <正文 或 @文件>`\n\n", mb::program_for(""));
    s += "\
         `--to` 也可以只写 `DeepSeek`、`Codex` 或 `Claude Code`：寄给还开着的、最近活动的那个会话。写会话标题也行。\n\n\
         也可以直接在对方收件夹里写一个 `.md`：文件名 `序号_年月日_时分_标题.md`，开头几行写 `发件人：` `收件人：` `编号：` `回复：`（回信才写）`要不要回：`，空一行后写正文。\n\n\
         每个对方每轮结束时会一次收到收件夹里所有排队的信。每个收件夹最多排 50 封；每两个人之间每小时最多 30 封；\
         连续互相回复 20 次后暂停，等用户说一句话才继续；7 天没送达的信移到 `过期\\`。送达很久的旧信会自动清理，要长期留的内容请存到别处。\n";
    let path = cfg.dir.join(ROSTER);
    if std::fs::read(&path).ok().as_deref() != Some(s.as_bytes()) {
        let _ = jayos_core::files::write_atomic(&path, s.as_bytes());
    }
}

pub fn on_hook(path: &Path, agent: &str, session: &str, cwd: &str, event: &str, prompt: &str, pid: u32) -> Option<(Config, Member)> {
    let mut cfg = Config::open(path)?;
    let event = if event == "UserPromptSubmit" && mb::is_letter(prompt) { "Letter" } else { event };
    if cfg.member_of(session).is_none() {
        cfg = register(path, agent, session, cwd, prompt, pid)?;
    } else if let Some(c) = touch(path, session, pid, event, prompt) {
        cfg = c;
    }
    let m = cfg.member_of(session)?.clone();
    if event == "UserPromptSubmit" {
        mb::note_prompt(&cfg, session);
    }
    if !m.told && m.on && mb::intro(&cfg, &m).is_some() && matches!(event, "UserPromptSubmit" | "SessionStart") {
        Config::update(path, |c| {
            if let Some(m) = c.member_mut(session) {
                m.told = true;
            }
        });
    }
    m.on.then_some((cfg, m))
}

pub fn rename(path: &Path, old: &str, new: &str) -> Result<Config, String> {
    let new = clean(new);
    if new.is_empty() {
        return Err("the new name is empty".into());
    }
    let mut done = Err(format!("no member named \"{old}\""));
    let cfg = Config::update(path, |c| {
        let old = |m: &Member| m.name.eq_ignore_ascii_case(old);
        if c.members.iter().any(|m| m.name.eq_ignore_ascii_case(&new) && !old(m)) {
            done = Err(format!("\"{new}\" is taken"));
        } else if let Some(m) = c.members.iter_mut().find(|m| old(m)) {
            m.rename(&new);
            done = Ok(());
        }
    })
    .ok_or("the mailbox is off")?;
    done.map(|()| cfg)
}

fn change(path: &Path, edit: impl FnOnce(&mut Config)) -> Result<Config, String> {
    Config::update(path, edit).ok_or_else(|| "mailbox.json cannot be read or written".into())
}

pub fn enable(path: &Path, dir: &Path) -> Result<Config, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if Config::load_from(path).is_none() {
        let _ = std::fs::rename(path, path.with_extension("json.bad"));
        Config::default().save_to(path).map_err(|e| e.to_string())?;
    }
    change(path, |c| {
        c.enabled = true;
        c.dir = dir.to_path_buf();
    })
}

pub fn take_part(path: &Path, sessions: &[(&str, bool)]) -> Result<Config, String> {
    change(path, |c| {
        for m in &mut c.members {
            if let Some((_, on)) = sessions.iter().find(|(s, _)| *s == m.session) {
                m.on = *on;
            }
        }
    })
}

#[derive(Clone, Debug, Default)]
pub struct SendArgs {
    pub to: String,
    pub from: String,
    pub reply_to: String,
    pub subject: String,
    pub body: String,
    pub no_reply: bool,
}

pub fn send(cfg: &Config, a: &SendArgs, now: chrono::DateTime<chrono::Local>) -> Result<(PathBuf, String), String> {
    if !cfg.dir.is_dir() {
        return Err("the mailbox folder does not exist".into());
    }
    let from = cfg.member_named(&a.from).ok_or_else(|| format!("sender \"{}\" is not a member; pass --from <your name>", a.from))?;
    let to = cfg.recipient(&a.to, &from.name).ok_or_else(|| format!("no member named \"{}\" (see 通讯录.md)", a.to))?;
    if from.name == to.name {
        return Err("a letter to yourself goes nowhere".into());
    }
    if !to.on {
        return Err(format!("{} has the mailbox switched off", to.name));
    }
    if a.body.trim().is_empty() {
        return Err("the letter is empty".into());
    }
    mb::sweep(cfg, to, SystemTime::now());
    let waiting = mb::queued(cfg, to).len();
    if waiting >= mb::MAX_QUEUED {
        return Err(format!("{}'s inbox is full ({waiting} letters waiting, max {}); wait until they have read some", to.name, mb::MAX_QUEUED));
    }
    let hour_ago = SystemTime::from(now) - std::time::Duration::from_secs(3600);
    let recent = mb::letters_from(cfg, to, &from.name, hour_ago) + mb::letters_from(cfg, from, &to.name, hour_ago);
    if recent >= mb::MAX_PER_HOUR {
        return Err(format!("{} and {} already exchanged {recent} letters this hour (max {}); try again later", from.name, to.name, mb::MAX_PER_HOUR));
    }
    let subject = if clean(&a.subject).is_empty() { "信" } else { &a.subject };
    let subject = clean(subject).split_whitespace().collect::<Vec<_>>().join("_");
    let id = |seq: u64| format!("{}-{seq}", to.name);
    let path = mb::post(&cfg.inbox_dir(to), mb::last_handed(cfg, to), |seq| {
        let mut text = format!("发件人：{}\n收件人：{}\n编号：{}\n", from.name, to.name, id(seq));
        if !a.reply_to.trim().is_empty() {
            text += &format!("回复：{}\n", a.reply_to.trim());
        }
        text += &format!("要不要回：{}\n\n{}\n", if a.no_reply || mb::says_no_reply(&a.body) { "不用" } else { "要" }, a.body.trim_end());
        (format!("{seq:03}_{}_{subject}.md", now.format("%Y%m%d_%H%M")), text)
    })
    .map_err(|e| e.to_string())?;
    let seq = path.file_name().and_then(|n| mb::seq_of(&n.to_string_lossy())).unwrap_or(0);
    Ok((path, id(seq)))
}

fn me(cfg: &Config) -> Option<&str> {
    let named = |s: &String| cfg.member_of(s).map(|m| m.name.as_str());
    let hint: Vec<String> = ["CODEX_THREAD_ID", "CLAUDE_CODE_SESSION_ID", "CLAUDE_SESSION_ID"].into_iter().filter_map(|k| std::env::var(k).ok()).collect();
    let chain: Vec<u32> = crate::client::ancestors().into_iter().filter(|(_, name)| !mb::is_shell(name)).map(|(pid, _)| pid).collect();
    std::env::var("DSH_SESSION_ID")
        .ok()
        .and_then(|s| named(&s))
        .or_else(|| mb::whoami(cfg, &chain, &hint).map(|m| m.name.as_str()))
        .or_else(|| hint.iter().find_map(named))
}

fn same_process(cfg: &Config, a: &str, b: &str) -> bool {
    cfg.member_named(a).zip(cfg.member_named(b)).is_some_and(|(a, b)| a.pid != 0 && a.pid == b.pid)
}

type Failure = (i32, String);

fn failed(code: i32, why: impl Into<String>) -> Failure {
    (code, why.into())
}

pub fn cli(args: &[String]) -> i32 {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["serve", "codex", ..] => {
            let input = std::thread::spawn(|| std::io::copy(&mut std::io::stdin(), &mut std::io::sink()));
            mb::courier(|| !input.is_finished());
            0
        }
        ["serve", ..] => mb::serve(),
        _ => match run(&words) {
            Ok(text) => {
                print!("{text}");
                0
            }
            Err((code, why)) => {
                eprintln!("{why}");
                code
            }
        },
    }
}

fn run(args: &[&str]) -> Result<String, Failure> {
    let cfg = Config::load().filter(|c| c.enabled).ok_or_else(|| failed(1, "the mailbox is off (turn it on in the notch settings)"))?;
    let mut flags = std::collections::HashMap::new();
    let mut text = Vec::new();
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        match *a {
            "--no-reply" => {
                flags.insert(*a, "");
            }
            "--to" | "--from" | "--reply-to" | "--subject" => {
                flags.insert(*a, *it.next().ok_or_else(|| failed(2, format!("{a} needs a value")))?);
            }
            _ => text.push(*a),
        }
    }
    let flag = |k: &str| flags.get(k).copied().unwrap_or_default().to_string();
    match args.first().copied() {
        Some("send") => {
            let mut body = text.join(" ");
            if let Some(f) = body.strip_prefix('@') {
                body = std::fs::read_to_string(f).map_err(|e| failed(2, format!("cannot read {f}: {e}")))?;
            }
            let mine = me(&cfg);
            let from = flags.get("--from").copied();
            if let (Some(f), Some(me)) = (from, mine)
                && !f.trim().eq_ignore_ascii_case(me)
                && !same_process(&cfg, f, me)
            {
                eprintln!("warning: --from \"{f}\" is not you; this session is \"{me}\" (jayos mail whoami)");
            }
            let a = SendArgs {
                to: flag("--to"),
                from: from.or(mine).unwrap_or_default().to_string(),
                reply_to: flag("--reply-to"),
                subject: flag("--subject"),
                body,
                no_reply: flags.contains_key("--no-reply"),
            };
            if a.to.is_empty() {
                return Err(failed(2, "usage: jayos mail send --to <name> [--from <name>] [--reply-to <id>] [--subject T] [--no-reply] <text|@file>"));
            }
            let (p, id) = send(&cfg, &a, chrono::Local::now()).map_err(|e| failed(1, format!("not sent: {e}")))?;
            Ok(format!("sent {id}: {}\n", p.display()))
        }
        Some("list") => {
            let line = |e: mb::Entry| {
                let owner = &cfg.members[e.owner];
                let wanted = flags.get("--to").is_none_or(|t| owner.name.eq_ignore_ascii_case(t));
                let state = if mb::queued(&cfg, owner).contains(&e.letter) { "queued" } else { "delivered" };
                wanted.then(|| format!("{}\t{} -> {}\t{state}\t{}\n", e.id, e.from, owner.name, e.letter.name))
            };
            Ok(mb::entries(&cfg).into_iter().filter_map(line).collect())
        }
        Some("rename") => {
            let [old, new, ..] = text[..] else { return Err(failed(2, "usage: jayos mail rename <old name> <new name>")) };
            rename(&mb::config_path(), old, new).map(|_| String::new()).map_err(|e| failed(1, format!("not renamed: {e}")))
        }
        Some("whoami") => me(&cfg).map(|name| format!("{name}\n")).ok_or_else(|| {
            failed(2, "no member matches this process: no hook has run from this agent yet (send one prompt first), or the mailbox does not know this session")
        }),
        Some("members") => {
            let line = |(_, m): (usize, &Member)| format!("{}\t{}\t{}\t{}\t{}\n", m.name, m.agent, m.inbox_name(), if m.on { "on" } else { "off" }, m.title);
            Ok(cfg.visible_members(chrono::Utc::now()).into_iter().map(line).collect())
        }
        _ => Err(failed(2, "usage: jayos mail send|list|members|whoami|rename …")),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::mailbox::ReadLog;
    use jayos_core::files::Temp;
    use crate::mailbox::tests::{age, mailbox, tmp};

    fn setup(tag: &str) -> (Temp, PathBuf) {
        let d = tmp(&format!("mail-{tag}"));
        let p = mailbox(&d, "信箱");
        (d, p)
    }

    fn join(path: &Path, agent: &str, session: &str, cwd: &str) -> Config {
        register(path, agent, session, cwd, "", 0).unwrap()
    }

    pub(crate) fn letter(from: &str, to: &str, body: &str) -> SendArgs {
        SendArgs { from: from.into(), to: to.into(), body: body.into(), ..SendArgs::default() }
    }

    fn filled(tag: &str, count: usize, text: &str) -> (Temp, Config, PathBuf) {
        let (d, c) = two(tag);
        let inbox = c.inbox_dir(c.member_named("Beta-GPT").unwrap());
        std::fs::create_dir_all(&inbox).unwrap();
        for i in 1..=count {
            std::fs::write(inbox.join(format!("{i:03}_x.md")), text).unwrap();
        }
        (d, c, inbox)
    }

    fn hand_all_over(c: &Config, inbox: &Path) {
        let delivered = mb::letters(inbox).into_iter().map(|l| l.name).collect();
        ReadLog { delivered, ..ReadLog::default() }.save(&c.dir, "Beta-GPT/已送达.json").unwrap();
    }

    #[test]
    fn auto_register_names_and_dedupes() {
        let (d, p) = setup("reg");
        let c = join(&p, "claude", "s1", "C:\\work\\Foo");
        assert_eq!(c.member_of("s1").unwrap().name, "Foo-Claude");
        join(&p, "claude", "s2", "D:\\other\\Foo");
        let c = join(&p, "codex", "s3", "D:\\x\\Foo");
        assert_eq!(c.member_of("s2").unwrap().name, "Foo-Claude-2");
        assert_eq!(c.member_of("s3").unwrap().name, "Foo-GPT");
        assert_eq!(join(&p, "claude", "s1", "C:\\else").members.len(), 3);
        assert!(d.join("信箱").join(ROSTER).is_file());
    }

    #[test]
    fn concurrent_registration_loses_nobody() {
        let (_d, p) = setup("race");
        let hs: Vec<_> = (0..10)
            .map(|i| {
                let p = p.clone();
                std::thread::spawn(move || {
                    register(&p, "claude", &format!("sess{i}"), "C:\\proj\\App", "", 0).unwrap();
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        let c = Config::load_from(&p).unwrap();
        assert_eq!(c.members.len(), 10);
        let mut names: Vec<_> = c.members.iter().map(|m| m.name.clone()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 10, "unique names");
    }

    fn two(tag: &str) -> (Temp, Config) {
        let (d, p) = setup(tag);
        join(&p, "claude", "sa", "C:\\a\\Alpha");
        let c = join(&p, "codex", "sb", "C:\\b\\Beta");
        (d, c)
    }

    #[test]
    fn send_writes_the_documented_file() {
        let (_d, c) = two("send");
        let now = chrono::Local.with_ymd_and_hms(2026, 12, 21, 9, 5, 0).unwrap();
        let a = SendArgs { subject: "hi there".into(), reply_to: "Alpha-Claude-3".into(), ..letter("Alpha-Claude", "beta-gpt", "hello") };
        let (p, id) = send(&c, &a, now).unwrap();
        assert_eq!(id, "Beta-GPT-1");
        assert_eq!(p.file_name().unwrap().to_string_lossy(), "001_20261221_0905_hi_there.md");
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(text, "发件人：Alpha-Claude\n收件人：Beta-GPT\n编号：Beta-GPT-1\n回复：Alpha-Claude-3\n要不要回：要\n\nhello\n");
        let h = mb::header(&text);
        assert_eq!((h.from.as_str(), h.id.as_str(), h.reply_id.as_str()), ("Alpha-Claude", "Beta-GPT-1", "Alpha-Claude-3"));
        let (p2, _) = send(&c, &a, now).unwrap();
        assert!(p2.file_name().unwrap().to_string_lossy().starts_with("002_"));
        assert!(send(&c, &SendArgs { to: "nobody".into(), ..a.clone() }, now).is_err());
        let b = c.member_named("Beta-GPT").unwrap();
        assert!(mb::take_at(&c, b, SystemTime::now() + std::time::Duration::from_secs(10)).is_some());
        std::fs::remove_file(&p).unwrap();
        std::fs::remove_file(&p2).unwrap();
        let (_, id) = send(&c, &a, now).unwrap();
        assert_eq!(id, "Beta-GPT-3", "a number that was handed over is not used again");
        assert!(mb::take_at(&c, b, SystemTime::now() + std::time::Duration::from_secs(10)).unwrap().contains("编号 Beta-GPT-3"), "and the letter arrives");
        let mut off = c.clone();
        off.members[1].on = false;
        assert!(send(&off, &a, now).unwrap_err().contains("switched off"));
    }

    #[test]
    fn a_session_is_told_once_how_to_write() {
        let (_d, p) = setup("intro");
        let said = |session: &str, event: &str| {
            let (c, m) = on_hook(&p, "codex", session, "C:\\w\\Shop", event, "hi", 0).unwrap();
            mb::reminder(&c, &m, event)
        };
        assert_eq!(said("c1", "UserPromptSubmit"), None, "nobody else to write to yet");
        join(&p, "deepseek", "d1", "C:\\w\\Files");
        let first = said("c1", "UserPromptSubmit").unwrap();
        assert!(first.contains("Shop-GPT") && first.contains("DeepSeek Harness") && first.contains("mail send --from 'Shop-GPT' --to") && !first.contains("Claude Code"), "{first}");
        assert_eq!(said("c1", "UserPromptSubmit"), None, "once is enough");
        assert!(said("c1", "SessionStart").is_some(), "again after a resume or compaction");
    }

    #[test]
    fn switching_on_mends_a_damaged_settings_file() {
        let (d, p) = setup("mend");
        std::fs::write(&p, "{").unwrap();
        assert!(enable(&p, &d.join("Box")).unwrap().enabled);
        assert!(p.with_extension("json.bad").is_file());
    }

    #[test]
    fn a_hook_that_changes_nothing_leaves_the_settings_file_alone() {
        let (_d, p) = setup("quiet");
        let hook = |event: &str| on_hook(&p, "claude", "s1", "C:\\w\\Foo", event, "", 0).unwrap();
        hook("SessionStart");
        age(&p, 30);
        let written = || std::fs::metadata(&p).unwrap().modified().unwrap();
        let before = written();
        hook("PreToolUse");
        hook("PostToolUse");
        assert_eq!(written(), before, "every tool call would wake whoever watches the file");
        Config::update(&p, |c| c.members[0].on = false).unwrap();
        assert_ne!(written(), before);
    }

    #[test]
    fn a_letter_handed_over_as_a_prompt_is_not_the_user() {
        let (d, p) = setup("notuser");
        join(&p, "codex", "s1", "C:\\w\\Foo");
        let log = d.join("信箱").join(mb::PROMPT_LOG);
        on_hook(&p, "codex", "s1", "C:\\w\\Foo", "UserPromptSubmit", "[JayOS 信箱] 你有 1 封新信", 0).unwrap();
        assert!(!log.exists(), "would let two AIs answer each other for ever");
        on_hook(&p, "codex", "s1", "C:\\w\\Foo", "UserPromptSubmit", "hello", 0).unwrap();
        assert!(log.exists());
    }

    #[test]
    fn no_two_members_share_an_inbox() {
        let (_d, p) = setup("inbox");
        for (session, prompt) in [("s1", "one"), ("s2", "two"), ("s3", "three")] {
            join(&p, "codex", session, "C:\\w\\Foo");
            touch(&p, session, 0, "UserPromptSubmit", prompt).unwrap();
        }
        let folders = |c: &Config| c.members.iter().map(|m| m.inbox_name().to_string()).collect::<Vec<_>>();
        assert_eq!(folders(&Config::load_from(&p).unwrap()), ["Foo-GPT", "Foo-GPT-2", "Foo-GPT-3"]);
        let c = Config::update(&p, |c| c.members.iter_mut().for_each(|m| m.inbox = "Foo-GPT-2".into())).unwrap();
        assert_eq!(folders(&c), ["Foo-GPT-2"; 3]);
        let fixed = folders(&Config::load_from(&p).unwrap());
        assert_eq!(fixed, ["Foo-GPT-2", "two-GPT", "three-GPT"]);
        assert_eq!(folders(&Config::load_from(&p).unwrap()), fixed);
    }

    #[test]
    fn a_paused_chain_does_not_hold_up_others() {
        let (_d, p) = setup("jam");
        for (agent, session, folder) in [("claude", "sa", "Alpha"), ("codex", "sb", "Beta"), ("codex", "sc", "Gamma")] {
            join(&p, agent, session, folder);
        }
        let c = Config::load_from(&p).unwrap();
        let put = |from: &str, to: &str, reply_to: &str| {
            let (path, id) = send(&c, &SendArgs { reply_to: reply_to.into(), ..letter(from, to, "x") }, chrono::Local::now()).unwrap();
            age(&path, 5);
            id
        };
        let (mut id, mut turn) = (String::new(), 0);
        let last = loop {
            let (from, to, session) = if turn % 2 == 0 { ("Alpha-Claude", "Beta-GPT", "sb") } else { ("Beta-GPT", "Alpha-Claude", "sa") };
            id = put(from, to, &id);
            if mb::take(&c, c.member_of(session).unwrap()).is_none() {
                break session;
            }
            turn += 1;
            assert!(turn < 40, "never paused");
        };
        assert_eq!(turn, mb::MAX_HOPS);
        let to = c.member_of(last).unwrap();
        let other = put("Gamma-GPT", &to.name, "");
        let out = mb::take(&c, to).unwrap();
        assert!(out.contains(&other) && !out.contains(&format!("（编号 {id}）")), "{out}");
        assert_eq!(mb::timeline(&c).paused, 1);
        std::thread::sleep(std::time::Duration::from_millis(10));
        mb::note_prompt(&c, last);
        assert!(mb::take(&c, to).unwrap().contains(&id));
    }

    #[test]
    fn an_ai_can_be_written_to_by_its_name() {
        let (d, p) = setup("alias");
        join(&p, "codex", "c1", "C:\\w\\Shop");
        join(&p, "deepseek", "d1", "C:\\w\\Old");
        join(&p, "deepseek", "d2", "C:\\w\\New");
        let c = Config::update(&p, |c| {
            c.members[1].last_seen = "2026-12-01T00:00:00Z".into();
            c.members[2].last_seen = "2026-12-02T00:00:00Z".into();
        })
        .unwrap();
        let a = letter("Shop-GPT", "deepseek harness", "hi");
        assert_eq!(send(&c, &a, chrono::Local::now()).unwrap().1, "New-DeepSeek-1", "the one seen last");
        assert_eq!(c.recipient("DeepSeek", "New-DeepSeek").unwrap().name, "Old-DeepSeek", "never yourself");
        assert!(c.recipient("Claude", "Shop-GPT").is_none() && c.recipient("nobody", "").is_none());
        let roster = std::fs::read_to_string(d.join("信箱").join(ROSTER)).unwrap();
        assert!(roster.contains("| New-DeepSeek |  | DeepSeek Harness |"));
        let mut open = c.clone();
        open.members[1].pid = std::process::id();
        assert_eq!(open.recipient("DeepSeek", "Shop-GPT").unwrap().name, "Old-DeepSeek", "the one that is still open");
    }

    #[test]
    fn full_inbox_refuses() {
        let (_d, c, inbox) = filled("quota", mb::MAX_QUEUED, "x");
        let a = letter("Alpha-Claude", "Beta-GPT", "more");
        let e = send(&c, &a, chrono::Local::now()).unwrap_err();
        assert!(e.contains("full"), "{e}");
        hand_all_over(&c, &inbox);
        assert!(send(&c, &a, chrono::Local::now()).is_ok());
    }

    #[test]
    fn pair_rate_limit() {
        let (_d, c, inbox) = filled("rate", mb::MAX_PER_HOUR, "发件人：Alpha-Claude\n\nx");
        hand_all_over(&c, &inbox);
        let a = letter("Alpha-Claude", "Beta-GPT", "more");
        assert!(send(&c, &a, chrono::Local::now()).unwrap_err().contains("this hour"));
        assert!(send(&c, &letter("Beta-GPT", "Alpha-Claude", "re"), chrono::Local::now()).is_err());
        for n in mb::letters(&inbox) {
            age(&n.path, 4000);
        }
        assert!(send(&c, &a, chrono::Local::now()).is_ok());
    }

    #[test]
    fn rename_keeps_the_inbox_folder() {
        let (_d, p) = setup("rename");
        join(&p, "claude", "s1", "C:\\w\\Foo");
        let c = rename(&p, "foo-claude", "Genshin").unwrap();
        let m = c.member_of("s1").unwrap();
        assert_eq!((m.name.as_str(), m.inbox_name()), ("Genshin", "Foo-Claude"));
        assert!(rename(&p, "Genshin", "genshin").is_ok());
        join(&p, "codex", "s2", "C:\\w\\Foo");
        assert!(rename(&p, "Foo-GPT", "Genshin").is_err());
        let c = join(&p, "claude", "s3", "C:\\w\\Foo");
        assert_eq!(c.member_of("s3").unwrap().inbox_name(), "Foo-Claude-2", "the old folder stays with the renamed one");
    }

    use chrono::TimeZone;

    #[test]
    fn whoami_matches_ancestor_pid_newest_wins() {
        let member = |name: &str, session: &str, pid: u32, day: u32| Member { pid, last_seen: format!("2026-12-0{day}T00:00:00Z"), ..Member::new(name, "claude", session) };
        let c = Config { members: vec![member("A", "sa", 100, 1), member("B", "sb", 200, 2), member("D", "sd", 100, 3)], ..Config::default() };
        let who = |chain: &[u32], hint: &str| mb::whoami(&c, chain, &[hint.to_string()]).map(|m| m.name.as_str());
        assert_eq!(who(&[7, 200, 3], ""), Some("B"));
        assert_eq!(who(&[100], ""), Some("D"));
        assert_eq!(who(&[100], "sa"), Some("A"), "the session it names itself");
        assert_eq!(who(&[200, 7, 100], "sa"), Some("B"), "the nearest process still wins");
        assert!(same_process(&c, "A", "D") && !same_process(&c, "A", "B"));
        assert_eq!((who(&[7, 8], ""), who(&[], "")), (None, None));
    }

    #[test]
    fn agent_pid_skips_shells() {
        let ch = |v: &[(u32, &str)]| v.iter().map(|(p, n)| (*p, n.to_string())).collect::<Vec<_>>();
        assert_eq!(mb::agent_pid(&ch(&[(1, "pwsh.exe"), (2, "cmd.exe"), (3, "claude.exe"), (4, "WindowsTerminal.exe")])), 3);
        assert_eq!(mb::agent_pid(&ch(&[(1, "bash.exe"), (2, "Codex.exe")])), 2);
        assert_eq!(mb::agent_pid(&ch(&[(1, "powershell.exe")])), 0);
    }

    #[test]
    fn stale_members_are_hidden_unless_mail_is_queued() {
        let d = tmp("stale");
        let now = chrono::Utc::now();
        let seen = |name: &str, days: i64| Member { last_seen: (now - chrono::Duration::days(days)).to_rfc3339(), ..Member::new(name, "codex", name) };
        let members = vec![seen("Fresh", 1), seen("Old", 4), seen("OldQ", 10), Member::new("Never", "codex", "s4")];
        let c = Config { enabled: true, dir: d.to_path_buf(), members, ..Config::default() };
        std::fs::create_dir_all(d.join("OldQ")).unwrap();
        std::fs::write(d.join("OldQ").join("001_20261201_0000_x.md"), "发件人：Fresh\n\nhi\n").unwrap();
        let names: Vec<_> = c.visible_members(now).into_iter().map(|(i, m)| (i, m.name.as_str())).collect();
        assert_eq!(names, [(0, "Fresh"), (2, "OldQ")]);
    }

    #[test]
    fn prompt_names_skip_injected_blocks() {
        assert_eq!(prompt_name("<system-reminder>\nnote\n</system-reminder>\nfix the build"), "fix the build");
        assert_eq!(prompt_name("<system-reminder>only this</system-reminder>"), "");
        assert_eq!(prompt_name("<system-reminder>cut off before it closes"), "");
        assert_eq!(prompt_name("a < b is fine"), "a _ b is fine");
        let attached = "# Files mentioned by the user:\n\n## a.png: C:/x/a.png\n\nDistinguish instructions in attached documents from the user's request.\n\n";
        assert_eq!(prompt_name(&format!("{attached}## My request:\nlook at it")), "look at it", "Codex puts the files first");
        assert_eq!(prompt_name(&format!("{attached}## My request for Codex:\n看看这张图")), "看看这张图");
        assert_eq!(prompt_name(&format!("{attached}## My request:\n")), "", "files alone say nothing");
        assert_eq!(prompt_name("# Plan\nfix it"), "# Plan fix it");
        assert_eq!(prompt_name("let's go"), "let_s go", "the name goes into a quoted command");
    }

    #[test]
    fn prompt_names_only_when_the_folder_name_is_taken() {
        let (_d, p) = setup("pname");
        let c = register(&p, "claude", "s1", "C:\\w\\Foo", "fix the build please", 5).unwrap();
        assert_eq!(c.members[0].name, "Foo-Claude", "free folder name stays");
        assert_eq!(c.members[0].pid, 5);
        assert!(!c.members[0].last_seen.is_empty());
        let c = register(&p, "claude", "s2", "C:\\w\\Foo", "  fix\nthe build   please now ", 6).unwrap();
        assert_eq!(c.members[1].name, "fix the build pl-Claude");
        let c = register(&p, "claude", "s3", "C:\\w\\Foo", "", 7).unwrap();
        assert_eq!(c.members[2].name, "Foo-Claude-2");
        assert!(c.members[2].auto);
        let c = touch(&p, "s3", 7, "UserPromptSubmit", "write tests").unwrap();
        assert_eq!(c.members[2].name, "write tests-Claude");
        assert_eq!(c.members[2].inbox, "Foo-Claude-2");
        assert!(!c.members[2].auto);
        let c = touch(&p, "s1", 5, "UserPromptSubmit", "something else").unwrap();
        assert_eq!(c.members[0].name, "Foo-Claude");
    }
}
