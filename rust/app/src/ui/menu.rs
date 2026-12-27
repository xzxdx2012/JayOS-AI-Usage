use jayos_core::model::{AgentKind, ProviderId};
use serde_json::Value;

use super::kit::PopupKind;
use super::look::{self, FsMode, Readout, fonts, theme};
use super::settings::{BACKGROUNDS, Choice, Jelly, Settings, hex};
use super::system::{Account, AcctState, Cmd, Ctx, Open, provider_name};
use crate::hotkeys::{REFRESH_PRESETS, TOGGLE_PRESETS};
use crate::i18n::{Lang, t, tf};
use crate::view::Icon;

mod model;
pub use model::*;

mod flags;
pub use flags::*;

fn sw(cx: &Ctx, f: Flag) -> Item {
    Item::new(Id::Flag(f), label_of(f), Glyph::Line(f.info().1), Kind::Switch(flag(cx, f)))
}

fn sws<const N: usize>(cx: &Ctx, flags: [Flag; N]) -> Vec<Item> {
    flags.map(|f| sw(cx, f)).into()
}

fn drill(p: PageId, icon: Icon) -> Item {
    Item::new(Id::Page(p), title(p), Glyph::Line(icon), Kind::Drill)
}

pub(in crate::ui) fn action(id: Id, label: String) -> Item {
    Item::new(id, label, Glyph::None, Kind::Action)
}

fn run(c: Cmd, label: &str, icon: Icon) -> Item {
    action(Id::Run(vec![c]), t(label)).icon(icon)
}

fn check(id: Id, label: String, on: bool) -> Item {
    action(id, label).kind(Kind::Check(on))
}

fn ai(id: Id, p: ProviderId, kind: Kind) -> Item {
    Item::new(id, provider_name(p).to_string(), Glyph::Provider(p), kind)
}

fn labelled<V: Copy + PartialEq>(table: &[(V, &str)], now: V, id: fn(V) -> Id) -> Vec<Section> {
    one(table.iter().map(|&(v, label)| check(id(v), t(label), v == now)))
}

fn label_in<V: PartialEq>(table: &[(V, &str)], now: V) -> Option<String> {
    table.iter().find(|x| x.0 == now).map(|x| t(x.1))
}

fn sec(items: Vec<Item>) -> Section {
    headed(String::new(), items)
}

fn one(items: impl IntoIterator<Item = Item>) -> Vec<Section> {
    vec![sec(items.into_iter().collect())]
}

fn headed(header: String, items: Vec<Item>) -> Section {
    Section { header, items }
}

fn sound_label(choice: &str) -> String {
    if choice == crate::sound::NONE {
        t("None")
    } else if let Some(f) = choice.strip_prefix("win:") {
        crate::sound::SYSTEM.iter().find(|s| s.0 == f).map(|s| t(s.1)).unwrap_or_default()
    } else if let Some(f) = choice.strip_prefix("user:") {
        file_label(f)
    } else {
        t("JayOS chime")
    }
}

fn file_label(f: &str) -> String {
    f.rsplit_once('.').map_or(f, |x| x.0).to_string()
}

fn sound(cx: &Ctx, done: bool) -> String {
    crate::sound::effective(if done { &cx.settings.sound_done } else { &cx.settings.sound_ask }, &cx.sounds)
}

fn sound_sections<const N: usize>(first: Vec<Item>, groups: [(&str, Vec<Item>); N]) -> Vec<Section> {
    let mut out = vec![sec(first)];
    out.extend(groups.into_iter().filter(|g| !g.1.is_empty()).map(|(header, items)| headed(t(header), items)));
    out.push(sec(vec![run(Cmd::AddSounds, "Add sound files…", Icon::Download)]));
    out
}

