//! Shared UI design tokens: surface/border/text blend weights, corner radii, spacing, type sizes.
//!
//! Surfaces are the theme background blended toward white (dark themes) or black (light themes) by the
//! weights below, so every theme keeps its own hue and only the derivation is shared. Weights were
//! consolidated from ad-hoc ratios (0.04..0.28) previously scattered through `workspace.rs`.

// --- surfaces (weight toward white/black) ---
/// Sidebar, input fields, tab bar: barely lifted from the background.
pub const SURFACE_1: f32 = 0.05;
/// Hover state of rows, tabs and buttons; panels.
pub const SURFACE_2: f32 = 0.09;
/// Selected / active rows, resting buttons.
pub const SURFACE_3: f32 = 0.15;
/// Pressed / strongly hovered buttons.
pub const SURFACE_4: f32 = 0.24;

// --- borders ---
/// Hairline between regions (sidebar edge).
pub const BORDER_SUBTLE: f32 = 0.14;
/// Outline of floating panels and control dividers.
pub const BORDER: f32 = 0.24;

// --- text (weight of the background blended into the foreground) ---
/// Secondary text. 0.3 keeps AA (>= 4.5:1) on the background for the built-in dark and light themes.
pub const TEXT_DIM: f32 = 0.3;
/// Tertiary: icons, decorative glyphs (not body text).
pub const TEXT_FAINT: f32 = 0.4;

// --- corner radii (px) ---
pub const RADIUS_SM: f32 = 4.0;
pub const RADIUS_MD: f32 = 6.0;
pub const RADIUS_LG: f32 = 8.0;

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

// --- state colors (shared by dots, badges, errors) ---
pub const STATE_OK: u32 = 0x3fb950;
pub const STATE_WARN: u32 = 0xe3b341;
pub const STATE_DANGER: u32 = 0xf14c4c;
pub const ACCENT: u32 = 0x3b8eea;

#[cfg(test)]
mod tests {
    use super::*;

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
