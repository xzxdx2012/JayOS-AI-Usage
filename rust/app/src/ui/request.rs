use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use jayos_core::model::{AgentKind, HookAnswer, HookRequestKind, ProviderId};
use jayos_hooks::mailbox::{Member, title_of};
use jayos_hooks::protocol::{AllowKind, AllowOption, NoticeKind, Origin, Reply, RequestExtra, Scope};

use super::draw::{Block, Button, ButtonKind, RequestUi};
use crate::desk;
use crate::effects;
use crate::i18n::{t, tf};
use crate::state::{Action, PendingRequest};

#[derive(Clone, Debug, PartialEq)]
pub enum Press {
    Reply(Reply),
    Dismiss,
    Reveal,
    Toggle { question: String, label: String },
    Submit,
    Copy,
    AutoAsk,
    AutoBack,
    AutoOn,
}

pub const AUTO_TITLE: &str = "Allow every AI request by itself?";
pub const AUTO_TEXT: &str = "Once this is on, the AI no longer asks you before it runs commands, changes or deletes files, or goes online. Whatever comes of it is your own responsibility. You can turn it off in the settings at any time.";

pub struct RequestCard {
    pub id: u64,
    pub ui: RequestUi,
    pub presses: Vec<Press>,
    pub close_at: Option<Instant>,
    pub urgent: bool,
    pub waits: bool,
    pub key: String,
    pub picks: BTreeMap<String, Vec<String>>,
    pub questions: Vec<(String, bool)>,
    copy: String,
    asked: Option<(RequestUi, Vec<Press>)>,
}

fn text(s: impl Into<String>, size: f32, color: u32) -> Block {
    Block::Text { text: s.into(), size, color, bold: false, max_h: ALL, mono: false }
}

fn strong(s: String, size: f32, color: u32, max_h: f32) -> Block {
    Block::Text { text: s, size, color, bold: true, max_h, mono: false }
}

fn title(s: String) -> Block {
    strong(s, 15.0, 0xF5F5F7, ALL)
}

pub fn title_text(title: &str) -> String {
    match title.strip_prefix("Use ") {
        Some(name) if !matches!(title, "Use your screen" | "Use a folder") => tf("Use {0}", &[&name]),
        _ => t(title),
    }
}

pub fn localize_detail(detail: &str) -> String {
    let every = format!("   ({})", t("every occurrence"));
    let mut lines: Vec<String> = detail
        .split('\n')
        .map(|l| {
            let l = l.replace("   (every occurrence)", &every);
            match l.strip_prefix("@@ change ") {
                Some(rest) => format!("@@ {} {rest}", t("change")),
                None => l,
            }
        })
        .collect();
    if let Some(last) = lines.last_mut()
        && let Some(n) = last.strip_prefix("[… ").and_then(|r| r.strip_suffix(" more characters not shown]"))
        && n.chars().all(|c| c.is_ascii_digit())
    {
        *last = format!("[… {}]", tf("Not shown: {0} more characters", &[&n]));
    }
    lines.join("\n")
}

pub fn localize_grant(line: &str) -> String {
    const KEYS: [&str; 6] =
        ["Rule ({0}): {1}", "Replace rules ({0}): {1}", "Remove rule ({0}): {1}", "Permission mode: {0}", "Remove folder access: {0}", "Folder access: {0}"];
    for key in KEYS {
        let (prefix, after) = key.split_once("{0}").unwrap_or((key, ""));
        let Some(rest) = line.strip_prefix(prefix) else { continue };
        if after.is_empty() {
            return tf(key, &[&rest]);
        }
        if let Some((behavior, what)) = rest.split_once("): ") {
            return tf(key, &[&behavior, &what]);
        }
    }
    line.to_string()
}