fn hotkey(toggle: bool, s: &Settings) -> (&'static str, &str, &'static [&'static str]) {
    if toggle { ("ToggleOverlayHotkey", &s.toggle_hotkey, &TOGGLE_PRESETS) } else { ("RefreshHotkey", &s.refresh_hotkey, &REFRESH_PRESETS) }
}

pub fn title(p: PageId) -> String {
    t(match p {
        PageId::Root => "Settings",
        PageId::Account => "Account & Data",
        PageId::Platforms => "Platforms",
        PageId::Platform(id) => return provider_name(id).to_string(),
        PageId::Brand => "Brand",
        PageId::Providers => "Providers",
        PageId::Login => "Log in",
        PageId::Background => "Background",
        PageId::Panels => "Panels & Features",
        PageId::Language => "Language",
        PageId::Island => "Island",
        PageId::Jelly => "Jelly bounce",
        PageId::System => "System",
        PageId::Hotkeys => "Hotkeys",
        PageId::HotkeyFor(true) => "Show/hide notch",
        PageId::HotkeyFor(false) => "Refresh now",
        PageId::Alerts => "Alerts & Status",
        PageId::Notch => "Notch (hover to peek)",
        PageId::Remind => "Remind again if unanswered",
        PageId::Sounds => "Sounds",
        PageId::SoundFor(true) => "When a task finishes",
        PageId::SoundFor(false) => "When the AI needs you",
        PageId::Agents => "Agent hooks",
        PageId::Mailbox => "Mailbox",
        PageId::MailMembers => "Who takes part",
        PageId::MailWait => "When a session is idle",
        PageId::MailKeep => "Clear out old letters",
        PageId::Insights => "Usage insights",
        PageId::Advanced => "Advanced",
        PageId::Unused => "Resets soon, mostly unused",
        PageId::Look => "Appearance",
        PageId::LookTheme => "Theme",
        PageId::LookReadout => "Notch readout",
        PageId::LookSize => "Notch size",
        PageId::LookText => "Text",
        PageId::LookFont => "Font",
        PageId::LookFullscreen => "Full screen",
    })
}

fn choices<T: Choice>(tick: impl Fn(Value, String) -> Item) -> Vec<Section> {
    one(T::ALL.iter().map(|(_, value, label)| tick((*value).into(), t(label))))
}

fn theme_name(s: &Settings) -> String {
    let (_, name) = s.palette();
    if s.theme == "custom" { name } else { t(&name) }
}

pub fn page(p: PageId, cx: &Ctx) -> Vec<Section> {
    let s = &cx.settings;
    let now = s.to_json();
    let tick = |key: &'static str, value: Value, label: String| {
        let on = now[key] == value;
        check(Id::Put(key, value), label, on)
    };
    let numbers = |key, all: &[u32], label: fn(u32) -> String| all.iter().map(|n| tick(key, (*n).into(), label(*n))).collect();
    let percent = |n: u32| format!("{n}%");
    let font = if s.font.is_empty() { fonts::DEFAULT_FAMILY } else { &s.font };
    let taken = |c: &str| cx.hotkeys_taken.iter().any(|x| x == c);
    match p {
        PageId::Root => {
            let groups = GROUPS.map(|(pg, color, icon)| Item { glyph: Glyph::Group(icon, color), ..drill(pg, icon) });
            vec![sec(groups.into()), sec(vec![Item { danger: true, ..action(Id::Run(vec![Cmd::Quit]), t("Quit")) }])]
        }
        PageId::Account => one([
            drill(PageId::Platforms, Icon::Layers),
            drill(PageId::Brand, Icon::Tag),
            drill(PageId::Providers, Icon::Database),
            drill(PageId::Login, Icon::Person),
        ]),
        PageId::Platforms => one(ProviderId::ALL.map(|id| ai(Id::Page(PageId::Platform(id)), id, Kind::Drill))),
        PageId::Platform(id) => {
            let (ul, u, dl, d) = links(id);
            one([run(Cmd::Url(u.into()), ul, Icon::Link), run(Cmd::Url(d.into()), dl, Icon::Download)])
        }
        PageId::Brand => one([run(Cmd::SetBrand, "Set footer brand…", Icon::Tag), run(Cmd::ResetBrand, "Reset JayOS mark", Icon::Refresh)]),
        PageId::Providers => one(ProviderId::ALL.map(|id| {
            let i = ai(Id::Show(id), id, Kind::Switch(!s.hidden.contains(&id)));
            let missing = cx.account(id).is_some_and(Account::missing);
            if missing { i.value(t("Not installed")) } else { i }
        })),
        PageId::Login => one(cx.accounts.iter().map(|a| ai(Id::Run(vec![Cmd::Open(Open::Wizard(a.id))]), a.id, Kind::Action).value(a.state.text()).tint(a.color()))),
        PageId::Background => {
            let presets = BACKGROUNDS.map(|(n, c)| Item { glyph: Glyph::Swatch(c), ..check(Id::Bg(c), t(n), s.theme == "dark" && s.panel_bg == c) });
            let custom = s.theme == "dark" && !BACKGROUNDS.iter().any(|(_, c)| *c == s.panel_bg);
            let own = run(Cmd::Open(Open::Picker), "Custom…", Icon::Palette).kind(Kind::Check(custom));
            vec![sec(presets.into()), sec(vec![if custom { own.value(hex(s.panel_bg)) } else { own }])]
        }
        PageId::Panels => {
            let mut rows = vec![sw(cx, Flag::FollowMonitor), drill(PageId::Language, Icon::Globe).value(s.language.native_name())];
            rows.extend(sws(cx, [Flag::ShowStats, Flag::Compact, Flag::ShowRemaining, Flag::ShowGraph, Flag::PinButton, Flag::AiRequests]));
            rows.push(drill(PageId::Insights, Icon::Trend));
            one(rows)
        }
        PageId::Language => one(Lang::ALL.map(|l| tick("Language", l.code().into(), l.native_name().to_string()))),
        PageId::Island => {
            let mut rows = sws(cx, [Flag::PageMusic, Flag::PageShelf, Flag::NotchNowPlaying, Flag::NotchLyrics, Flag::SyncedLyrics, Flag::ClipboardHistory, Flag::AnimFast]);
            rows.push(drill(PageId::Jelly, Icon::Sliders).value(t(s.jelly.label())));
            one(rows)
        }
        PageId::Jelly => choices::<Jelly>(|v, label| tick("JellyAmount", v, label)),
        PageId::System => {
            let check_now = run(Cmd::Update, "Check for updates", Icon::Download);
            let update = match &cx.update {
                Some(r) => Item { label: tf("Update to {0}", &[&r.version]), ..check_now.tint(0x30D158) },
                None if cx.checking => check_now.value(t("Checking")),
                None => check_now,
            };
            one([
                sw(cx, Flag::OpenAtLogin),
                sw(cx, Flag::StartHidden),
                drill(PageId::Hotkeys, Icon::Keyboard),
                run(Cmd::ExportSettings, "Export settings…", Icon::Download),
                run(Cmd::ImportSettings, "Import settings…", Icon::List),
                drill(PageId::Advanced, Icon::Gear),
                run(Cmd::Restore, "Restore default settings", Icon::Gear),
                run(Cmd::Hidden(true), "Minimize to tray", Icon::Minus),
                update,
                action(Id::Run(Vec::new()), tf("Version {0}", &[&crate::update::shown()])).icon(Icon::Info).kind(Kind::Disabled),
            ])
        }
        PageId::Hotkeys => one([(true, Icon::Keyboard), (false, Icon::Refresh)].map(|(toggle, icon)| {
            let c = hotkey(toggle, s).1;
            let value = if c.is_empty() { t("Off") } else { c.to_string() };
            let row = drill(PageId::HotkeyFor(toggle), icon);
            if taken(c) { row.value(tf("{0} · in use by another app", &[&value])).tint(0xFF9F0A) } else { row.value(value) }
        })),
        PageId::HotkeyFor(toggle) => {
            let (key, cur, presets) = hotkey(toggle, s);
            let row = |c: &str, label: String| tick(key, c.into(), label);
            let preset = |c: &&str| {
                let row = row(c, c.to_string());
                if cur == *c && taken(c) { row.value(t("In use by another app")).tint(0xFF9F0A) } else { row }
            };
            vec![sec(vec![row("", t("None (unbound)"))]), sec(presets.iter().map(preset).collect())]
        }
        PageId::Alerts => one([
            drill(PageId::Notch, Icon::Eye),
            run(Cmd::Open(Open::Usage), "Usage & spend…", Icon::Bars),
            run(Cmd::CopyStats, "Copy stats to clipboard", Icon::Copy),
            run(Cmd::TestAlert, "Test alert", Icon::Bell),
            run(Cmd::DismissAlert, "Dismiss current alert", Icon::BellOff),
            sw(cx, Flag::ShowAlerts),
            sw(cx, Flag::NotifyDone),
            sw(cx, Flag::NotifyAttention),
            drill(PageId::Remind, Icon::Clock).value(label_in(&REMIND, s.request_remind_secs).unwrap_or_else(|| format!("{} s", s.request_remind_secs))),
            drill(PageId::Sounds, Icon::Bell),
            drill(PageId::Agents, Icon::Link),
        ]),
        PageId::Notch => one([run(Cmd::OpenPanel, "Open full panel", Icon::Window), run(Cmd::FoldPanel, "Fold back to notch", Icon::Minus)]),
        PageId::Remind => one(REMIND.map(|(n, label)| tick("AiRequestRemind", n.into(), t(label)))),
        PageId::Sounds => {
            let now = [(true, Icon::Check), (false, Icon::Attention)].map(|(done, icon)| drill(PageId::SoundFor(done), icon).value(sound_label(&sound(cx, done))));
            let row = |f: &String| action(Id::Run(vec![Cmd::RemoveSound(f.clone())]), file_label(f)).value(t("Remove")).tint(0xFF453A);
            sound_sections(now.into(), [("Your sounds", cx.sounds.user.iter().map(row).collect())])
        }
        PageId::SoundFor(done) => {
            let chosen = sound(cx, done);
            let row = |c: String| check(Id::Sound(done, c.clone()), sound_label(&c), c == chosen);
            let system = cx.sounds.system.iter().map(|f| row(format!("win:{f}"))).collect();
            let user = cx.sounds.user.iter().map(|f| row(format!("user:{f}"))).collect();
            sound_sections([crate::sound::NONE, crate::sound::DEFAULT].map(|c| row(c.into())).into(), [("Windows sounds", system), ("Your sounds", user)])
        }
        PageId::Agents => agents_page(cx),
        PageId::Mailbox => mailbox_page(cx),
        PageId::MailMembers => one(members(cx)),
        PageId::MailWait => labelled(&MAILBOX_WAITS, cx.mailbox.as_ref().map(|m| m.idle_wait_secs).unwrap_or_default(), Id::MailboxWait),
        PageId::MailKeep => labelled(&MAIL_KEEP, cx.mailbox.as_ref().map(|m| m.keep_days).unwrap_or_default(), Id::MailKeep),
        PageId::Insights => {
            let unused = if s.unused_alert { format!("{} h · {}%", s.unused_alert_hours, s.unused_alert_left) } else { t("Off") };
            vec![
                headed(t("Meters"), sws(cx, [Flag::Pace, Flag::Totals, Flag::Provenance])),
                headed(t("Status & alerts"), vec![sw(cx, Flag::StatusBadges), drill(PageId::Unused, Icon::Bell).value(unused), sw(cx, Flag::Confetti)]),
                headed(t("Privacy"), vec![sw(cx, Flag::HidePersonal)]),
            ]
        }
        PageId::Advanced => {
            let n = crate::insights::commands::configured();
            let edit = action(Id::EditCommands, t("Edit commands…")).icon(Icon::List).value(if n == 0 { t("None set") } else { tf("{0} set", &[&n]) });
            let http = sw(cx, Flag::StateHttp).value(match (s.state_http, crate::feed::bind_failed()) {
                (false, _) => String::new(),
                (true, false) => format!("127.0.0.1:{}", s.state_port),
                (true, true) => t("Port in use"),
            });
            let lab = action(Id::Run(vec![Cmd::Close(PopupKind::Sheet), Cmd::Open(Open::Lab)]), t("Interface lab…")).icon(Icon::Window);
            vec![
                headed(t("Data"), vec![sw(cx, Flag::WslLogs), sw(cx, Flag::StateFile), http]),
                headed(t("Commands"), vec![sw(cx, Flag::QuotaCommands), edit]),
                headed(t("Testing"), vec![lab]),
            ]
        }
        PageId::Unused => vec![
            sec(vec![sw(cx, Flag::UnusedAlert)]),
            headed(t("Hours before the reset"), numbers("UnusedAlertHours", &[12, 24, 48], |h| tf("{0} h", &[&h]))),
            headed(t("At least this much left"), numbers("UnusedAlertLeft", &[25, 40, 60], percent)),
        ],
        PageId::Look => vec![
            sec(vec![
                drill(PageId::LookTheme, Icon::Palette).value(theme_name(s)),
                drill(PageId::LookReadout, Icon::Clock).value(t(s.readout.label())),
                drill(PageId::LookSize, Icon::Window).value(percent(s.size_pct)),
                drill(PageId::LookText, Icon::Tag).value(format!("{font} · {}%", s.text_pct)),
            ]),
            sec(sws(cx, [Flag::AccentWindows, Flag::AccentAlbum, Flag::HideCapture])),
            sec(vec![drill(PageId::LookFullscreen, Icon::Window).value(t(s.fullscreen.label()))]),
        ],
        PageId::LookTheme => {
            let custom = theme::import(&s.theme_custom).map(|(_, name)| ("custom", name));
            let themes = theme::THEMES.iter().map(|(k, n, _)| (*k, t(n))).chain(custom);
            vec![
                sec(themes.map(|(k, name)| tick("NotchTheme", k.into(), name)).collect()),
                sec(vec![run(Cmd::CopyTheme, "Copy theme line", Icon::Copy), run(Cmd::ImportTheme, "Use theme line from clipboard", Icon::Download)]),
            ]
        }
        PageId::LookReadout => {
            let mut out = choices::<Readout>(|v, label| tick("NotchReadout", v, label));
            out.push(headed(t("Rings"), sws(cx, [Flag::RingsNested, Flag::RingIcon, Flag::UsageNotice])));
            out
        }
        PageId::LookSize => vec![sec(numbers("NotchSize", &look::SIZES, percent))],
        PageId::LookText => vec![sec(vec![drill(PageId::LookFont, Icon::Tag).value(font)]), headed(t("Text size"), numbers("TextScale", &look::TEXT_SCALES, percent))],
        PageId::LookFont => {
            let others = fonts::installed().iter().filter(|f| f.as_str() != fonts::DEFAULT_FAMILY);
            vec![
                sec(vec![tick("UiFont", "".into(), tf("{0} (default)", &[&fonts::DEFAULT_FAMILY]))]),
                sec(others.map(|f| tick("UiFont", f.as_str().into(), f.clone())).collect()),
            ]
        }
        PageId::LookFullscreen => {
            let mut out = choices::<FsMode>(|v, label| tick("FullscreenMode", v, label));
            out.push(sec(sws(cx, [Flag::FsRequests])));
            out
        }
    }
}

