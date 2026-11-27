//! YAML configuration (P0 subset).
//!
//! Lookup order: `--config <path>` > `$MINIMAL_TERMINAL_CONFIG` >
//! `~/.config/minimal-terminal/config.yaml`.
//!
//! Policy: missing file => defaults; YAML syntax error => all defaults + a
//! warning with line/column; invalid single value => that item only falls back
//! to its default + a warning; unknown keys => warning only.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        OnceLock, RwLock,
    },
};

use serde::de::DeserializeOwned;
use serde_yaml_ng::{Mapping, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeModeSetting {
    Dark,
    Light,
    System,
}

#[derive(Clone, Debug)]
pub struct FontConfig {
    pub family: String,
    pub fallback: Vec<String>,
    pub size: f32,
    /// Multiplier of the font size.
    pub line_height: f32,
}

#[derive(Clone, Debug)]
pub struct WindowConfig {
    pub columns: usize,
    pub rows: usize,
    /// Alpha applied to the theme background (0.0-1.0; 1.0 = opaque).
    pub opacity: f32,
    /// Blur what is behind the window (only effective when `opacity` < 1).
    pub blur: bool,
    pub background_image: Option<BackgroundImage>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFit {
    Cover,
    Contain,
    Stretch,
    Center,
}

#[derive(Clone, Debug)]
pub struct BackgroundImage {
    pub path: PathBuf,
    pub fit: ImageFit,
    pub opacity: f32,
}

#[derive(Clone, Debug)]
pub struct TerminalConfig {
    pub shell: Option<String>,
    pub args: Vec<String>,
    pub working_directory: Option<PathBuf>,
    pub scrollback: usize,
    pub env: HashMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct ThemeConfig {
    pub mode: ThemeModeSetting,
    pub foreground: u32,
    pub background: u32,
    pub ansi: [u32; 16],
}

/// Allowed sidebar width range (px); also used to clamp dragging.
pub const SIDEBAR_WIDTH_MIN: f32 = 140.0;
pub const SIDEBAR_WIDTH_MAX: f32 = 400.0;

#[derive(Clone, Debug)]
pub struct UiConfig {
    /// Default width of the group sidebar in px (SIDEBAR_WIDTH_MIN..=SIDEBAR_WIDTH_MAX).
    pub sidebar_width: f32,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub ui: UiConfig,
    pub font: FontConfig,
    pub window: WindowConfig,
    pub terminal: TerminalConfig,
    pub theme: ThemeConfig,
}

/// Built-in defaults: the commented example config, embedded in the binary.
/// `Config::default()` is derived from this, so the two can never drift apart.
pub const DEFAULT_CONFIG_YAML: &str = include_str!("../config.example.yaml");

/// Empty starting point that the embedded YAML is applied onto.
fn blank() -> Config {
    Config {
        ui: UiConfig { sidebar_width: 0.0 },
        font: FontConfig { family: String::new(), fallback: Vec::new(), size: 0.0, line_height: 0.0 },
        window: WindowConfig {
            columns: 0,
            rows: 0,
            opacity: 1.0,
            blur: false,
            background_image: None,
        },
        terminal: TerminalConfig {
            shell: None,
            args: Vec::new(),
            working_directory: None,
            scrollback: 0,
            env: HashMap::new(),
        },
        theme: ThemeConfig {
            mode: ThemeModeSetting::Dark,
            foreground: 0,
            background: 0,
            ansi: [0; 16],
        },
    }
}

impl Default for Config {
    fn default() -> Self {
        static DEFAULTS: OnceLock<Config> = OnceLock::new();
        DEFAULTS
            .get_or_init(|| parse_with(DEFAULT_CONFIG_YAML, "<embedded default>", blank()))
            .clone()
    }
}

/// Current config. Each installed `Config` is leaked so `get()` can hand out
/// `&'static` (a reload leaks one small struct; reloads are rare).
static CURRENT: RwLock<Option<&'static Config>> = RwLock::new(None);
/// Resolved config file path and whether it was given explicitly (CLI/env).
static SOURCE: OnceLock<Option<(PathBuf, bool)>> = OnceLock::new();
/// Number of warnings emitted so far (lets `reload` report how many it caused).
static WARN_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Global config. Falls back to defaults if `init` was never called.
pub fn get() -> &'static Config {
    if let Some(c) = *CURRENT.read().unwrap() {
        return c;
    }
    let mut w = CURRENT.write().unwrap();
    *w.get_or_insert_with(|| Box::leak(Box::new(Config::default())))
}

fn install(cfg: Config) {
    *CURRENT.write().unwrap() = Some(Box::leak(Box::new(cfg)));
}

fn resolve_path() -> Option<(PathBuf, bool)> {
    let mut cli_path = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--config" {
            match args.next() {
                Some(p) => cli_path = Some(PathBuf::from(p)),
                None => warn("--config requires a path"),
            }
        } else if let Some(p) = a.strip_prefix("--config=") {
            cli_path = Some(PathBuf::from(p));
        }
    }
    let env_path = std::env::var_os("MINIMAL_TERMINAL_CONFIG")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let explicit = cli_path.or(env_path);
    let is_explicit = explicit.is_some();
    explicit
        .or_else(|| home().map(|h| h.join(".config/minimal-terminal/config.yaml")))
        .map(|p| (p, is_explicit))
}

