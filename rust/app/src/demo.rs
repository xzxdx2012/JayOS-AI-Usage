use std::time::Instant;

use chrono::Utc;
use jayos_core::details;
use jayos_core::model::*;
use jayos_hooks::protocol::{AllowKind, AllowOption, NoticeKind, Question, QuestionOption, RequestExtra, Scope};

use crate::state::{Action, Backend, PendingRequest, Shared};
use crate::view::window;

pub struct Demo {
    shared: Shared,
}

fn snap(id: ProviderId) -> ProviderSnapshot {
    let mut s = ProviderSnapshot::new(id, ProviderStatus::Ok);
    s.fetched_at = Some(Utc::now());
    s
}

fn demo_series(end: f32) -> Vec<(i64, f32)> {
    let t0 = Utc::now().timestamp() - 480 * 180;
    (0..48).map(|i| (t0 + i * 1800, (end * (0.35 + 0.65 * i as f32 / 47.0) + 6.0 * ((i as f32) * 0.7).sin()).clamp(0.0, 100.0))).collect()
}

pub fn on() -> bool {
    std::env::var("JAYOS_DEMO").is_ok_and(|v| v == "1")
}

impl Demo {
    pub fn new() -> Self {
        let mut claude = snap(ProviderId::Claude);
        claude.windows = vec![window("5h", 15.0, 2), window("Week", 65.0, 60), window("Opus week", 82.0, 60)];
        claude.plan = Some("max".into());
        claude.account = Some("jay@example.com".into());
        claude.local = Some(LocalStats {
            today_tokens: 216_500,
            today_messages: 240,
            week_tokens: 3_483_567,
            total_tokens: 27_568_956,
            sessions: 26,
            in_tokens: 456_000,
            out_tokens: 98_900,
            cost_usd: 32.4,
            messages: 27_600,
            today_after_hours_messages: 31,
            today_after_hours_tokens: 40_000,
            catching_up: false,
            today_cost_usd: 4.12,
            week_cost_usd: 58.3,
        });
        claude.details.version = Some("2.1.0".into());
        claude.details.unavailable = vec!["Fable week".into()];
        claude.details.cloud_credit =
            Some(details::CloudCredit { left: 62.0, limit: 100.0, expires_at: Some(Utc::now() + chrono::Duration::days(9)) });
        claude.details.overage = Some(details::Overage { used: 5.0, limit: Some(20.0), left: None, currency: "USD".into(), state: details::OverageState::On });
        claude.details.history = vec![("5h".into(), demo_series(15.0)), ("Week".into(), demo_series(65.0)), ("extra".into(), demo_series(5.0))];

        let mut codex = snap(ProviderId::Codex);
        codex.windows = vec![window("5h", 12.0, 4), window("Week", 100.0, 38)];
        codex.plan = Some("prolite".into());
        codex.balance = Some(Money { amount: 1180.4, currency: "credits".into() });
        codex.details.credits = Some(details::Credits { balance: 1180.4, unlimited: false, reference: Some(2000.0) });
        codex.details.resets_available = Some(2);
        codex.details.version = Some("0.169.0".into());
        codex.local = Some(LocalStats {
            today_tokens: 519_000_000,
            week_tokens: 5_160_911,
            total_tokens: 3_840_500_000,
            sessions: 195,
            in_tokens: 3_900_000_000,
            out_tokens: 21_000_000,
            cost_usd: 2_310.0,
            messages: 4_120,
            today_messages: 18,
            today_after_hours_messages: 6,
            today_after_hours_tokens: 81_000_000,
            today_cost_usd: 21.4,
            week_cost_usd: 186.0,
            ..Default::default()
        });

        let mut cursor = snap(ProviderId::Cursor);
        cursor.windows = vec![window("Plan", 96.0, 200)];
        cursor.plan = Some("pro".into());
        cursor.details.version = Some("2.3.1".into());
        cursor.details.cursor = Some(details::CursorPlan {
            used: Some(480.0),
            limit: Some(500.0),
            percent: Some(96.0),
            api_percent: Some(12.0),
            on_demand_enabled: Some(true),
            on_demand_used: Some(2.5),
            analytics: Some(details::CursorAnalytics {
                edits_30d: Some(1_240),
                edits_today: Some(37),
                top_model: Some("claude-4-sonnet".into()),
                top_pct: 64,
                lines: Some(40_400),
            }),
        });

        let mut ds = snap(ProviderId::DeepSeek);
        ds.balance = Some(Money { amount: 25.88, currency: "CNY".into() });
        ds.details.deepseek = Some(details::DeepSeekBudget {
            remaining: 25.88,
            total: 50.0,
            used: 24.12,
            used_pct: 48.24,
            topped_up: Some(20.88),
            granted: Some(5.0),
            stale: false,
        });
        ds.local = Some(LocalStats {
            today_tokens: 405_800,
            today_messages: 12,
            total_tokens: 1_662_340_000,
            sessions: 31,
            messages: 2_204,
            week_tokens: 9_120_000,
            today_cost_usd: 0.18,
            week_cost_usd: 1.42,
            ..Default::default()
        });

        match std::env::var("JAYOS_DEMO_STATUS").unwrap_or_default().as_str() {
            "signin" => codex.status = ProviderStatus::SignedOut,
            "error" => codex.status = ProviderStatus::Error("timeout".into()),
            "stale" => claude.stale = true,
            "loading" => [&mut claude, &mut codex, &mut ds].into_iter().for_each(|s| {
                s.status = ProviderStatus::Loading;
                s.fetched_at = None;
            }),
            _ => {}
        }

        let mut requests = Vec::new();
        let req = std::env::var("JAYOS_DEMO_REQ").unwrap_or_else(|_| "permission".into());
        if let Some((kind, extra)) = demo_request(&req) {
            let request = HookRequest {
                id: "0123456789abcdef0123456789abcdef".into(),
                agent: if req == "dsh" { AgentKind::DeepSeek } else { AgentKind::Claude },
                session: "demo".into(),
                cwd: r"C:\Users\demo\source\JayOS-AI-Usage".into(),
                kind,
            };
            let waits = extra.notice_kind.is_none();
            requests.push(PendingRequest { id: 1, request, extra, waits, received: Instant::now() });
        }

        Self {
            shared: Shared {
                snapshots: vec![claude, codex, cursor, ds],
                requests,
                version: 1,
                sessions: demo_sessions(),
                agents_seen: vec![AgentKind::Claude, AgentKind::DeepSeek],
                refreshing: if std::env::var_os("JAYOS_DEMO_REFRESH").is_some() { ProviderId::ALL.to_vec() } else { Vec::new() },
            },
        }
    }
}