pub(in crate::ui) fn toggle<T: PartialEq>(list: &mut Vec<T>, x: T) {
    match list.iter().position(|y| *y == x) {
        Some(i) => {
            list.remove(i);
        }
        None => list.push(x),
    }
}

fn with(cx: &Ctx, f: impl FnOnce(&mut Settings)) -> Vec<Cmd> {
    let mut s = cx.settings.clone();
    f(&mut s);
    vec![Cmd::Settings(Box::new(s))]
}

pub fn activate(id: &Id, cx: &Ctx) -> Vec<Cmd> {
    match id {
        Id::Page(p) => vec![Cmd::Push(*p)],
        Id::Run(cmds) => cmds.clone(),
        Id::Flag(Flag::OpenAtLogin) => vec![Cmd::Autostart(!cx.autostart)],
        Id::Flag(Flag::AutoAllow) if !cx.settings.auto_allow => vec![Cmd::AutoAllow],
        Id::Flag(f) => {
            let on = !flag(cx, *f);
            with(cx, |s| set_flag(s, *f, on))
        }
        Id::Bg(c) => with(cx, |s| (s.panel_bg, s.theme) = (*c, "dark".into())),
        Id::Put(key, v) => with(cx, |s| s.apply(&serde_json::json!({ *key: v }))),
        Id::Sound(done, choice) => {
            let mut out = with(cx, |s| *(if *done { &mut s.sound_done } else { &mut s.sound_ask }) = choice.clone());
            out.push(Cmd::PlaySound(choice.clone(), !*done));
            out
        }
        Id::Show(p) => with(cx, |s| toggle(&mut s.hidden, *p)),
        Id::Hook(a) => {
            let on = cx.hooks.iter().find(|r| r.agent == *a).is_some_and(|r| r.state.on());
            vec![Cmd::Hook(*a, !on)]
        }
        Id::IslandAnswers(a) => with(cx, |s| toggle(&mut s.agent_notice_only, *a)),
        Id::Mailbox | Id::MailboxBind | Id::MailboxWait(_) | Id::MailKeep(_) | Id::MailboxMember(_) => {
            mailbox_change(&jayos_hooks::mailbox::config_path(), id, cx);
            vec![Cmd::Sync]
        }
        Id::EditCommands => vec![Cmd::Url(crate::insights::commands::ensure_file().display().to_string())],
    }
}