/// Load the config (CLI args / env / default path) and install it globally.
pub fn init() {
    let source = resolve_path();
    let _ = SOURCE.set(source.clone());
    let cfg = match source {
        Some((p, is_explicit)) => {
            if !is_explicit {
                write_default_if_missing(&p);
            }
            load(&p, is_explicit)
        }
        None => Config::default(),
    };
    install(cfg);
}

/// Modification time of the config file (for change polling).
pub fn config_mtime() -> Option<std::time::SystemTime> {
    let (p, _) = SOURCE.get()?.as_ref()?;
    std::fs::metadata(p).ok()?.modified().ok()
}

/// Path of the config file in use, creating it from the embedded defaults first
/// when it is missing (default path only). An explicit path (`--config` / env)
/// that does not exist is an `Err`; nothing is generated.
pub fn path_for_editing() -> Result<PathBuf, String> {
    let Some((path, explicit)) = SOURCE.get().cloned().flatten() else {
        return Err("no config file path".into());
    };
    if !path.exists() {
        if explicit {
            return Err(format!("config file not found: {}", path.display()));
        }
        write_default_if_missing(&path);
        if !path.exists() {
            return Err(format!("cannot create {}", path.display()));
        }
    }
    Ok(path)
}

/// Open `path` in TextEdit (`open -a TextEdit`), falling back to `open -t`.
pub fn open_in_text_editor(path: &std::path::Path) -> Result<(), String> {
    use std::process::Command;
    let run = |args: &[&str]| -> Result<(), String> {
        let out = Command::new("open")
            .args(args)
            .arg(path)
            .output()
            .map_err(|e| format!("failed to run open: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    };
    run(&["-a", "TextEdit"]).or_else(|e1| {
        eprintln!("minimal-terminal: open -a TextEdit failed ({e1}); trying open -t");
        run(&["-t"])
    })
}

pub struct ReloadOutcome {
    /// Warnings (invalid items etc.) printed to stderr during this reload.
    pub warnings: usize,
    /// Settings that changed in the file but only take effect after a restart.
    pub restart_required: Vec<&'static str>,
}

/// Re-read the config file and install it. On a read or YAML syntax error the
/// previous config stays active and `Err` describes the problem. Invalid single
/// values fall back per item (as at startup) and are counted in `warnings`.
pub fn reload() -> Result<ReloadOutcome, String> {
    let Some((path, _)) = SOURCE.get().cloned().flatten() else {
        return Err("no config file path".into());
    };
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let before = WARN_COUNT.load(Ordering::Relaxed);
    let mut new = parse_strict(&text, &path.display().to_string(), Config::default())?;
    let old = get();

    // Startup-only settings: keep the running values so state stays consistent.
    let mut restart_required = Vec::new();
    if (new.window.opacity < 1.0) != (old.window.opacity < 1.0) {
        new.window.opacity = old.window.opacity;
        restart_required.push("window.opacity (opaque <-> translucent)");
    }
    if new.window.blur != old.window.blur {
        new.window.blur = old.window.blur;
        restart_required.push("window.blur");
    }
    if (new.window.columns, new.window.rows) != (old.window.columns, old.window.rows) {
        new.window.columns = old.window.columns;
        new.window.rows = old.window.rows;
        restart_required.push("window.columns/rows");
    }
    install(new);
    Ok(ReloadOutcome {
        warnings: WARN_COUNT.load(Ordering::Relaxed) - before,
        restart_required,
    })
}

/// Write the embedded default config if nothing exists at `path` (never overwrites).
fn write_default_if_missing(path: &std::path::Path) {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(dir) {
            warn(format!("cannot create {}: {e}; using defaults", dir.display()));
            return;
        }
    }
    // create_new => atomic "only if absent"; an existing file is left untouched.
    match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut f) => match f.write_all(DEFAULT_CONFIG_YAML.as_bytes()) {
            Ok(()) => eprintln!("minimal-terminal: wrote default config to {}", path.display()),
            Err(e) => warn(format!("cannot write {}: {e}", path.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => warn(format!("cannot write default config {}: {e}", path.display())),
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn warn(msg: impl std::fmt::Display) {
    WARN_COUNT.fetch_add(1, Ordering::Relaxed);
    eprintln!("minimal-terminal: config: {msg}");
}

fn load(path: &PathBuf, explicit: bool) -> Config {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound || explicit {
                warn(format!("cannot read {}: {e}; using defaults", path.display()));
            }
            return Config::default();
        }
    };
    parse(&text, &path.display().to_string())
}

pub fn parse(text: &str, origin: &str) -> Config {
    parse_with(text, origin, Config::default())
}

fn parse_with(text: &str, origin: &str, base: Config) -> Config {
    match parse_strict(text, origin, base.clone()) {
        Ok(c) => c,
        Err(e) => {
            warn(format!("{e}; using defaults for everything"));
            base
        }
    }
}

/// Like `parse_with`, but a YAML syntax error / wrong top level is an `Err`
/// instead of silently yielding `base` (used by reload to keep the old config).
fn parse_strict(text: &str, origin: &str, base: Config) -> Result<Config, String> {
    let value: Value = serde_yaml_ng::from_str(text).map_err(|e| match e.location() {
        Some(l) => format!("{origin}:{}:{}: {e}", l.line(), l.column()),
        None => format!("{origin}: {e}"),
    })?;
    let root = match value {
        Value::Null => return Ok(base), // empty file
        Value::Mapping(m) => m,
        _ => return Err(format!("{origin}: top level must be a mapping")),
    };

    let mut cfg = base;
    check_keys(&root, "", &["font", "window", "terminal", "theme", "ui"]);
    if let Some(m) = section(&root, "font") {
        read_font(&m, &mut cfg.font);
    }
    if let Some(m) = section(&root, "ui") {
        read_ui(&m, &mut cfg.ui);
    }
    if let Some(m) = section(&root, "window") {
        read_window(&m, &mut cfg.window);
    }
    if let Some(m) = section(&root, "terminal") {
        read_terminal(&m, &mut cfg.terminal);
    }
    if let Some(m) = section(&root, "theme") {
        read_theme(&m, &mut cfg.theme);
    }
    Ok(cfg)
}

// --- helpers ---------------------------------------------------------------

fn check_keys(m: &Mapping, prefix: &str, known: &[&str]) {
    for k in m.keys() {
        match k.as_str() {
            Some(s) if known.contains(&s) => {}
            Some(s) => warn(format!("unknown key `{prefix}{s}` (ignored)")),
            None => warn(format!("non-string key under `{prefix}` (ignored)")),
        }
    }
}

fn section(m: &Mapping, key: &str) -> Option<Mapping> {
    match m.get(key)? {
        Value::Null => None,
        Value::Mapping(s) => Some(s.clone()),
        _ => {
            warn(format!("`{key}` must be a mapping; using defaults for it"));
            None
        }
    }
}

/// Deserialize `section.key` into `T`; warn and return None when invalid.
fn field<T: DeserializeOwned>(m: &Mapping, sec: &str, key: &str) -> Option<T> {
    let v = m.get(key)?;
    if v.is_null() {
        return None;
    }
    match serde_yaml_ng::from_value::<T>(v.clone()) {
        Ok(t) => Some(t),
        Err(e) => {
            warn(format!("invalid `{sec}.{key}`: {e}; using default"));
            None
        }
    }
}

fn parse_color(s: &str) -> Option<u32> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(h, 16).ok()
}

fn color_field(m: &Mapping, sec: &str, key: &str) -> Option<u32> {
    let s: String = field(m, sec, key)?;
    let c = parse_color(&s);
    if c.is_none() {
        warn(format!("invalid `{sec}.{key}`: `{s}` is not #rrggbb; using default"));
    }
    c
}

fn positive_f32(m: &Mapping, sec: &str, key: &str) -> Option<f32> {
    let v: f32 = field(m, sec, key)?;
    if v.is_finite() && v > 0.0 {
        Some(v)
    } else {
        warn(format!("invalid `{sec}.{key}`: must be > 0; using default"));
        None
    }
}

fn positive_usize(m: &Mapping, sec: &str, key: &str, max: usize) -> Option<usize> {
    let v: usize = field(m, sec, key)?;
    if v >= 1 && v <= max {
        Some(v)
    } else {
        warn(format!("invalid `{sec}.{key}`: must be 1..={max}; using default"));
        None
    }
}

fn nonempty_string(m: &Mapping, sec: &str, key: &str) -> Option<String> {
    let s: String = field(m, sec, key)?;
    if s.trim().is_empty() {
        warn(format!("invalid `{sec}.{key}`: empty; using default"));
        None
    } else {
        Some(s)
    }
}

// --- sections --------------------------------------------------------------

fn read_font(m: &Mapping, out: &mut FontConfig) {
    check_keys(m, "font.", &["family", "fallback", "size", "line_height"]);
    if let Some(v) = nonempty_string(m, "font", "family") {
        out.family = v;
    }
    if let Some(v) = field::<Vec<String>>(m, "font", "fallback") {
        out.fallback = v;
    }
    if let Some(v) = positive_f32(m, "font", "size") {
        out.size = v;
    }
    if let Some(v) = positive_f32(m, "font", "line_height") {
        out.line_height = v;
    }
}

fn unit_f32(m: &Mapping, sec: &str, key: &str) -> Option<f32> {
    let v: f32 = field(m, sec, key)?;
    if v.is_finite() && (0.0..=1.0).contains(&v) {
        Some(v)
    } else {
        warn(format!("invalid `{sec}.{key}`: must be within 0.0..=1.0; using default"));
        None
    }
}

fn expand_tilde(v: &str) -> PathBuf {
    if v == "~" {
        home().unwrap_or_else(|| PathBuf::from(v))
    } else if let (Some(rest), Some(h)) = (v.strip_prefix("~/"), home()) {
        h.join(rest)
    } else {
        PathBuf::from(v)
    }
}

fn read_ui(m: &Mapping, out: &mut UiConfig) {
    check_keys(m, "ui.", &["sidebar_width"]);
    if let Some(v) = field::<f32>(m, "ui", "sidebar_width") {
        if v.is_finite() && (SIDEBAR_WIDTH_MIN..=SIDEBAR_WIDTH_MAX).contains(&v) {
            out.sidebar_width = v;
        } else {
            warn(format!(
                "invalid `ui.sidebar_width`: must be within {SIDEBAR_WIDTH_MIN}..={SIDEBAR_WIDTH_MAX}; using default"
            ));
        }
    }
}

fn read_window(m: &Mapping, out: &mut WindowConfig) {
    check_keys(m, "window.", &["columns", "rows", "opacity", "blur", "background_image"]);
    if let Some(v) = positive_usize(m, "window", "columns", 1000) {
        out.columns = v;
    }
    if let Some(v) = positive_usize(m, "window", "rows", 1000) {
        out.rows = v;
    }
    if let Some(v) = unit_f32(m, "window", "opacity") {
        out.opacity = v;
    }
    if let Some(v) = field::<bool>(m, "window", "blur") {
        out.blur = v;
    }
    match m.get("background_image") {
        None | Some(Value::Null) => {}
        Some(Value::Mapping(bm)) => {
            check_keys(bm, "window.background_image.", &["path", "fit", "opacity"]);
            let sec = "window.background_image";
            let mut fit = ImageFit::Cover;
            if let Some(s) = field::<String>(bm, sec, "fit") {
                match s.as_str() {
                    "cover" => fit = ImageFit::Cover,
                    "contain" => fit = ImageFit::Contain,
                    "stretch" => fit = ImageFit::Stretch,
                    "center" => fit = ImageFit::Center,
                    _ => warn(format!(
                        "invalid `{sec}.fit`: `{s}` (expected cover|contain|stretch|center); using default"
                    )),
                }
            }
            let opacity = unit_f32(bm, sec, "opacity").unwrap_or(1.0);
            out.background_image = nonempty_string(bm, sec, "path").and_then(|v| {
                let p = expand_tilde(&v);
                match std::fs::File::open(&p) {
                    Ok(_) if p.is_file() => Some(BackgroundImage { path: p, fit, opacity }),
                    Ok(_) => {
                        warn(format!("invalid `{sec}.path`: {} is not a file; no background image", p.display()));
                        None
                    }
                    Err(e) => {
                        warn(format!("invalid `{sec}.path`: cannot read {}: {e}; no background image", p.display()));
                        None
                    }
                }
            });
        }
        Some(_) => warn("invalid `window.background_image`: must be a mapping; using default"),
    }
}

fn read_terminal(m: &Mapping, out: &mut TerminalConfig) {
    check_keys(
        m,
        "terminal.",
        &["shell", "args", "working_directory", "scrollback", "env"],
    );
    if let Some(v) = nonempty_string(m, "terminal", "shell") {
        out.shell = Some(v);
    }
    if let Some(v) = field::<Vec<String>>(m, "terminal", "args") {
        out.args = v;
    }
    if let Some(v) = nonempty_string(m, "terminal", "working_directory") {
        let p = if v == "~" {
            home().unwrap_or_else(|| PathBuf::from(&v))
        } else if let (Some(rest), Some(h)) = (v.strip_prefix("~/"), home()) {
            h.join(rest)
        } else {
            PathBuf::from(&v)
        };
        if p.is_dir() {
            out.working_directory = Some(p);
        } else {
            // `out` still holds the default (the home directory).
            warn(format!(
                "invalid `terminal.working_directory`: {} is not a directory; using the home directory",
                p.display()
            ));
        }
    }
    if let Some(v) = field::<usize>(m, "terminal", "scrollback") {
        if v <= 1_000_000 {
            out.scrollback = v;
        } else {
            warn("invalid `terminal.scrollback`: must be <= 1000000; using default");
        }
    }
    if let Some(env) = m.get("env").filter(|v| !v.is_null()) {
        match env {
            Value::Mapping(em) => {
                for (k, v) in em {
                    let val = match v {
                        Value::String(s) => Some(s.clone()),
                        Value::Number(n) => Some(n.to_string()),
                        Value::Bool(b) => Some(b.to_string()),
                        _ => None,
                    };
                    match (k.as_str(), val) {
                        (Some(k), Some(v)) if !k.is_empty() => {
                            out.env.insert(k.to_string(), v);
                        }
                        _ => warn(format!("invalid entry {k:?} in `terminal.env` (ignored)")),
                    }
                }
            }
            _ => warn("invalid `terminal.env`: must be a mapping of strings; using default"),
        }
    }
}

fn read_theme(m: &Mapping, out: &mut ThemeConfig) {
    check_keys(m, "theme.", &["mode", "foreground", "background", "ansi"]);
    if let Some(s) = field::<String>(m, "theme", "mode") {
        match s.as_str() {
            "dark" => out.mode = ThemeModeSetting::Dark,
            "light" => out.mode = ThemeModeSetting::Light,
            "system" => out.mode = ThemeModeSetting::System,
            _ => warn(format!(
                "invalid `theme.mode`: `{s}` (expected dark|light|system); using default"
            )),
        }
    }
    if let Some(c) = color_field(m, "theme", "foreground") {
        out.foreground = c;
    }
    if let Some(c) = color_field(m, "theme", "background") {
        out.background = c;
    }
    match m.get("ansi") {
        None | Some(Value::Null) => {}
        Some(Value::Mapping(am)) => {
            check_keys(am, "theme.ansi.", &["normal", "bright"]);
            for (key, base) in [("normal", 0usize), ("bright", 8)] {
                let Some(v) = am.get(key).filter(|v| !v.is_null()) else { continue };
                let Value::Sequence(seq) = v else {
                    warn(format!("invalid `theme.ansi.{key}`: must be a list; using default"));
                    continue;
                };
                if seq.len() > 8 {
                    warn(format!("`theme.ansi.{key}` has more than 8 entries; extras ignored"));
                }
                for (i, item) in seq.iter().take(8).enumerate() {
                    if item.is_null() {
                        continue;
                    }
                    match item.as_str().and_then(parse_color) {
                        Some(c) => out.ansi[base + i] = c,
                        None => warn(format!(
                            "invalid `theme.ansi.{key}[{i}]`: {item:?} is not #rrggbb; using default"
                        )),
                    }
                }
            }
        }
        Some(_) => warn("invalid `theme.ansi`: must be a mapping (normal/bright); using default"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_yaml_is_complete_and_valid() {
        let c = Config::default();
        assert_eq!(c.font.family, "Menlo");
        assert_eq!(c.font.fallback, vec!["Symbols Nerd Font Mono".to_string()]);
        assert_eq!((c.font.size, c.font.line_height), (11.0, 1.2));
        assert_eq!(c.ui.sidebar_width, 200.0);
        assert_eq!((c.window.columns, c.window.rows), (129, 31));
        assert_eq!((c.window.opacity, c.window.blur), (1.0, false));
        assert!(c.window.background_image.is_none());
        assert_eq!(c.terminal.working_directory, home().filter(|h| h.is_dir()));
        assert_eq!(c.terminal.scrollback, 10_000);
        assert_eq!(c.terminal.env["TERM"], "xterm-256color");
        assert_eq!(c.terminal.env["COLORTERM"], "truecolor");
        assert_eq!(c.theme.mode, ThemeModeSetting::Dark);
        assert_eq!((c.theme.foreground, c.theme.background), (0xd4d4d4, 0x1e1e1e));
        assert_eq!(c.theme.ansi[1], 0xcd3131);
        assert_eq!(c.theme.ansi[15], 0xffffff);
        assert!(c.theme.ansi[1..].iter().all(|&x| x != 0));
    }

    #[test]
    fn syntax_error_is_err_in_strict_mode() {
        assert!(parse_strict("font: [", "t", Config::default()).is_err());
        assert!(parse_strict("- a\n- b", "t", Config::default()).is_err());
        assert!(parse_strict("", "t", Config::default()).is_ok());
    }

    #[test]
    fn invalid_working_directory_falls_back_to_default() {
        let d = Config::default().terminal.working_directory;
        let c = parse("terminal:\n  working_directory: /no/such/dir/xyz\n", "t");
        assert_eq!(c.terminal.working_directory, d);
        let c = parse("terminal:\n  working_directory: /tmp\n", "t");
        assert_eq!(c.terminal.working_directory, Some(PathBuf::from("/tmp")));
    }

    #[test]
    fn sidebar_width_validation() {
        assert_eq!(parse("ui:\n  sidebar_width: 260\n", "t").ui.sidebar_width, 260.0);
        for bad in ["50", "9999", "abc", "-1"] {
            let c = parse(&format!("ui:\n  sidebar_width: {bad}\n"), "t");
            assert_eq!(c.ui.sidebar_width, 200.0, "{bad}");
        }
    }
}
