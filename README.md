# minimal-terminal

## Build

```sh
cargo build --release   # target/release/minimal-terminal and mt-edit
scripts/bundle.sh       # builds, then creates dist/MinimalTerminal.app (ad-hoc signed)
```

`bundle.sh` also copies the app to `/Applications/MinimalTerminal.app` (skipped with a warning if
that app is running or `/Applications` isn't writable). Disable with `scripts/bundle.sh --no-install`
or `NO_INSTALL=1 scripts/bundle.sh`.

`bundle.sh` generates the app icon from `icon.png` at the repo root (macOS `sips` + `iconutil`,
no extra tools), writes `Contents/Resources/AppIcon.icns` and sets `CFBundleIconFile` in
`Info.plist`. If `icon.png` is missing it prints a warning and builds without an icon.