fn agent_names(r: &PendingRequest) -> (ProviderId, &str, &str) {
    match r.request.agent {
        _ if r.extra.origin == Some(Origin::DeepSeek) => (ProviderId::DeepSeek, "DeepSeek", "DeepSeek"),
        AgentKind::Claude => (ProviderId::Claude, "Claude", "Claude Code"),
        AgentKind::Codex => (ProviderId::Codex, "Codex", "Codex"),
        AgentKind::Antigravity => (ProviderId::Antigravity, "Antigravity", "Antigravity"),
        AgentKind::DeepSeek => (ProviderId::DeepSeek, "DeepSeek", "DeepSeek Harness"),
        AgentKind::Other => {
            let name = if r.extra.tool_name.is_empty() { "AI" } else { &r.extra.tool_name };
            (ProviderId::Claude, name, name)
        }
    }
}

pub fn allow_option_text(o: &AllowOption) -> String {
    let main = match o.kind {
        AllowKind::Rule => tf("Always allow {0}", &[&format!("`{}`", o.what)]),
        AllowKind::Folder => tf("Allow access to {0}", &[&o.what]),
        AllowKind::Mode => match o.what.as_str() {
            "auto" => t("Allow and switch to auto mode"),
            "acceptEdits" => t("Allow and accept edits from now on"),
            "bypassPermissions" => t("Allow and bypass permissions"),
            "dontAsk" => t("Allow and stop asking"),
            "plan" => t("Allow and switch to plan mode"),
            "default" | "manual" => t("Allow and switch to default mode"),
            m => tf("Allow and switch to {0} mode", &[&m]),
        },
    };
    let scope = match o.scope {
        Scope::Session => "this session",
        Scope::Project => "this project",
        Scope::ProjectShared => "this project, shared",
        Scope::User => "all projects",
    };
    tf("{0} ({1})", &[&main, &t(scope)])
}

const ALL: f32 = 100_000.0;

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    buttons: Vec<Button>,
    presses: Vec<Press>,
    scrolls: usize,
    close_secs: Option<u64>,
    questions: Vec<(String, bool)>,
    copy: String,
}

impl Builder {
    fn add(&mut self, b: Block) {
        self.blocks.push(b);
    }
    fn gap(&mut self, h: f32) {
        self.add(Block::Gap(h));
    }
    fn scroll_id(&mut self) -> usize {
        self.scrolls += 1;
        self.scrolls - 1
    }
    fn scroll(&mut self, blocks: Vec<Block>, max_h: f32) {
        let scroll = self.scroll_id();
        self.add(Block::Scroll { blocks, max_h, scroll });
    }
    fn push(&mut self, b: Button, p: Press) -> usize {
        self.buttons.push(b);
        self.presses.push(p);
        self.buttons.len() - 1
    }
    fn button(&mut self, text: String, kind: ButtonKind, p: Press) -> usize {
        self.push(Button { text, sub: String::new(), kind, selected: false }, p)
    }
    fn option(&mut self, text: String, sub: String, p: Press) -> usize {
        self.push(Button { text, sub, kind: ButtonKind::Option, selected: false }, p)
    }

    fn questions(&mut self, x: &RequestExtra, in_tool: String) {
        let several = x.questions.len() > 1 || x.questions.iter().any(|q| q.multi_select);
        let mut inner = Vec::new();
        for q in &x.questions {
            let label = if q.header.is_empty() { String::new() } else { format!("{} · ", q.header) };
            let pick = t(if q.multi_select { "Pick any" } else { "Pick one" });
            inner.extend([
                text(format!("{label}{pick}"), 11.0, 0x8E8E93),
                Block::Gap(2.0),
                strong(q.question.clone(), 14.0, 0xF5F5F7, ALL),
                Block::Gap(8.0),
            ]);
            let ids = q
                .options
                .iter()
                .map(|o| {
                    let press = if several {
                        Press::Toggle { question: q.question.clone(), label: o.label.clone() }
                    } else {
                        Press::Reply(Reply::Questions(BTreeMap::from([(q.question.clone(), o.label.clone())])))
                    };
                    self.option(o.label.clone(), o.description.clone(), press)
                })
                .collect();
            inner.push(Block::Options(ids));
            self.questions.push((q.question.clone(), q.multi_select));
        }
        self.scroll(inner, 380.0);
        let mut row = Vec::new();
        if several {
            row.push(self.button(t("Submit"), ButtonKind::Primary, Press::Submit));
        }
        row.push(self.button(in_tool, ButtonKind::Link, Press::Reveal));
        self.gap(4.0);
        self.add(Block::Buttons(row));
    }

