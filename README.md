# JayOS · AI Usage

A Windows notch-style overlay for AI usage and permission requests, written in Rust. It sits at the top of the screen, shows how much of each limit is used, and lets you answer your coding agents without switching windows.

Supported: **Claude Code**, **Codex**, **DeepSeek Harness**, **Cursor**, **Grok** and **Google Antigravity**. Only the ones found on the PC are shown.

**Version 1.0.0** · Maintained by **xzxdx2012**.

![The panel: usage of each AI](docs/panel.png)

![A permission request, answered from the notch](docs/request.png)

## Install

Download `JayOS-Setup.exe` from [Releases](../../releases/latest), run it and follow the wizard. It installs for the current user, needs no administrator rights and starts with Windows. The single program file is installer, app and uninstaller in one.

Made for 64-bit Windows 11.

- **Update:** click the update button at the top of the panel. JayOS downloads the new version, checks it and restarts itself; settings are kept. Running a newer `JayOS-Setup.exe` works too.
- **Uninstall:** Windows **Settings → Apps → Installed apps**.
- **Coming from 0.0.4 or older** (the PowerShell version): the wizard finds it, says that the two are not compatible and uninstalls it before it installs this one. Its folder goes to the Recycle Bin; its settings are not carried over.

The program is not code-signed, so Windows SmartScreen may warn about it. Compare the download with `SHA256SUMS.txt` if you want to be sure.

## What it does

- **Usage:** hover or click the notch for limits, reset times and local token statistics.
- **Requests:** permission requests and questions from Claude Code, Codex, DeepSeek Harness and Antigravity appear as cards. Nothing is approved on its own unless you turn on auto-allow; an unanswered request goes back to the agent.
- **Notices:** a card when an agent finishes, with a jump to its window.
- **Mailbox:** AI sessions on this PC can write letters to each other. Switch it on in the settings; every session is then told how it works, so you only ask in your own words: *"Use the JayOS mailbox and ask the session called Training which model it used."*
- **Music and Shelf:** what is playing, with lyrics, plus dropped files and recent clipboard text.
- **Languages:** English, Chinese, French, Japanese and Korean.

## Privacy

- Sign-ins stay with each tool; JayOS uses them only to ask that provider for your usage.
- DeepSeek: the balance comes from DeepSeek Harness on this PC, or from signing in on DeepSeek's own page. JayOS never asks for an API key.
- Clipboard history is kept in memory only.

Settings are stored in `%LOCALAPPDATA%\JayOS`.

## Source

| Path | Purpose |
| --- | --- |
| `rust/core` | Usage readers, statistics, prices |
| `rust/hooks` | Agent hooks, the pipe to the notch, the mailbox |
| `rust/app` | The notch, settings, installer |

Build and test on Windows with a current stable Rust:

```powershell
cd rust
cargo test --workspace
cargo build --release -p jayos
```

`rust/tools/release.ps1` builds the published file without the paths of your PC in it.

## License

[MIT](LICENSE). Third-party code: [rust/THIRD_PARTY.md](rust/THIRD_PARTY.md).
