//! Claude Code's plan usage (5-hour and weekly windows) for the status bar.
//!
//! The only official source of these percentages is the JSON Claude Code pipes to a `statusLine` command
//! (`rate_limits.five_hour` / `rate_limits.seven_day`, each `used_percentage` 0-100 and `resets_at` in unix
//! seconds; Pro/Max plans only, and a window can be absent). There is no daily figure, so the bar shows the
//! 5-hour window (`5h`) and the weekly one (`週`).
//!
//! `minimal-terminal usage tee` is that statusLine command: it reads the JSON on stdin, keeps only those two
//! windows in `~/.config/minimal-terminal/state/claude-usage.json` (no tokens, paths or prompts are stored) and
//! prints a one-line summary for Claude Code to show. `bot run` passes it to the claude it starts; for plain
//! sessions the user chains it into their own statusLine (docs/user). The app only reads the file.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One rate-limit window.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// Used share of the window, 0..=100.
    pub pct: f64,
    /// When the window resets (unix seconds); `None` when Claude Code did not say.
    pub resets_at: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Usage {
    pub five_hour: Option<Window>,
    pub seven_day: Option<Window>,
    /// Unix seconds of the write.
    pub updated_at: u64,
}

/// A window without `resets_at` is only trusted this long after it was written.
const NO_RESET_TRUST_SECS: u64 = 3600;
/// From this share on the bar uses `theme.attention`.
pub const HIGH_PCT: f64 = 90.0;

pub fn file() -> Option<PathBuf> {
    crate::pane::session::state_dir().map(|d| d.join("claude-usage.json"))
}

fn parse_window(v: &Value) -> Option<Window> {
    let pct = v.get("used_percentage")?.as_f64()?;
    if !pct.is_finite() {
        return None;
    }
    Some(Window { pct: pct.clamp(0.0, 100.0), resets_at: v.get("resets_at").and_then(Value::as_u64) })
}

/// The `rate_limits` of a statusLine payload; `None` when there are none (plain API key, first turn, ...).
pub fn parse_statusline(json: &str, now: u64) -> Option<Usage> {
    let v: Value = serde_json::from_str(json).ok()?;
    let rl = v.get("rate_limits")?;
    let u = Usage {
        five_hour: rl.get("five_hour").and_then(parse_window),
        seven_day: rl.get("seven_day").and_then(parse_window),
        updated_at: now,
    };
    (u.five_hour.is_some() || u.seven_day.is_some()).then_some(u)
}

impl Usage {
    fn keep(w: Option<Window>, updated_at: u64, now: u64) -> Option<Window> {
        w.filter(|w| match w.resets_at {
            Some(r) => r > now,
            None => now.saturating_sub(updated_at) <= NO_RESET_TRUST_SECS,
        })
    }

    /// Only the windows that have not expired at `now`.
    pub fn visible(&self, now: u64) -> Usage {
        Usage {
            five_hour: Self::keep(self.five_hour, self.updated_at, now),
            seven_day: Self::keep(self.seven_day, self.updated_at, now),
            updated_at: self.updated_at,
        }
    }

    /// `self` (just received) over `old`: a window the new payload lacks is kept from `old` while it is live, so
    /// several sessions writing the same file do not erase each other's windows.
    pub fn merged_over(self, old: Option<Usage>, now: u64) -> Usage {
        let old = old.map(|o| o.visible(now)).unwrap_or_default();
        Usage {
            five_hour: self.five_hour.or(old.five_hour),
            seven_day: self.seven_day.or(old.seven_day),
            updated_at: self.updated_at,
        }
    }

    /// `(label, pct)` of the live windows, 5-hour first.
    pub fn items(&self) -> Vec<(&'static str, u32)> {
        let mut out = Vec::new();
        if let Some(w) = self.five_hour {
            out.push(("5h", w.pct.round() as u32));
        }
        if let Some(w) = self.seven_day {
            out.push(("週", w.pct.round() as u32));
        }
        out
    }

    /// `5h 23%  ·  週 41%`; empty when nothing is live.
    pub fn summary(&self) -> String {
        self.items().iter().map(|(l, p)| format!("{l} {p}%")).collect::<Vec<_>>().join("  ·  ")
    }

    pub fn is_high(&self) -> bool {
        [self.five_hour, self.seven_day].into_iter().flatten().any(|w| w.pct >= HIGH_PCT)
    }
}