fn permission(tool: &str, detail: impl Into<String>, can_always_allow: bool) -> HookRequestKind {
    HookRequestKind::Permission { tool: tool.into(), detail: detail.into(), can_always_allow }
}

fn notice(message: &str) -> HookRequestKind {
    HookRequestKind::Notice { message: message.into() }
}

fn stop(last_message: &str) -> HookRequestKind {
    HookRequestKind::Stop { last_message: last_message.into() }
}

fn noticed(kind: NoticeKind) -> RequestExtra {
    RequestExtra { notice_kind: Some(kind), ..Default::default() }
}

fn titled(title: &str, note: &str) -> RequestExtra {
    RequestExtra { title: title.into(), mono: true, note: note.into(), ..Default::default() }
}

fn question(question: &str, header: &str, multi_select: bool, options: &[(&str, &str)]) -> Question {
    let options = options.iter().map(|(label, description)| QuestionOption { label: (*label).into(), description: (*description).into() }).collect();
    Question { question: question.into(), header: header.into(), options, multi_select }
}

fn asking(questions: Vec<Question>) -> (HookRequestKind, RequestExtra) {
    (permission("AskUserQuestion", "", false), RequestExtra { title: "Answer a question".into(), questions, ..Default::default() })
}

fn demo_request(req: &str) -> Option<(HookRequestKind, RequestExtra)> {
    Some(match req {
        "none" => return None,
        "question" => asking(vec![question("用哪个框架重写界面？", "框架", false, &[("原生 Win32 + Direct2D", "内存最小，约 20 MB"), ("Tauri", "开发快，内存约 60 MB 起")])]),
        "questions" => asking(vec![
            question(
                "Which database should the sync service use?",
                "Storage",
                false,
                &[("SQLite", "One file next to the app, nothing to run"), ("Postgres", "Shared by every machine, needs a server"), ("Plain JSON files", "Like today")],
            ),
            question(
                "Which platforms should the first release support?",
                "Platforms",
                true,
                &[("Windows 11", ""), ("Windows 10", "Needs the older DirectComposition path"), ("Windows on ARM", ""), ("Windows Server", "Terminal servers only")],
            ),
        ]),
        "continue" => (stop("D 盘剩下的 5.5 GB 编译缓存要删掉吗？\n• 先留着\n• 删掉缓存"), noticed(NoticeKind::Ask)),
        "edit" => {
            let mut diff = String::from("C:\\Users\\demo\\source\\JayOS-AI-Usage\\app\\src\\ui\\request.rs\n\n");
            for i in 1..=14 {
                diff.push_str(&format!("- let old_value_{i} = compute(\"old\", {i});\n"));
            }
            for i in 1..=14 {
                diff.push_str(&format!("+ let new_value_{i} = compute_faster(\"new\", {i}, &cache);\n"));
            }
            let grants = vec!["Rule (allow): Edit(app/src/**)  · localSettings".into(), "Permission mode: acceptEdits  · session".into()];
            (permission("Edit", diff.trim_end(), true), RequestExtra { grants, ..titled("Edit a file", "") })
        }
        "truncated" => (
            permission("Write", format!("C:\\work\\big.json\n\n{}\n\n[… 48211 more characters not shown]", "{\"rows\": [1, 2, 3]} ".repeat(60)), true),
            RequestExtra { truncated: true, grants: vec!["Rule (allow): Write  · localSettings".into()], ..titled("Write a file", "") },
        ),
        "inapp" => (permission("mcp__claude-artifacts__delete_artifact", "JayOS 界面陈列", false), RequestExtra { in_app: true, ..titled("Use claude-artifacts · delete_artifact", "") }),
        "notice-done" => (
            stop("我先跑了一遍完整的测试。\n\n```\ncargo test --workspace\n```\n\n所有 61 个测试都通过了，内存占用从 600 MB 降到 24 MB。"),
            noticed(NoticeKind::Done),
        ),
        "notice-ask" => (stop("两种方案都能用。\n\n要用 SQLite 还是继续用 JSON 文件？"), noticed(NoticeKind::Ask)),
        "notice-permission" => (notice("Claude needs your permission to use Bash"), noticed(NoticeKind::Permission)),
        "notice-idle" => (notice("Claude is waiting for your input"), noticed(NoticeKind::Idle)),
        "notice-input" => (notice("The GitHub server needs a few details to continue"), noticed(NoticeKind::Input)),
        "scoped" => (
            permission("Bash", "echo OK && npm test", true),
            RequestExtra {
                grants: vec!["Rule (allow): Bash(npm test:*)  · localSettings".into()],
                allow_options: vec![
                    AllowOption { kind: AllowKind::Rule, what: "npm test:*".into(), scope: Scope::Project },
                    AllowOption { kind: AllowKind::Folder, what: r"D:\Projects\shared".into(), scope: Scope::Session },
                    AllowOption { kind: AllowKind::Mode, what: "auto".into(), scope: Scope::Session },
                ],
                ..titled("Run a command", "Run the unit tests")
            },
        ),
        "dsh" => (permission("bash", "npm run build", false), titled("Run a command", "Build the web app")),
        _ => (
            permission("Bash", "cargo build --release -p jayos && copy target\\release\\jayos.exe %LOCALAPPDATA%\\JayOS\\bin", true),
            RequestExtra { grants: vec!["Bash(cargo build:*)".into()], ..titled("Run a command", "Build the release binary and install it") },
        ),
    })
}