fn told<T>(done: Result<T, String>) {
    if let Err(e) = done {
        super::system::notice(super::mailsetup::mail_error(&e), 8);
    }
}

fn mailbox_change(path: &std::path::Path, id: &Id, cx: &Ctx) {
    use jayos_hooks::mailbox::Config;
    let cfg = cx.mailbox.clone().unwrap_or_default();
    if let Id::MailboxMember(i) = id {
        let all = cfg.alike(*i);
        let on = !all.iter().any(|m| m.on);
        return told(jayos_hooks::mail::take_part(path, &all.iter().map(|m| (m.session.as_str(), on)).collect::<Vec<_>>()));
    }
    if *id == Id::Mailbox && !cfg.enabled {
        return told(jayos_hooks::mail::enable(path, &super::mailsetup::default_dir(&cfg)));
    }
    if !path.is_file() {
        let _ = Config::default().save_to(path);
    }
    Config::update(path, |m| match id {
        Id::Mailbox => m.enabled = false,
        Id::MailboxBind => {
            if let Some(s) = &cx.codex_session {
                m.sessions = vec![s.clone()];
            }
        }
        Id::MailboxWait(w) => m.idle_wait_secs = *w,
        Id::MailKeep(d) => m.keep_days = *d,
        _ => {}
    });
}

