# AI Usage Tray

macOS menu bar app (Tauri v2) that totals Claude Code token usage and estimated cost.
The menu bar shows today's tokens and cost as text (e.g. `5.3M · $5.27`); click it for a
Liquid Glass popover with Today / This week / Last 30 days, a cost breakdown by token type,
and spend per model or per profile.

## Download
Grab the latest `.dmg` from the [Releases page](https://github.com/brennan-macaig/AISpend/releases),
open it and drag **AI Usage Tray** to Applications. It's a universal build (Apple Silicon + Intel).
The app isn't signed with an Apple Developer ID, so on first launch macOS will block it: open
System Settings → Privacy & Security and click **Open Anyway**, or run
`xattr -dr com.apple.quarantine "/Applications/AI Usage Tray.app"`.

## Releasing
No version bump needed: push a version tag and GitHub Actions builds the app and publishes it.

    git tag v0.2.0 && git push origin v0.2.0

The tag sets the app's version. To rebuild an existing tag, use **Run workflow** on the
Release workflow in the Actions tab.

## Setup (one time, nothing installed system-wide)
Requires Xcode Command Line Tools (`xcode-select --install`).

    ./setup.sh     # installs Rust + Tauri CLI into ./.toolchain (venv-style)
    ./dev.sh       # run it
    ./build.sh     # produces "AI Usage Tray.app"

To use the toolchain in your own shell: `source env.sh`. To uninstall: delete `.toolchain/`.

## Install
Copy `src-tauri/target/release/bundle/macos/AI Usage Tray.app` to `~/Applications`
(or `/Applications`), then add it under System Settings → General → Login Items to start at login.

## Profiles
Each profile is a Claude Code config folder; usage is read from `<folder>/projects/**/*.jsonl`.
Point Claude Code at a folder with `CLAUDE_CONFIG_DIR`, e.g.

    alias claudew='CLAUDE_CONFIG_DIR=~/.claude-work claude'
    alias claudep='CLAUDE_CONFIG_DIR=~/.claude-personal claude'

Plain `claude` writes to `~/.claude`, which shows up as the "Default" profile.
To fold one folder into another profile, give both entries the same `name` in `config.json`
(e.g. `~/.claude` and `~/.claude-personal` both as "Personal"); their usage is added together.
A message found in more than one folder is counted once, under the first profile listed.

Cowork (in the Claude desktop app) is picked up as a "Cowork" profile from
`~/Library/Application Support/Claude/local-agent-mode-sessions` and `.../claude-code-sessions`.
Those folders are searched recursively for transcripts; Cowork's `audit.jsonl` files are skipped.
The Cowork log layout isn't officially documented, so this may need adjusting if it changes.

## Config & pricing
On first run it writes `~/Library/Application Support/ai-usage-tray/config.json` with the
profiles it finds (`~/.claude-personal`, `~/.claude-work`, `~/.claude`) and per-model rates
(USD per million tokens, matched by substring of the model id; cache writes = 1.25x input,
cache reads = 0.1x input). Edit it to rename or add profiles or fix rates; changes apply on the
next refresh (every 60s). Models with no matching rate use `fallback_rate` and are flagged in the UI.

Costs are estimates at API list rates; subscription plans are billed differently.

## Notes
- The window uses macOS Liquid Glass (macOS 26+) and falls back to the standard popover blur on
  older versions. This needs Tauri's `macos-private-api`, so the app can't go on the Mac App Store.
- "Last 30 days" is rolling: today plus the 29 days before it. "This week" starts on Monday.