fn demo_sessions() -> Vec<crate::sessions::SessionInfo> {
    use crate::sessions::{SessionInfo, SessionPhase};
    use std::time::Duration;
    if std::env::var("JAYOS_DEMO_SESSIONS").is_ok_and(|v| v == "none") {
        return Vec::new();
    }
    let now = Instant::now();
    let ago = |s: u64| now.checked_sub(Duration::from_secs(s)).unwrap_or(now);
    let s = |key: &str, agent, phase, since| SessionInfo {
        key: key.into(),
        agent,
        cwd: String::new(),
        phase,
        since,
        seen: since,
        chain: Vec::new(),
        app_session: String::new(),
    };
    vec![
        s("claude|demo", AgentKind::Claude, SessionPhase::Waiting, ago(40)),
        s("claude|w2", AgentKind::Claude, SessionPhase::Working, ago(185)),
        s("codex|c1", AgentKind::Codex, SessionPhase::Done, ago(20)),
        s("deepseek|d1", AgentKind::DeepSeek, SessionPhase::Working, ago(600)),
        s("qoder|q1", AgentKind::Other, SessionPhase::Idle, ago(1200)),
    ]
}

impl Backend for Demo {
    fn pump(&mut self) -> bool {
        false
    }

    fn state(&self) -> &Shared {
        &self.shared
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Answer { id, .. } | Action::Dismiss { id } | Action::Reveal { id } => {
                self.shared.requests.retain(|r| r.id != id);
                self.shared.version += 1;
            }
            Action::AgentPrefs(p) if p.auto_allow => self.shared.requests.clear(),
            Action::Quit => unsafe { windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0) },
            _ => {}
        }
    }
}