fn agents_page(cx: &Ctx) -> Vec<Section> {
    use super::agents::{HookRow, HookState, provider_of};
    let row = |id: Id, r: &HookRow, kind: Kind| Item { label: r.agent.display_name().to_string(), ..ai(id, provider_of(r.agent), kind) };
    let tools = cx
        .hooks
        .iter()
        .map(|r| {
            let (text, color) = r.state.text(r.agent);
            let kind = if r.state == HookState::NotFound { Kind::Disabled } else { Kind::Switch(r.state.on()) };
            row(Id::Hook(r.agent), r, kind).value(t(text)).tint(color)
        })
        .collect();
    let answers = cx
        .hooks
        .iter()
        .filter(|r| r.state != HookState::NotFound)
        .map(|r| {
            let all = cx.settings.ai_requests;
            let island = all && !cx.settings.agent_notice_only.contains(&r.agent);
            let kind = if all { Kind::Switch(island) } else { Kind::Disabled };
            row(Id::IslandAnswers(r.agent), r, kind).value(t(if island { "In the notch" } else { "Notice only" }))
        })
        .chain(cx.settings.ai_requests.then(|| sw(cx, Flag::AutoAllow)))
        .collect();
    vec![
        headed(t("Tools on this PC"), tools),
        headed(t("Approvals and questions"), answers),
        sec(vec![run(Cmd::ReinstallHooks, "Reinstall hooks", Icon::Refresh), sw(cx, Flag::KeepAwake)]),
    ]
}

pub const MAILBOX_WAITS: [(u64, &str); 3] = [(0, "Don't wait"), (600, "Wait 10 min"), (jayos_hooks::mailbox::FOREVER, "Always listen")];

fn members(cx: &Ctx) -> Vec<Item> {
    let Some(m) = &cx.mailbox else { return Vec::new() };
    let mut all = m.visible_members(chrono::Utc::now());
    all.sort_by(|a, b| b.1.last_seen.cmp(&a.1.last_seen));
    let mut rows: Vec<(&str, String, usize, usize)> = Vec::new();
    for (i, mem) in all {
        let name = mem.shown();
        match rows.iter_mut().find(|r| r.0 == mem.agent && r.1 == name) {
            Some(r) => r.3 += 1,
            None => rows.push((&mem.agent, name, i, 1)),
        }
    }
    rows.into_iter()
        .map(|(agent, name, i, count)| {
            let glyph = super::settings::provider(agent).map_or(Glyph::Line(Icon::Chat), Glyph::Provider);
            let on = m.alike(i).iter().any(|m| m.on);
            Item::new(Id::MailboxMember(i), name, glyph, Kind::Switch(on)).value(if count > 1 { format!("×{count}") } else { String::new() })
        })
        .collect()
}

pub const MAIL_KEEP: [(u32, &str); 3] = [(7, "After 7 days"), (30, "After 30 days"), (0, "Never")];