    fn permission(&mut self, x: &RequestExtra, tool: &str, detail: &str, in_tool: String) {
        self.add(title(if x.title.is_empty() { tool.to_string() } else { title_text(&x.title) }));
        let command = x.title == "Run a command";
        if !x.note.is_empty() {
            self.gap(6.0);
            self.scroll(vec![text(&x.note, 14.0, 0xE5E5EA)], 100.0);
        }
        let effects = if command { effects::of(detail) } else { Vec::new() };
        if !effects.is_empty() {
            let color = if effects.iter().any(|e| e.1) { 0xFF9F0A } else { 0xA1A1A6 };
            let list = effects.iter().map(|e| t(e.0)).collect::<Vec<_>>().join(" · ");
            self.gap(6.0);
            self.add(strong(tf("It may: {0}", &[&list]), 13.0, color, ALL));
        } else if command && x.note.is_empty() {
            self.gap(6.0);
            self.add(text(t("It did not say what this is for"), 13.0, 0xA1A1A6));
        }
        if !detail.is_empty() {
            let diff = matches!(x.title.as_str(), "Edit a file" | "Edit files");
            let scroll = self.scroll_id();
            self.add(Block::Detail { text: localize_detail(detail), mono: x.mono, diff, max_h: if command { 84.0 } else { 150.0 }, scroll });
        } else {
            self.gap(10.0);
        }
        let elsewhere = x.in_app || x.truncated;
        let scoped = !elsewhere && !x.allow_options.is_empty();
        if scoped {
            let ids = x
                .allow_options
                .iter()
                .enumerate()
                .map(|(i, o)| self.option(allow_option_text(o), String::new(), Press::Reply(Reply::AllowWith(i as u32))))
                .collect();
            self.scroll(vec![Block::Options(ids)], 200.0);
            self.gap(6.0);
        } else if !elsewhere && !x.grants.is_empty() {
            let grants = x.grants.iter().map(|g| localize_grant(g)).collect::<Vec<_>>().join("\n");
            let list = Block::Text { text: grants, size: 11.5, color: 0xD1D1D6, bold: false, max_h: ALL, mono: true };
            self.scroll(vec![text(t("Always allow also grants:"), 11.0, 0x8E8E93), list], 90.0);
            self.gap(8.0);
        }
        let mut row = Vec::new();
        let answer = |a| Press::Reply(Reply::Answer(a));
        let deny = answer(HookAnswer::Deny { message: None });
        if elsewhere {
            row.push(self.button(t("Confirm in its window"), ButtonKind::Primary, Press::Reveal));
            row.push(self.button(t("Deny"), ButtonKind::Danger, deny));
        } else {
            row.push(self.button(t("Allow"), ButtonKind::Primary, answer(HookAnswer::Allow)));
            if !scoped && !x.grants.is_empty() {
                row.push(self.button(t("Always allow"), ButtonKind::Link, answer(HookAnswer::AllowAlways)));
            }
            row.push(self.button(t("Deny"), ButtonKind::Danger, deny));
            row.push(self.button(t("Auto-allow"), ButtonKind::Link, Press::AutoAsk));
            row.push(self.button(in_tool, ButtonKind::Link, Press::Reveal));
        }
        self.add(Block::Buttons(row));
    }

    fn auto_allow(&mut self) {
        self.add(title(t(AUTO_TITLE)));
        self.gap(8.0);
        self.add(text(t(AUTO_TEXT), 13.0, 0xE5E5EA));
        self.gap(14.0);
        let row = vec![self.button(t("Confirm"), ButtonKind::Danger, Press::AutoOn), self.button(t("Cancel"), ButtonKind::Neutral, Press::AutoBack)];
        self.add(Block::Buttons(row));
    }