pub struct PagesDemo {
    pub track: Option<crate::media::Track>,
    pub lyrics: Vec<crate::lyrics::Line>,
    pub files: Vec<std::path::PathBuf>,
    pub clips: crate::clipboard::History,
}

pub fn pages_demo() -> PagesDemo {
    use crate::media::{Art, Track, now_ms};
    let media = std::env::var("JAYOS_DEMO_MEDIA").unwrap_or_default();
    let track = (media != "none").then(|| {
        let (w, h) = (96u32, 96u32);
        let pixels = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x + y) as f32 / (w + h) as f32))
            .flat_map(|t| [(214.0 - 150.0 * t) as u8, (60.0 + 90.0 * t) as u8, (94.0 + 161.0 * t) as u8, 255])
            .collect();
        let playing = media != "paused";
        Track {
            controls: crate::media::Controls::ALL,
            app: "Demo.Player".into(),
            title: "Midnight Drive".into(),
            artist: "Demo Artist".into(),
            album: "Neon Roads".into(),
            playing,
            position: 63.0,
            updated_ms: if playing { now_ms() } else { 0 },
            duration: 214.0,
            estimated: false,
            key: "Demo Artist|Midnight Drive|Neon Roads".into(),
            ne_id: String::new(),
            art: Some(std::sync::Arc::new(Art { key: "demo".into(), w, h, pixels })),
        }
    });
    let lyrics = if track.is_some() {
        crate::lyrics::parse_lrc(
            "[00:52.00]Streetlights counting down the miles\n[00:58.50]Radio hums a song we know\n[01:02.40]Windows down and city glow\n[01:07.80]We keep driving till the morning\n[01:13.20]Nowhere else we need to go",
        )
    } else {
        Vec::new()
    };
    let files = ["Quarterly report.pdf", "Notch mockup.png", "release-notes.md", "jayos-0.1.0.zip", "Screenshots"]
        .iter()
        .map(|n| std::path::PathBuf::from(format!(r"C:\Users\demo\Desktop\{n}")))
        .collect();
    let mut clips = crate::clipboard::History::default();
    for c in ["cargo test --workspace", "https://github.com/xzxdx2012/JayOS-AI-Usage", "明天下午三点开会，记得带上设计稿。", "SELECT name, used FROM usage\nWHERE day = today()"] {
        clips.push(c);
    }
    PagesDemo { track, lyrics, files, clips }
}