fn mailbox_page(cx: &Ctx) -> Vec<Section> {
    let m = cx.mailbox.clone().unwrap_or_default();
    let mut on = action(Id::Mailbox, t("Mailbox")).icon(Icon::Chat).kind(Kind::Switch(m.enabled));
    if let Some(n) = cx.mail_queued.filter(|_| m.enabled) {
        on.value = tf("{0} queued", &[&n]);
    }
    let setup = t(if m.enabled { "Send test letter" } else { "Set up and test…" });
    let mut out = one([on, action(Id::Run(vec![Cmd::Close(PopupKind::Sheet), Cmd::Open(Open::MailSetup)]), setup).icon(Icon::Check)]);
    if !m.enabled {
        return out;
    }
    let all = members(cx);
    let mut who = Vec::new();
    if !all.is_empty() {
        let n = all.iter().filter(|i| i.kind == Kind::Switch(true)).count();
        who.push(drill(PageId::MailMembers, Icon::Person).value(format!("{n} / {}", all.len())));
    }
    who.push(drill(PageId::MailWait, Icon::Clock).value(label_in(&MAILBOX_WAITS, m.idle_wait_secs).unwrap_or_default()));
    who.push(drill(PageId::MailKeep, Icon::Refresh).value(label_in(&MAIL_KEEP, m.keep_days).unwrap_or_default()));
    let newest = m.sessions.first().map(|s| s.chars().take(8).collect()).unwrap_or_else(|| t("None"));
    who.push(action(Id::MailboxBind, t("Bind newest Codex conversation")).icon(Icon::Link).value(newest));
    out.push(sec(who));
    out.extend(one([
        run(Cmd::Url(crate::view::MAILBOX_URL.into()), "Open mailbox view", Icon::List),
        run(Cmd::Url(m.dir.display().to_string()), "Open mailbox folder", Icon::Window),
    ]));
    out
}

pub fn all_pages(cx: &Ctx) -> Vec<PageId> {
    let mut out = vec![PageId::Root];
    let mut i = 0;
    while let Some(&from) = out.get(i) {
        for it in page(from, cx).into_iter().flat_map(|s| s.items) {
            if let Id::Page(p) = it.id
                && !out.contains(&p)
            {
                out.push(p);
            }
        }
        i += 1;
    }
    out
}

impl Account {
    pub fn missing(&self) -> bool {
        matches!(self.state, AcctState::NotSetUp | AcctState::NotInstalled)
    }

