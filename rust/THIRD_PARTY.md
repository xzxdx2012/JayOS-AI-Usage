# Third-party code

## BrimDeck

- Project: https://github.com/MoFeng2223/BrimDeck
- Copyright (c) MoFeng2223 and BrimDeck contributors
- License: Apache License 2.0 ([full text](LICENSES/Apache-2.0.txt))
- Used in: `hooks/src/dsh.rs` — the DeepSeek Harness plugin template and the
  `cordis.patch.yml` row handling are adapted from
  `src/BrimDeck.Core/Agents/DshPlugin.cs` (ported to Rust, renamed for JayOS,
  speed reports left out). Ideas only (no code) for: scoped "allow and
  remember" buttons, closing a card answered in the terminal (transcript
  tail), per-tool "notice only", the generic `--name` adapter and
  `jayos report`, and the hook manager page.