    fn notice(&mut self, x: &RequestExtra, who: &str, message: &str) -> bool {
        let message = if x.origin.is_some() { t(message) } else { message.to_string() };
        let kind = x.notice_kind.unwrap_or(NoticeKind::Done);
        let (line, color, mark, secs) = match kind {
            NoticeKind::Done => ("{0} finished", 0x30D158, "✓", 8),
            NoticeKind::Ask => ("{0} is asking you something", 0xFF9F0A, "?", 20),
            NoticeKind::Permission => ("{0} needs your permission", 0xFF9F0A, "!", 20),
            NoticeKind::Idle => ("{0} is waiting for you", 0x0A84FF, "…", 12),
            NoticeKind::Input => ("{0} needs your input", 0xFF9F0A, "!", 20),
            NoticeKind::Failed => ("{0} stopped with an error", 0xFF453A, "!", 20),
        };
        self.add(Block::Mark { mark: mark.into(), color, title: tf(line, &[&who]) });
        let shown = if matches!(kind, NoticeKind::Done | NoticeKind::Ask | NoticeKind::Failed) { desk::excerpt(&message, desk::EXCERPT_MAX) } else { message.trim().to_string() };
        if !shown.is_empty() {
            self.gap(8.0);
            self.scroll(vec![text(shown, 12.5, 0xD1D1D6)], 140.0);
            self.gap(4.0);
        }
        self.gap(8.0);
        let go = if kind == NoticeKind::Done { "Show me" } else { "Open its window" };
        let mut row = vec![self.button(t(go), ButtonKind::Primary, Press::Reveal)];
        if kind == NoticeKind::Done && !message.trim().is_empty() {
            self.copy = message.clone();
            row.push(self.button(t("Copy"), ButtonKind::Link, Press::Copy));
        }
        row.push(self.button(t("OK"), ButtonKind::Neutral, Press::Dismiss));
        self.add(Block::Buttons(row));
        self.close_secs = Some(secs);
        !matches!(kind, NoticeKind::Done | NoticeKind::Idle)
    }
}

impl RequestCard {
    pub fn build(r: &PendingRequest, queued: usize) -> Self {
        let (agent, who, app) = agent_names(r);
        let folder = || std::path::Path::new(&r.request.cwd).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        let session = title_of(&Member::new("", r.request.agent.key(), &r.request.session), &r.extra.transcript).unwrap_or_else(folder);
        let head = if session.is_empty() { app.to_string() } else { format!("{app} · {session}") };
        let badge = if queued > 0 { format!("+{queued}") } else { String::new() };
        let x = &r.extra;
        let in_tool = if r.request.agent == AgentKind::DeepSeek { t("In DeepSeek Harness") } else { t("Open its window") };
        let mut b = Builder::default();
        let mut urgent = true;
        match &r.request.kind {
            _ if !x.questions.is_empty() && r.waits => b.questions(x, in_tool),
            HookRequestKind::Permission { tool, detail, .. } if r.waits => b.permission(x, tool, detail, in_tool),
            _ if !x.questions.is_empty() => urgent = b.notice(x, who, &x.questions.iter().map(|q| q.question.as_str()).collect::<Vec<_>>().join("\n")),
            HookRequestKind::Stop { last_message: message }
            | HookRequestKind::Notice { message }
            | HookRequestKind::Permission { detail: message, .. }
            | HookRequestKind::Activity { text: message, .. } => urgent = b.notice(x, who, message),
        }
        Self {
            id: r.id,
            ui: RequestUi { agent, head, badge, blocks: b.blocks, buttons: b.buttons, scroll: vec![0.0; b.scrolls] },
            presses: b.presses,
            close_at: b.close_secs.map(|s| Instant::now() + Duration::from_secs(s)),
            urgent,
            waits: r.waits,
            key: desk::session_key(r),
            picks: BTreeMap::new(),
            questions: b.questions,
            copy: b.copy,
            asked: None,
        }
    }

