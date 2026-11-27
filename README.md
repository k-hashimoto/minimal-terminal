# minimal-terminal

## Build

```sh
cargo build --release   # target/release/minimal-terminal and mt-edit
scripts/bundle.sh       # builds, then creates dist/MinimalTerminal.app (ad-hoc signed)
```

`bundle.sh` generates the app icon from `icon.png` at the repo root (macOS `sips` + `iconutil`,
no extra tools), writes `Contents/Resources/AppIcon.icns` and sets `CFBundleIconFile` in
`Info.plist`. If `icon.png` is missing it prints a warning and builds without an icon.
