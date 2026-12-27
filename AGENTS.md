# JayOS AI Usage - development guidelines

A Windows "notch" overlay in Rust (windows-rs, Direct2D on DirectComposition) that shows Claude, Codex,
DeepSeek Harness, Cursor, Grok and Antigravity usage, answers agent permission requests from the notch and
carries a mailbox between AI sessions. The code is in `rust/` (crates `core`, `hooks`, `app`).

## Rules
- The owner reads Chinese: write every summary, PR description and question to the owner in **Simplified Chinese**. Code, comments, commit messages, release notes, and public distribution documentation stay in English.
- Never read or print credential files (Claude `.credentials.json`, Codex `auth.json`) - tests use fixtures only.
- Every user-visible English string needs zh/ja/fr/ko entries in the tables in `rust/app/src/i18n/`. Some keys are built from pieces at run time: check before removing one.
- Run `cargo test --workspace` and `cargo clippy --workspace --all-targets` in `rust/` before you push; both must be clean.
- Test the interface offscreen (`JAYOS_OFFSCREEN=1 JAYOS_DEMO=1 JAYOS_SNAPSHOT=<dir>`), not with the owner's mouse and keyboard.
- Ask the owner before publishing anything to GitHub. Push your own branch; never push to main directly.