    pub fn color(&self) -> u32 {
        if self.stale && self.state == AcctState::SignedIn { 0xFF9F0A } else { self.state.color() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cx() -> Ctx {
        Ctx::for_tests(Settings::default())
    }

    #[test]
    fn every_group_of_the_old_menu_is_there() {
        let c = cx();
        let pages = all_pages(&c);
        for p in [PageId::Account, PageId::Background, PageId::Panels, PageId::Island, PageId::System, PageId::Alerts, PageId::Jelly, PageId::Remind, PageId::Language] {
            assert!(pages.contains(&p), "{p:?}");
        }
        let island = page(PageId::Island, &c);
        assert_eq!(island[0].items.len(), 8);
        let bg = page(PageId::Background, &c);
        assert_eq!(bg[0].items.len(), 8);
        assert_eq!(bg[0].items[0].kind, Kind::Check(true), "Graphite is the default");
        let root = page(PageId::Root, &c);
        assert_eq!(root[0].items.len(), 8);
        assert!(root[1].items[0].danger);
    }

    #[test]
    fn switches_flip_settings() {
        let c = cx();
        let cmds = activate(&Id::Flag(Flag::Compact), &c);
        let Cmd::Settings(s) = &cmds[0] else { panic!() };
        assert!(s.compact);
        let mut c2 = cx();
        c2.settings.pinned = true;
        let Cmd::Settings(s) = &activate(&Id::Flag(Flag::PinButton), &c2)[0] else { panic!() };
        assert!(!s.pin_button && !s.pinned, "pin button off also unpins");
        let Cmd::Settings(s) = &activate(&Id::Show(ProviderId::Codex), &c)[0] else { panic!() };
        assert_eq!(s.hidden, vec![ProviderId::Codex]);
        let Cmd::Settings(s) = &activate(&Id::Put("ToggleOverlayHotkey", "Ctrl+Alt+F6".into()), &c)[0] else { panic!() };
        assert_eq!(s.toggle_hotkey, "Ctrl+Alt+F6");
        let Cmd::Settings(s) = &activate(&Id::Bg(0x121F3A), &c)[0] else { panic!() };
        assert_eq!(s.panel_bg, 0x121F3A);
        assert!(matches!(activate(&Id::Flag(Flag::OpenAtLogin), &c)[0], Cmd::Autostart(true)));
        assert_eq!(page(PageId::Background, &c)[1].items[0].id, Id::Run(vec![Cmd::Open(Open::Picker)]));
    }

    #[test]
    fn agent_hook_page() {
        use super::super::agents::{HookRow, HookState};
        let mut c = cx();
        c.hooks = vec![
            HookRow { agent: AgentKind::Claude, state: HookState::Connected },
            HookRow { agent: AgentKind::Codex, state: HookState::NeedsTrust },
            HookRow { agent: AgentKind::DeepSeek, state: HookState::Off },
            HookRow { agent: AgentKind::Antigravity, state: HookState::NotFound },
        ];
        c.settings.agent_notice_only = vec![AgentKind::Codex];
        assert!(all_pages(&c).contains(&PageId::Agents));
        let p = page(PageId::Agents, &c);
        let tools = &p[0].items;
        assert_eq!(tools.iter().map(|i| i.kind.clone()).collect::<Vec<_>>(), [Kind::Switch(true), Kind::Switch(true), Kind::Switch(false), Kind::Disabled]);
        assert_eq!(tools[1].value, "Trust it: /hooks in Codex");
        assert_eq!(p[1].items.len(), 4, "tools not found have no answer row, auto-allow comes last");
        assert_eq!(p[1].items[1].kind, Kind::Switch(false));
        assert!(matches!(activate(&Id::Hook(AgentKind::Claude), &c)[0], Cmd::Hook(AgentKind::Claude, false)));
        assert!(matches!(activate(&Id::Hook(AgentKind::DeepSeek), &c)[0], Cmd::Hook(AgentKind::DeepSeek, true)));
        let Cmd::Settings(s) = &activate(&Id::IslandAnswers(AgentKind::Codex), &c)[0] else { panic!() };
        assert!(s.agent_notice_only.is_empty());
        let Cmd::Settings(s) = &activate(&Id::IslandAnswers(AgentKind::Claude), &c)[0] else { panic!() };
        assert_eq!(s.agent_notice_only, vec![AgentKind::Codex, AgentKind::Claude]);
        assert!(matches!(activate(&Id::Flag(Flag::AutoAllow), &c)[..], [Cmd::AutoAllow]), "asked first");
        let Cmd::Settings(s) = &activate(&Id::Flag(Flag::KeepAwake), &c)[0] else { panic!() };
        assert!(s.keep_awake);
    }

    #[test]
    fn mailbox_page_has_the_whole_setup() {
        let mut c = cx();
        let ids = |c: &Ctx| page(PageId::Mailbox, c).into_iter().flat_map(|s| s.items).map(|i| i.id).collect::<Vec<_>>();
        c.mailbox = None;
        assert_eq!(ids(&c), [Id::Mailbox, Id::Run(vec![Cmd::Close(PopupKind::Sheet), Cmd::Open(Open::MailSetup)])], "off: only what turns it on");
        c.mailbox = Some(jayos_hooks::mailbox::Config { enabled: true, dir: "box".into(), ..Default::default() });
        assert!(ids(&c).contains(&Id::Page(PageId::MailWait)) && ids(&c).contains(&Id::Page(PageId::MailKeep)) && ids(&c).contains(&Id::Run(vec![Cmd::Url("box".into())])));
        assert!(!ids(&c).contains(&Id::Page(PageId::MailMembers)), "nobody there yet");
    }

    #[test]
    fn a_mailbox_click_changes_the_file_as_it_is_now() {
        use jayos_hooks::mailbox::{Config, Member};
        let dir = jayos_core::files::Temp::new("menu-mailbox");
        let path = dir.join("mailbox.json");
        let mut c = cx();
        let seen = Config { enabled: true, members: vec![Member::new("a", "claude", "s1"), Member::new("b", "codex", "s2")], ..Default::default() };
        let mut now = seen.clone();
        now.members.remove(0);
        now.members.push(Member::new("c", "codex", "s3"));
        now.save_to(&path).unwrap();
        c.mailbox = Some(seen);
        mailbox_change(&path, &Id::MailboxWait(600), &c);
        mailbox_change(&path, &Id::MailboxMember(1), &c);
        mailbox_change(&path, &Id::Mailbox, &c);
        let got = Config::load_from(&path).unwrap();
        assert!(!got.enabled);
        assert_eq!(got.idle_wait_secs, 600);
        let who: Vec<_> = got.members.iter().map(|m| (m.name.as_str(), m.on)).collect();
        assert_eq!(who, [("b", false), ("c", true)], "the member the user saw, and nobody is lost");
        c.mailbox = None;
        let fresh = dir.join("new.json");
        mailbox_change(&fresh, &Id::MailKeep(7), &c);
        assert_eq!(Config::load_from(&fresh).unwrap().keep_days, 7);
        let gone = dir.join("box");
        c.mailbox = Some(Config { dir: gone.clone(), ..Config::default() });
        mailbox_change(&fresh, &Id::Mailbox, &c);
        assert!(gone.is_dir() && Config::load_from(&fresh).unwrap().enabled, "switching on makes the folder again when it was deleted");
    }

    #[test]
    fn the_ai_switches_say_what_is_not_installed() {
        let mut c = cx();
        for a in &mut c.accounts {
            a.state = if a.id == ProviderId::Cursor { AcctState::NotInstalled } else { AcctState::SignedIn };
        }
        let p = page(PageId::Providers, &c);
        assert_eq!(p.len(), 1, "one way to choose them");
        for i in &p[0].items {
            assert_eq!(i.value.is_empty(), i.id != Id::Show(ProviderId::Cursor), "{:?}", i.id);
        }
    }

    #[test]
    fn insights_rows() {
        let c = cx();
        let pages = all_pages(&c);
        assert!(pages.contains(&PageId::Insights) && pages.contains(&PageId::Unused));
        let p = page(PageId::Insights, &c);
        let ids: Vec<Id> = p.iter().flat_map(|s| s.items.iter().map(|i| i.id.clone())).collect();
        for f in [Flag::Pace, Flag::Totals, Flag::Provenance, Flag::StatusBadges, Flag::Confetti, Flag::HidePersonal] {
            assert!(ids.contains(&Id::Flag(f)), "{f:?}");
        }
        assert!(pages.contains(&PageId::Advanced));
        let adv = page(PageId::Advanced, &c);
        let ids: Vec<Id> = adv.iter().flat_map(|s| s.items.iter().map(|i| i.id.clone())).collect();
        for f in [Flag::WslLogs, Flag::QuotaCommands, Flag::StateFile, Flag::StateHttp] {
            assert!(ids.contains(&Id::Flag(f)), "{f:?}");
        }
        let Cmd::Settings(s) = &activate(&Id::Flag(Flag::HidePersonal), &c)[0] else { panic!() };
        assert!(s.hide_personal);
        let Cmd::Settings(s) = &activate(&Id::Put("UnusedAlertHours", 48.into()), &c)[0] else { panic!() };
        assert_eq!(s.unused_alert_hours, 48);
        let u = page(PageId::Unused, &c);
        assert_eq!(u[1].items.iter().filter(|i| i.kind == Kind::Check(true)).count(), 1, "24 h is the default");
    }

    #[test]
    fn views_rows() {
        let c = cx();
        let alerts = page(PageId::Alerts, &c);
        let ids: Vec<&Id> = alerts[0].items.iter().map(|i| &i.id).collect();
        let copy = ids.iter().position(|i| **i == Id::Run(vec![Cmd::CopyStats])).unwrap();
        assert_eq!(ids[copy - 1], &Id::Run(vec![Cmd::Open(Open::Usage)]));
        assert_eq!(activate(ids[copy], &c), [Cmd::CopyStats]);
        let Cmd::Settings(s) = &activate(&Id::Flag(Flag::StateHttp), &c)[0] else { panic!() };
        assert!(s.state_http && !s.state_file);
        let mut on = cx();
        on.settings.state_http = true;
        let sys = page(PageId::Advanced, &on);
        let row = sys[0].items.iter().find(|i| i.id == Id::Flag(Flag::StateHttp)).unwrap();
        assert_eq!(row.value, "127.0.0.1:47811");
        assert_eq!(row.kind, Kind::Switch(true));
    }

    #[test]
    fn look_pages_show_the_defaults() {
        let c = cx();
        let kind = |p, sec: usize, row: usize| page(p, &c)[sec].items[row].kind.clone();
        assert_eq!(page(PageId::Look, &c).len(), 3);
        assert_eq!(page(PageId::LookTheme, &c)[0].items.len(), theme::THEMES.len());
        assert_eq!(kind(PageId::LookTheme, 0, 0), Kind::Check(true), "Dark is the default");
        let size = page(PageId::LookSize, &c);
        assert!(size[0].items.iter().any(|i| i.label == "90%" && i.kind == Kind::Check(true)));
        assert_eq!(kind(PageId::LookFullscreen, 0, 1), Kind::Check(true), "Hide in full screen by default");
        for p in [PageId::LookReadout, PageId::LookText, PageId::LookFont, PageId::LookFullscreen] {
            assert!(!page(p, &c).is_empty(), "{p:?}");
        }
    }

    #[test]
    fn look_rows_change_settings() {
        let c = cx();
        let after = |id: Id| match activate(&id, &c).into_iter().next() {
            Some(Cmd::Settings(s)) => s,
            _ => panic!("expected settings"),
        };
        let set = |key, value: Value| after(Id::Put(key, value));
        assert_eq!(set("NotchTheme", "dracula".into()).theme, "dracula");
        assert_eq!(set("NotchReadout", "rings".into()).readout, Readout::Rings);
        assert_eq!(set("NotchSize", 130.into()).size_pct, 130);
        assert_eq!(set("TextScale", 125.into()).text_pct, 125);
        assert_eq!(set("UiFont", "Georgia".into()).font, "Georgia");
        assert!(after(Id::Flag(Flag::HideCapture)).hide_capture);
        assert_eq!(set("FullscreenMode", "off".into()).fullscreen, FsMode::Off);
        assert_eq!(page(PageId::LookTheme, &c)[1].items[0].id, Id::Run(vec![Cmd::CopyTheme]));
    }

    #[test]
    fn custom_theme_is_listed_once_imported() {
        let mut c = cx();
        c.settings.theme_custom = theme::export(&theme::THEMES[4].2, "My Nord");
        c.settings.theme = "custom".into();
        let themes = page(PageId::LookTheme, &c);
        let last = themes[0].items.last().unwrap();
        assert_eq!((last.label.as_str(), &last.kind), ("My Nord", &Kind::Check(true)));
        assert_eq!(theme_name(&c.settings), "My Nord");
    }

    #[test]
    fn custom_colour_is_checked_when_not_a_preset() {
        let mut c = cx();
        c.settings.panel_bg = 0x102030;
        let bg = page(PageId::Background, &c);
        assert!(bg[0].items.iter().all(|i| i.kind == Kind::Check(false)));
        assert_eq!(bg[1].items[0].kind, Kind::Check(true));
        assert_eq!(bg[1].items[0].value, "#102030");
    }
}