    pub fn press(&mut self, index: usize) -> Option<Action> {
        let p = self.presses.get(index)?.clone();
        match p {
            Press::Reply(reply) => Some(Action::Answer { id: self.id, reply }),
            Press::Dismiss => Some(Action::Dismiss { id: self.id }),
            Press::Reveal => Some(Action::Reveal { id: self.id }),
            Press::AutoAsk => {
                let mut b = Builder::default();
                b.auto_allow();
                let ui = RequestUi { blocks: b.blocks, buttons: b.buttons, scroll: Vec::new(), ..self.ui.clone() };
                self.asked = Some((std::mem::replace(&mut self.ui, ui), std::mem::replace(&mut self.presses, b.presses)));
                None
            }
            Press::AutoBack => {
                (self.ui, self.presses) = self.asked.take()?;
                None
            }
            Press::AutoOn => None,
            Press::Copy => {
                self.ui.buttons[index].text = t("Copied");
                self.close_at = Some(Instant::now() + desk::COPY_CLOSE);
                Some(Action::CopyText(self.copy.clone()))
            }
            Press::Toggle { question, label } => {
                let multi = self.questions.iter().find(|(q, _)| *q == question).map(|q| q.1).unwrap_or(false);
                let picked = self.picks.entry(question.clone()).or_default();
                if multi {
                    if let Some(i) = picked.iter().position(|l| *l == label) {
                        picked.remove(i);
                    } else {
                        picked.push(label.clone());
                    }
                } else {
                    *picked = vec![label.clone()];
                }
                let picked = picked.clone();
                for (b, pr) in self.ui.buttons.iter_mut().zip(&self.presses) {
                    if let Press::Toggle { question: q, label: l } = pr
                        && *q == question
                    {
                        b.selected = picked.contains(l);
                    }
                }
                None
            }
            Press::Submit => {
                let mut answers = BTreeMap::new();
                for (q, _) in &self.questions {
                    let picked = self.picks.get(q).filter(|v| !v.is_empty())?;
                    answers.insert(q.clone(), picked.join(", "));
                }
                Some(Action::Answer { id: self.id, reply: Reply::Questions(answers) })
            }
        }
    }

