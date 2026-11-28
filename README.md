# minimal-terminal

## Build

```sh
cargo build --release   # target/release/minimal-terminal and mt-edit
scripts/bundle.sh       # builds, then creates dist/MinimalTerminal.app (ad-hoc signed)
```

`bundle.sh` also copies the app to `/Applications/MinimalTerminal.app` (skipped with a warning if
that app is running or `/Applications` isn't writable). Disable with `scripts/bundle.sh --no-install`
or `NO_INSTALL=1 scripts/bundle.sh`.

`scripts/bundle-and-copy.sh` runs `bundle.sh --no-install`, then overwrites
`~/Library/Mobile Documents/com~apple~CloudDocs/minimal-terminal/minimal-terminal.app` (iCloud Drive) and
`/Applications/minimal-terminal.app` with the fresh build. The `/Applications` copy is skipped with a
warning (exit 0) if the app is running or the directory isn't writable.

`bundle.sh` generates the app icon from `icon.png` at the repo root (macOS `sips` + `iconutil`,
no extra tools), writes `Contents/Resources/AppIcon.icns` and sets `CFBundleIconFile` in
`Info.plist`. If `icon.png` is missing it prints a warning and builds without an icon.

## Claude Code skill

On first launch (when `~/.claude` exists) a terminal tab offers to install the `minimal-terminal-config`
skill, which lets Claude Code change this app's settings for you. It never overwrites a directory you
made or edited and never reinstalls one you deleted. Opt out with `ai.claude_skill.install: never`;
manual control: `minimal-terminal config skill install|uninstall|status`. See `docs/user/claude-skill.md`.