pub fn read(path: &Path) -> Option<Usage> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Atomic (temp file + rename) so the app never reads half a file.
pub fn write(path: &Path, u: &Usage) -> Result<(), String> {
    let dir = path.parent().ok_or("no parent directory")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = dir.join(format!(".claude-usage.json.{}", std::process::id()));
    let text = serde_json::to_string(u).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

pub const USAGE: &str = "\
usage: minimal-terminal usage tee

A Claude Code statusLine command: reads the statusLine JSON on stdin, records the 5-hour / weekly usage windows
for minimal-terminal's status bar, and prints `5h 23%  ·  週 41%` for Claude Code to show. Always exits 0.
";

pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("tee") => {
            tee();
            0
        }
        Some("help" | "--help" | "-h") => {
            print!("{USAGE}");
            0
        }
        _ => {
            eprint!("{USAGE}");
            2
        }
    }
}

/// Never fails loudly: a statusLine error would be shown inside claude.
fn tee() {
    let mut buf = String::new();
    // A payload is a few KB; bound it anyway.
    let _ = std::io::stdin().lock().take(1 << 20).read_to_string(&mut buf);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let Some(new) = parse_statusline(&buf, now) else { return };
    let merged = match file() {
        Some(path) => {
            let m = new.merged_over(read(&path), now);
            let _ = write(&path, &m);
            m
        }
        None => new,
    };
    println!("{}", merged.visible(now).summary());
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAYLOAD: &str = r#"{"model":{"id":"x"},"rate_limits":{"five_hour":{"used_percentage":23.4,"resets_at":2000},"seven_day":{"used_percentage":141,"resets_at":9000}}}"#;

    #[test]
    fn parses_both_windows_and_clamps() {
        let u = parse_statusline(PAYLOAD, 1000).unwrap();
        assert_eq!(u.five_hour, Some(Window { pct: 23.4, resets_at: Some(2000) }));
        assert_eq!(u.seven_day.unwrap().pct, 100.0);
        assert_eq!(u.summary(), "5h 23%  ·  週 100%");
        assert!(u.is_high());
    }

    #[test]
    fn absent_or_malformed_is_none() {
        assert!(parse_statusline("{}", 0).is_none());
        assert!(parse_statusline("not json", 0).is_none());
        assert!(parse_statusline(r#"{"rate_limits":{}}"#, 0).is_none());
        assert!(parse_statusline(r#"{"rate_limits":{"five_hour":{"used_percentage":"x"}}}"#, 0).is_none());
    }

    #[test]
    fn one_window_only() {
        let u = parse_statusline(r#"{"rate_limits":{"seven_day":{"used_percentage":5,"resets_at":10}}}"#, 1).unwrap();
        assert_eq!(u.summary(), "週 5%");
    }

    #[test]
    fn expired_windows_are_hidden() {
        let u = parse_statusline(PAYLOAD, 1000).unwrap();
        assert_eq!(u.visible(1999).summary(), "5h 23%  ·  週 100%");
        assert_eq!(u.visible(2000).summary(), "週 100%");
        assert_eq!(u.visible(9000).summary(), "");
    }

    #[test]
    fn window_without_reset_time_expires_after_an_hour() {
        let u = parse_statusline(r#"{"rate_limits":{"five_hour":{"used_percentage":5}}}"#, 100).unwrap();
        assert_eq!(u.visible(100 + NO_RESET_TRUST_SECS).summary(), "5h 5%");
        assert_eq!(u.visible(101 + NO_RESET_TRUST_SECS).summary(), "");
    }

    #[test]
    fn merge_keeps_live_windows_the_new_payload_lacks() {
        let old = parse_statusline(PAYLOAD, 1000).unwrap();
        let new = parse_statusline(r#"{"rate_limits":{"five_hour":{"used_percentage":50,"resets_at":2500}}}"#, 1500).unwrap();
        let m = new.merged_over(Some(old), 1500);
        assert_eq!(m.summary(), "5h 50%  ·  週 100%");
        assert_eq!(m.updated_at, 1500);
        // An expired old window is not revived.
        assert_eq!(new.merged_over(Some(old), 9500).summary(), "5h 50%");
    }

    #[test]
    fn file_roundtrip_stores_only_the_windows() {
        let dir = std::env::temp_dir().join(format!("mt-usage-{}", std::process::id()));
        let path = dir.join("claude-usage.json");
        let u = parse_statusline(PAYLOAD, 1000).unwrap();
        write(&path, &u).unwrap();
        assert_eq!(read(&path), Some(u));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("model"));
        assert!(read(&dir.join("missing.json")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
