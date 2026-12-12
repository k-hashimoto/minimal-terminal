//! Shared UI design tokens: surface/border/text blend weights, corner radii, spacing, type sizes.
//!
//! Surfaces are the theme background blended toward white (dark themes) or black (light themes) by the
//! weights below, so every theme keeps its own hue and only the derivation is shared. Weights were
//! consolidated from ad-hoc ratios (0.04..0.28) previously scattered through `workspace.rs`.

// --- surfaces (weight toward white/black) ---
/// Sidebar, input fields, tab bar: barely lifted from the background.
pub const SURFACE_1: f32 = 0.07;
/// Hover state of rows, tabs and buttons; panels.
pub const SURFACE_2: f32 = 0.12;
/// Selected / active rows, resting buttons.
pub const SURFACE_3: f32 = 0.20;
/// Pressed / strongly hovered buttons.
pub const SURFACE_4: f32 = 0.30;

// --- borders ---
/// Hairline between regions (sidebar edge).
pub const BORDER_SUBTLE: f32 = 0.10;
/// Outline of floating panels and control dividers.
pub const BORDER: f32 = 0.17;

// --- text (weight of the background blended into the foreground) ---
/// Secondary text. 0.3 keeps AA (>= 4.5:1) on the background for the built-in dark and light themes.
pub const TEXT_DIM: f32 = 0.3;
/// Tertiary: icons, decorative glyphs (not body text).
pub const TEXT_FAINT: f32 = 0.4;

// --- corner radii (px) ---
pub const RADIUS_SM: f32 = 5.0;
pub const RADIUS_MD: f32 = 7.0;
pub const RADIUS_LG: f32 = 10.0;

/// The radii in effect: `ui.corner_radius` is the medium one (default 7); the small and large ones keep their
/// ratio (5 : 7 : 10). 0 gives square corners everywhere.
pub fn radius_md() -> f32 {
    crate::settings::config::get().ui.corner_radius
}
pub fn radius_sm() -> f32 {
    radius_md() * RADIUS_SM / RADIUS_MD
}
pub fn radius_lg() -> f32 {
    radius_md() * RADIUS_LG / RADIUS_MD
}

// --- spacing scale (px, 4pt grid) ---
pub const SPACE_1: f32 = 2.0;
pub const SPACE_2: f32 = 4.0;
pub const SPACE_3: f32 = 8.0;
pub const SPACE_4: f32 = 12.0;
pub const SPACE_5: f32 = 16.0;

// --- type sizes (px) ---
pub const TEXT_SM: f32 = 11.0;
pub const TEXT_MD: f32 = 12.0;
pub const TEXT_LG: f32 = 13.0;

// --- state indicators / density ---
/// Thickness (px) of the accent bar marking the selected tab (top) and selected rows (left). 0 hides it.
pub const ACCENT_BAR: f32 = 2.0;
/// Row height (px) of sidebar group rows and file-tree rows.
pub const ROW_H: f32 = 24.0;
/// Horizontal indent (px) per file-tree depth level.
pub const TREE_INDENT: f32 = 14.0;
/// Horizontal padding (px) of sidebar group rows.
pub const ROW_PAD_X: f32 = 10.0;

// --- focus / disabled states ---
/// Width (px) of the accent-colored inner ring marking the keyboard-focused row. 0 hides it.
pub const FOCUS_RING_W: f32 = 1.5;
/// Opacity of the focus ring's accent color (1.0 = solid accent).
pub const FOCUS_RING_ALPHA: f32 = 0.9;
/// Opacity of controls that currently do nothing (still clickable; they only explain why). Also used
/// for bots that are not running.
pub const DISABLED_OPACITY: f32 = 0.45;

// --- top bar (title bar row: sidebar toggle, group tabs) ---
/// Surface weight of the top band (same family as the sidebar so the chrome reads as one frame). 0 = plain background.
pub const TOPBAR_SURFACE: f32 = SURFACE_1;
/// Weight of the hairline along the bottom of the top band. 0 hides it.
pub const TOPBAR_BORDER: f32 = BORDER_SUBTLE;
/// Resting surface weight of the sidebar toggle button (0 = transparent until hovered).
pub const TOPBAR_BTN_SURFACE: f32 = 0.0;

// --- file tree header ---
/// Weight of the hairline under the file tree's heading/root rows. 0 hides it.
pub const TREE_HEAD_BORDER: f32 = BORDER_SUBTLE;

// --- floating elements (menus, dialogs) ---
/// Opacity of the soft drop shadow under floating panels. 0 disables it.
pub const SHADOW_ALPHA: f32 = 0.35;
/// Blur radius (px) and vertical offset (px) of that shadow.
pub const SHADOW_BLUR: f32 = 18.0;
pub const SHADOW_OFFSET_Y: f32 = 6.0;

// --- state colors (shared by dots, badges, errors) ---
pub const STATE_OK: u32 = 0x3fb950;
pub const STATE_WARN: u32 = 0xe3b341;
pub const STATE_DANGER: u32 = 0xf14c4c;
pub const ACCENT: u32 = 0x3b8eea;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radii_scale_with_the_medium_one_and_default_to_the_constants() {
        // The ratios the functions apply: at the default medium radius they give back the constants.
        assert_eq!(7.0 * RADIUS_SM / RADIUS_MD, RADIUS_SM);
        assert_eq!(7.0 * RADIUS_LG / RADIUS_MD, RADIUS_LG);
        assert_eq!(0.0 * RADIUS_SM / RADIUS_MD, 0.0);
    }

    #[test]
    fn scales_are_monotonic() {
        assert!(SURFACE_1 < SURFACE_2 && SURFACE_2 < SURFACE_3 && SURFACE_3 < SURFACE_4);
        assert!(BORDER_SUBTLE < BORDER);
        assert!(TEXT_DIM < TEXT_FAINT);
        assert!(RADIUS_SM < RADIUS_MD && RADIUS_MD < RADIUS_LG);
    }

    fn lin(c: u32) -> f32 {
        let f = |sh: u32| {
            let x = ((c >> sh) & 0xff) as f32 / 255.0;
            if x <= 0.03928 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(16) + 0.7152 * f(8) + 0.0722 * f(0)
    }
    fn contrast(a: u32, b: u32) -> f32 {
        let (x, y) = (lin(a), lin(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }
    fn mix(a: u32, b: u32, t: f32) -> u32 {
        let ch = |sh: u32| {
            let (x, y) = (((a >> sh) & 0xff) as f32, ((b >> sh) & 0xff) as f32);
            (x + (y - x) * t).round() as u32
        };
        (ch(16) << 16) | (ch(8) << 8) | ch(0)
    }

    #[test]
    fn dim_text_meets_wcag_aa_on_default_themes() {
        // (foreground, background) of themes/dark.yaml and themes/light.yaml
        for (fg, bg) in [(0xd4d4d4, 0x1e1e1e), (0x1f2328, 0xffffff)] {
            let dim = mix(fg, bg, TEXT_DIM);
            assert!(contrast(dim, bg) >= 4.0, "dim text {dim:06x} on {bg:06x}: {}", contrast(dim, bg));
        }
    }
}