    pub fn is_terminal(&self, index: usize) -> bool {
        self.waits && self.presses.get(index) == Some(&Press::Reveal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, set_test_lang};
    use jayos_core::model::HookRequest;
    use jayos_hooks::protocol::{Question, QuestionOption};

    fn pending(kind: HookRequestKind, extra: RequestExtra, waits: bool) -> PendingRequest {
        PendingRequest {
            id: 7,
            request: HookRequest { id: "a".repeat(32), agent: AgentKind::Claude, session: "s".into(), cwd: r"C:\work\demo".into(), kind },
            extra,
            waits,
            received: std::time::Instant::now(),
        }
    }

    fn card(kind: HookRequestKind, extra: RequestExtra, waits: bool) -> RequestCard {
        RequestCard::build(&pending(kind, extra, waits), 0)
    }

    fn permission(tool: &str, detail: &str) -> HookRequestKind {
        HookRequestKind::Permission { tool: tool.into(), detail: detail.into(), can_always_allow: true }
    }

    fn stop(last_message: &str) -> HookRequestKind {
        HookRequestKind::Stop { last_message: last_message.into() }
    }

    fn notice(message: &str) -> HookRequestKind {
        HookRequestKind::Notice { message: message.into() }
    }

    fn of_kind(kind: NoticeKind) -> RequestExtra {
        RequestExtra { notice_kind: Some(kind), ..Default::default() }
    }

    fn titled(title: &str) -> RequestExtra {
        RequestExtra { title: title.into(), ..Default::default() }
    }

    fn asks(questions: &[(&str, bool)]) -> RequestCard {
        let option = |label: &str| QuestionOption { label: label.into(), description: String::new() };
        let one = |(q, multi_select): &(&str, bool)| Question {
            question: q.to_string(),
            header: String::new(),
            options: vec![option("A"), option("B")],
            multi_select: *multi_select,
        };
        let questions = questions.iter().map(one).collect();
        card(permission("AskUserQuestion", ""), RequestExtra { questions, ..Default::default() }, true)
    }

    fn answers(a: Option<Action>) -> Vec<(String, String)> {
        match a {
            Some(Action::Answer { reply: Reply::Questions(m), .. }) => m.into_iter().collect(),
            _ => panic!("expected an answer"),
        }
    }

    fn secs_left(c: &RequestCard) -> Option<u64> {
        c.close_at.map(|t| t.saturating_duration_since(Instant::now()).as_secs_f32().round() as u64)
    }

    fn labels(c: &RequestCard) -> Vec<String> {
        c.ui.buttons.iter().map(|b| b.text.clone()).collect()
    }

    #[test]
    fn wording_follows_the_language() {
        set_test_lang(Some(Lang::Zh));
        let c = card(permission("Bash", "ls"), RequestExtra { grants: vec!["Bash(ls:*)".into()], ..titled("Edit a file") }, true);
        assert_eq!(labels(&c), ["允许", "总是允许", "拒绝", "自动允许", "去 AI 窗口"]);
        assert_eq!(c.ui.blocks[0], title("修改文件".into()));
        assert_eq!(title_text("Use github · create_issue"), "使用 github · create_issue");
        assert_eq!(title_text("Use your screen"), "使用你的屏幕");
        assert_eq!(title_text("Use a folder"), "使用文件夹");

        let c = card(notice("Claude needs your permission to use Bash"), of_kind(NoticeKind::Permission), false);
        assert_eq!(labels(&c), ["去 AI 窗口", "知道了"]);

        assert_eq!(localize_detail("a.rs   (every occurrence)\n\n@@ change 2\n- x\n+ y\n\n[… 120 more characters not shown]"), "a.rs   (全部替换)\n\n@@ 修改 2\n- x\n+ y\n\n[… 还有 120 个字符未显示]");
        assert_eq!(localize_grant("Rule (allow): Bash(npm test)  · localSettings"), "规则（allow）：Bash(npm test)  · localSettings");
        assert_eq!(localize_grant("Remove folder access: C:\\x"), "取消文件夹访问：C:\\x");
        assert_eq!(localize_grant("something else"), "something else");

        set_test_lang(Some(Lang::Fr));
        let c = card(permission("Bash", "ls"), titled("Run a command"), true);
        assert_eq!(labels(&c), ["Autoriser", "Refuser", "Tout autoriser", "Ouvrir sa fenêtre"]);
        set_test_lang(Some(Lang::En));
        let c = card(stop("Done."), RequestExtra::default(), false);
        assert_eq!(labels(&c), ["Show me", "Copy", "OK"]);
        assert_eq!(localize_detail("[… 5 more characters not shown]"), "[… Not shown: 5 more characters]");
        set_test_lang(None);
    }

    #[test]
    fn permission_buttons_follow_grants_and_truncation() {
        let run = |grant: &str| RequestExtra { grants: vec![grant.into()], ..titled("Run a command") };
        let mut c = card(permission("Bash", "ls"), run("Bash(ls:*)"), true);
        assert_eq!(c.presses.len(), 5);
        assert_eq!(c.ui.head, "Claude Code · demo");
        assert!(matches!(c.press(0), Some(Action::Answer { id: 7, reply: Reply::Answer(HookAnswer::Allow) })));
        assert!(matches!(c.press(4), Some(Action::Reveal { id: 7 })));
        assert!(c.is_terminal(4) && !c.is_terminal(0));

        let c = RequestCard::build(&pending(permission("Bash", "ls"), RequestExtra { truncated: true, ..run("x") }, true), 2);
        assert_eq!(c.presses, [Press::Reveal, Press::Reply(Reply::Answer(HookAnswer::Deny { message: None }))], "cut short: read it where all of it shows");
        assert_eq!(c.ui.badge, "+2");

        let extra = RequestExtra { in_app: true, grants: vec!["x".into()], ..Default::default() };
        let c = card(permission("mcp__claude-artifacts__delete_artifact", "x"), extra, true);
        assert_eq!(c.presses, [Press::Reveal, Press::Reply(Reply::Answer(HookAnswer::Deny { message: None }))]);
    }

    #[test]
    fn scoped_allow_buttons() {
        set_test_lang(Some(Lang::En));
        let opt = |kind, what: &str, scope| AllowOption { kind, what: what.into(), scope };
        let extra = RequestExtra {
            grants: vec!["Rule (allow): Bash(echo OK *)  · localSettings".into()],
            allow_options: vec![
                opt(AllowKind::Rule, "echo OK *", Scope::Project),
                opt(AllowKind::Folder, r"D:\data", Scope::Session),
                opt(AllowKind::Mode, "auto", Scope::Session),
                opt(AllowKind::Rule, "WebFetch", Scope::User),
            ],
            ..titled("Run a command")
        };
        let mut c = card(permission("Bash", "echo OK"), extra.clone(), true);
        assert_eq!(
            labels(&c),
            [
                "Always allow `echo OK *` (this project)",
                r"Allow access to D:\data (this session)",
                "Allow and switch to auto mode (this session)",
                "Always allow `WebFetch` (all projects)",
                "Allow",
                "Deny",
                "Auto-allow",
                "Open its window"
            ]
        );
        assert!(!labels(&c).contains(&"Always allow".to_string()), "replaced by the scoped buttons");
        assert!(matches!(c.press(1), Some(Action::Answer { reply: Reply::AllowWith(1), .. })));
        assert!(matches!(c.press(4), Some(Action::Answer { reply: Reply::Answer(HookAnswer::Allow), .. })));

        set_test_lang(Some(Lang::Zh));
        let c = card(permission("Bash", "echo OK"), extra.clone(), true);
        assert_eq!(labels(&c)[0], "总是允许 `echo OK *`（此项目）");
        assert_eq!(labels(&c)[2], "允许并切换到自动模式（本次会话）");
        set_test_lang(None);

        let c = card(permission("Bash", "echo OK"), RequestExtra { truncated: true, ..extra }, true);
        assert_eq!(c.presses.len(), 2);
    }

    #[test]
    fn other_tools_show_their_own_name() {
        let mut r = pending(notice("m"), RequestExtra { tool_name: "Qoder".into(), ..of_kind(NoticeKind::Idle) }, false);
        r.request.agent = AgentKind::Other;
        let c = RequestCard::build(&r, 0);
        assert_eq!(c.ui.head, "Qoder · demo");
        r.request.agent = AgentKind::DeepSeek;
        assert_eq!(RequestCard::build(&r, 0).ui.agent, ProviderId::DeepSeek);
        set_test_lang(Some(Lang::En));
        let mut p = pending(permission("bash", "ls"), RequestExtra::default(), true);
        p.request.agent = AgentKind::DeepSeek;
        assert_eq!(labels(&RequestCard::build(&p, 0)), ["Allow", "Deny", "Auto-allow", "In DeepSeek Harness"]);
        set_test_lang(None);
    }

    #[test]
    fn detail_scrolls_and_edits_are_diffs() {
        let c = card(permission("Edit", "a.rs\n\n- x\n+ y"), RequestExtra { note: "why".into(), mono: true, ..titled("Edit a file") }, true);
        assert!(matches!(&c.ui.blocks[2], Block::Scroll { scroll: 0, .. }), "the reason comes first");
        assert!(matches!(&c.ui.blocks[3], Block::Detail { diff: true, mono: true, scroll: 1, .. }));
        assert_eq!(c.ui.scroll, vec![0.0, 0.0]);
    }

    #[test]
    fn auto_allow_is_declared_first_and_can_be_left() {
        set_test_lang(Some(Lang::Zh));
        let mut c = card(permission("Bash", "ls"), titled("Run a command"), true);
        let before = c.ui.clone();
        assert!(c.press(2).is_none(), "no answer yet");
        assert_eq!(labels(&c), ["确定", "取消"]);
        assert_eq!(c.presses, [Press::AutoOn, Press::AutoBack]);
        assert!(matches!(&c.ui.blocks[2], Block::Text { text, .. } if text.contains("后果由你自己承担")));
        assert!(c.press(1).is_none());
        assert_eq!(c.ui, before);
        assert!(matches!(c.press(0), Some(Action::Answer { reply: Reply::Answer(HookAnswer::Allow), .. })));
        for extra in [RequestExtra { in_app: true, ..Default::default() }, RequestExtra { truncated: true, ..Default::default() }] {
            assert!(!card(permission("Bash", "ls"), extra, true).presses.contains(&Press::AutoAsk));
        }
        set_test_lang(None);
    }

    #[test]
    fn a_command_is_explained_before_it_is_shown() {
        set_test_lang(Some(Lang::Zh));
        let lines = |command: &str, note: &str| {
            let c = card(permission("Bash", command), RequestExtra { note: note.into(), ..titled("Run a command") }, true);
            let said = c.ui.blocks.iter().filter_map(|b| match b {
                Block::Text { text, .. } | Block::Detail { text, .. } => Some(text.clone()),
                Block::Scroll { blocks, .. } => blocks.iter().find_map(|b| if let Block::Text { text, .. } = b { Some(text.clone()) } else { None }),
                _ => None,
            });
            said.collect::<Vec<_>>()
        };
        assert_eq!(lines("rm -rf build", "清掉旧的编译结果"), ["运行命令", "清掉旧的编译结果", "可能会：删除文件", "rm -rf build"]);
        assert_eq!(lines("git status", "看一下改动"), ["运行命令", "看一下改动", "git status"], "nothing is claimed about it");
        assert_eq!(lines("python x.py", ""), ["运行命令", "AI 没有说明用途", "python x.py"]);
        set_test_lang(None);
    }

    #[test]
    fn single_question_answers_on_first_click() {
        let mut c = asks(&[("Which?", false)]);
        assert!(matches!(&c.ui.blocks[0], Block::Scroll { max_h: 380.0, .. }));
        assert_eq!(answers(c.press(1)), [("Which?".to_string(), "B".to_string())]);
    }

    #[test]
    fn submit_needs_every_question() {
        let mut c = asks(&[("One?", false), ("Many?", true)]);
        assert!(c.press(0).is_none());
        assert!(c.press(4).is_none(), "Many? has no pick yet");
        c.press(2);
        c.press(3);
        assert!(c.ui.buttons[2].selected && c.ui.buttons[3].selected);
        assert_eq!(answers(c.press(4)), [("Many?".to_string(), "A, B".to_string()), ("One?".to_string(), "A".to_string())]);
    }

    #[test]
    fn notices() {
        let mut c = card(stop("Intro.\n\nAll done."), of_kind(NoticeKind::Done), false);
        assert_eq!(secs_left(&c), Some(8));
        assert!(!c.urgent && !c.waits);
        assert!(matches!(&c.ui.blocks[2], Block::Scroll { blocks, max_h: 140.0, .. } if matches!(&blocks[0], Block::Text { text, .. } if text == "All done.")));
        let before = c.close_at.unwrap();
        assert!(matches!(c.press(1), Some(Action::CopyText(t)) if t == "Intro.\n\nAll done."));
        assert!(c.close_at.unwrap() < before);
        assert!(matches!(c.press(0), Some(Action::Reveal { id: 7 })));
        assert!(!c.is_terminal(0));
        assert!(matches!(c.press(2), Some(Action::Dismiss { id: 7 })));

        for (kind, secs, urgent) in [(NoticeKind::Ask, 20, true), (NoticeKind::Permission, 20, true), (NoticeKind::Idle, 12, false), (NoticeKind::Input, 20, true), (NoticeKind::Failed, 20, true)] {
            let c = card(notice("m"), of_kind(kind), false);
            assert_eq!((secs_left(&c), c.urgent), (Some(secs), urgent), "{kind:?}");
            assert_eq!(c.presses.len(), 2, "no Copy for {kind:?}");
        }

        let mut ds = pending(notice("x"), of_kind(NoticeKind::Ask), false);
        ds.extra.origin = Some(Origin::DeepSeek);
        let c = RequestCard::build(&ds, 0);
        assert_eq!(c.ui.agent, ProviderId::DeepSeek);
        assert_eq!(c.key, "deepseek|s");
    }
}
