//! Tabs, split panes and the status bar.

use gpui_kit::{
    actions, Animation, AnimationExt,
    component::{
        resizable::{h_resizable, resizable_panel, v_resizable, ResizableState},
        status_bar::StatusBar,
    },
    div, prelude::*, px, AnyElement, ElementId, MouseButton, App, Axis, Context, Entity, EntityId, FocusHandle, Focusable,
    KeyDownEvent, Window, uniform_list, ScrollStrategy, UniformListScrollHandle,
    DragMoveEvent, Bounds, WindowBounds, ElementInputHandler, EntityInputHandler, Hsla, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    UTF16Selection, Point, ScrollHandle,
    base::{ResizeHandleRenderer, ResizeHandleState},
};
use gpui_kit::base::ElementExt as _;
use std::{ops::Range, path::PathBuf, rc::Rc};

use crate::settings::config::{self, PaneBorder};
use crate::editing::editor::{self, EditorPane};
use crate::ui::filetree::{self, Nav, Row, RowKind};
use crate::pane::ipc::{self, Incoming};
use crate::pane::ipc_proto::{canon_key, Reply};
use crate::ui::openplan::{self, Dest, Waiters};
use crate::editing::largefile;
use crate::pane::prompt::{self, LineInput, SaveTarget};
use crate::pane::session;
use crate::settings::ui_tokens;
use crate::settings::startup::{Layout, SplitDir};
use crate::pane::terminal::{bg_alpha, hsla, PaneEvent, TerminalPane};

/// Height of the tab bar (shown only with 2+ tabs); the window height excludes it.
/// Linear blend of two 0xRRGGBB colors (`t` = weight of `b`).
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |sh: u32| {
        let (x, y) = (((a >> sh) & 0xff) as f32, ((b >> sh) & 0xff) as f32);
        (x + (y - x) * t).round() as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Soft drop shadow for floating panels (menus, dialogs); strength from `ui_tokens::SHADOW_*`.
fn float_shadow() -> Vec<gpui_kit::BoxShadow> {
    if ui_tokens::SHADOW_ALPHA <= 0.0 {
        return Vec::new();
    }
    vec![gpui_kit::BoxShadow {
        color: gpui_kit::hsla(0., 0., 0., ui_tokens::SHADOW_ALPHA),
        offset: gpui_kit::point(px(0.), px(ui_tokens::SHADOW_OFFSET_Y)),
        blur_radius: px(ui_tokens::SHADOW_BLUR),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// The colour surfaces (sidebar, hover, borders) are blended toward: `theme.surface_tint`, else white on a dark
/// background and black on a light one.
fn surface_towards(th: &config::ThemeConfig) -> u32 {
    th.surface_tint.unwrap_or(if luminance(th.background) < 0.5 { 0xffffff } else { 0x000000 })
}

/// Sidebar text colours `(selected, dim)`: `theme.sidebar_text` / `theme.sidebar_text_dim`, else the foreground and the
/// foreground mixed toward the background.
fn sidebar_text(th: &config::ThemeConfig) -> (u32, u32) {
    (
        th.sidebar_text.unwrap_or(th.foreground),
        th.sidebar_text_dim.unwrap_or_else(|| mix(th.foreground, th.background, ui_tokens::TEXT_DIM)),
    )
}

/// Colour of the selected-row bar and the focus ring: `theme.accent`, else the built-in blue.
fn accent_color() -> u32 {
    config::get().theme.accent.unwrap_or(ui_tokens::ACCENT)
}

/// Soft neon glow around a small element (`colour` at `alpha`, `blur` px).
fn glow(colour: Hsla, alpha: f32, blur: f32) -> Vec<gpui_kit::BoxShadow> {
    let mut c = colour;
    c.a = alpha;
    vec![gpui_kit::BoxShadow { color: c, offset: gpui_kit::point(px(0.), px(0.)), blur_radius: px(blur), spread_radius: px(0.), inset: false }]
}

/// Colour of a working agent: `theme.working`, else the built-in green.
fn working_color() -> u32 {
    config::get().theme.working.unwrap_or(ui_tokens::STATE_OK)
}

/// Accent bar for a selected row / tab (absolute, so layout is unchanged), with a neon glow.
fn accent_bar_v() -> gpui_kit::Div {
    div().absolute().left(px(2.)).top(px(5.)).bottom(px(5.)).w(px(ui_tokens::ACCENT_BAR)).rounded(px(1.)).bg(hsla(accent_color())).shadow(glow(hsla(accent_color()), 0.35, 8.))
}

/// Inner accent ring for the keyboard-focused row (absolute overlay: layout and hit area unchanged).
fn focus_ring() -> gpui_kit::Div {
    let mut c = hsla(accent_color());
    c.a = ui_tokens::FOCUS_RING_ALPHA;
    div().absolute().inset_0().rounded(px(ui_tokens::radius_sm())).border(px(ui_tokens::FOCUS_RING_W)).border_color(c)
}

/// Approximate perceived luminance, 0.0..=1.0.
fn luminance(c: u32) -> f32 {
    let (r, g, b) = ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff);
    (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0
}

/// The divider between two panes. `highlight`: a solid grey line, a little lighter while the pointer is on it.
/// `normal`: a hairline from the border tokens (theme hue, barely lifted from the background), brighter under the pointer.
fn pane_divider(highlight: bool) -> ResizeHandleRenderer {
    Rc::new(move |handle, _, _| {
        let th = &config::get().theme;
        let idle = handle.state() == ResizeHandleState::Idle;
        let color = if highlight {
            mix(th.background, th.foreground, if idle { 0.5 } else { 0.7 })
        } else {
            let towards = surface_towards(th);
            mix(th.background, towards, if idle { ui_tokens::BORDER } else { ui_tokens::SURFACE_4 })
        };
        let line = div().flex_none().bg(hsla(color));
        let line = match handle.axis() {
            Axis::Horizontal => line.w(px(1.)).h_full(),
            Axis::Vertical => line.h(px(1.)).w_full(),
        };
        Some(line.into_any_element())
    })
}

/// Shorten the file tree's root path to at most `max` chars, keeping the folder name: `~/dev/work/app` -> `…/app`.
/// Only a folder name longer than that is cut from the left.
fn shorten_root(label: &str, max: usize) -> String {
    let n = label.chars().count();
    if n <= max {
        return label.to_string();
    }
    let last = label.rsplit('/').next().unwrap_or(label);
    let short = format!("…/{last}");
    if short.chars().count() <= max {
        return short;
    }
    format!("…{}", label.chars().skip(n - (max - 1)).collect::<String>())
}

/// One Claude Code / agy session row of the sidebar's AGENTS section.
struct AgentSession {
    id: EntityId,
    /// `Group::uid` of the group the pane lives in.
    uid: u64,
    group: String,
    tab: String,
    rule: &'static crate::ui::agent_icons::IconRule,
    activity: Option<crate::ui::activity::Activity>,
}

/// The state shown for a pane: a permission prompt wins over an unseen finish, which wins over working.
fn agent_activity(waiting: bool, done: bool, working: bool) -> Option<crate::ui::activity::Activity> {
    use crate::ui::activity::Activity;
    if waiting {
        Some(Activity::Waiting)
    } else if done {
        Some(Activity::Done)
    } else if working {
        Some(Activity::Working)
    } else {
        None
    }
}

/// Words of the second line of an AGENTS row.
fn activity_text(a: Option<crate::ui::activity::Activity>) -> &'static str {
    use crate::ui::activity::Activity;
    match a {
        Some(Activity::Working) => "working",
        Some(Activity::Waiting) => "permission required",
        Some(Activity::Done) => "done · awaiting input",
        None => "idle",
    }
}

/// A foldable sidebar section heading: chevron, title, count badge (`live` = green) and an optional right-hand action.
fn section_head(
    id: &'static str,
    title: &'static str,
    count: usize,
    live: bool,
    open: bool,
    (fg_dim, hover): (Hsla, Hsla),
    action: Option<AnyElement>,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let th = &config::get().theme;
    let mut badge_bg = if live { hsla(working_color()) } else { th.surface_tint.map(hsla).unwrap_or(fg_dim) };
    badge_bg.a = 0.14;
    let badge_fg = if live { hsla(working_color()) } else { fg_dim };
    let head_fg = th.sidebar_header.map(hsla).unwrap_or(fg_dim);
    div()
        .id(id)
        .flex_none()
        .h(px(ui_tokens::ROW_H))
        .px(px(ui_tokens::ROW_PAD_X))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .text_size(px(ui_tokens::TEXT_SM))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .text_color(head_fg)
        .rounded(px(ui_tokens::radius_md()))
        .hover(|h| h.bg(hover))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| on_toggle(window, cx))
        .child(div().flex_none().w(px(10.)).child(if open { "▾" } else { "▸" }))
        .child(div().child(title))
        .child(
            div()
                .flex_none()
                .px(px(5.))
                .rounded(px(ui_tokens::radius_sm()))
                .bg(badge_bg)
                .text_color(badge_fg)
                .text_size(px(10.))
                .font_weight(gpui_kit::FontWeight::NORMAL)
                .child(count.to_string()),
        )
        .child(div().flex_1())
        .children(action)
        .into_any_element()
}

/// Hairline between sidebar sections, fading out to the right.
fn section_divider(accent: Hsla) -> gpui_kit::Div {
    let mut from = accent;
    from.a = 0.35;
    let mut to = accent;
    to.a = 0.0;
    div().flex_none().h(px(1.)).mx(px(6.)).my(px(4.)).bg(gpui_kit::linear_gradient(90., gpui_kit::linear_color_stop(from, 0.), gpui_kit::linear_color_stop(to, 1.)))
}

/// Side of the square agent icon in a group row: the 12px label's line (4/3 * 12).
const GROUP_ICON_PX: f32 = 16.0;

/// Brand colour (0xRRGGBB) of a built-in agent mark: Claude's orange, Antigravity's blue. Other rules: `None`.
fn agent_brand_color(name: &str) -> Option<u32> {
    match name {
        "claude" => Some(0xD97757),
        "antigravity" => Some(0x4285F4),
        _ => None,
    }
}

/// The icon slot of a group row (empty when no agent runs there). Single-colour SVGs take
/// the row's text colour; image files are drawn as they are.
///
/// gpui's `svg()` paints nothing unless the element itself has a `text_color` (it does not
/// inherit the parent's), so `color` is set on the svg explicitly.
fn group_icon_slot(rule: Option<&crate::ui::agent_icons::IconRule>, color: Hsla) -> gpui_kit::Div {
    use crate::ui::agent_icons::Icon;
    let slot = div().flex_none().size(px(GROUP_ICON_PX));
    let Some(rule) = rule else { return slot };
    match &rule.icon {
        Icon::Builtin(n) => slot.child(gpui_kit::svg().size_full().text_color(color).path(format!("icons/{n}.svg"))),
        Icon::File(p) if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) => {
            slot.child(gpui_kit::svg().size_full().text_color(color).path(p.display().to_string()))
        }
        Icon::File(p) => slot.child(gpui_kit::img(p.clone()).size_full()),
    }
}

/// Activity marker at the right of an AGENTS / group row. The slot is always the same size so the row does not
/// shift: working = pulsing green dot (steady under Reduce Motion), waiting for a permission = steady amber,
/// finished and waiting for input = steady `theme.attention_done` dot, idle = empty.
fn activity_dot(a: Option<crate::ui::activity::Activity>, id: impl Into<ElementId>, reduce_motion: bool, done_rgb: u32) -> AnyElement {
    use crate::ui::activity::Activity;
    let slot = div().flex_none().size(px(8.)).flex().items_center().justify_center();
    let dot = |rgb: u32| div().size(px(6.)).rounded(px(3.)).bg(gpui_kit::rgb(rgb)).shadow(glow(gpui_kit::rgb(rgb).into(), 0.7, 6.));
    let (warn, ok) = (config::get().theme.attention, working_color());
    match a {
        None => slot.into_any_element(),
        Some(Activity::Waiting) => slot.child(dot(warn)).into_any_element(),
        Some(Activity::Done) => slot.child(dot(done_rgb)).into_any_element(),
        Some(Activity::Working) if reduce_motion => slot.child(dot(ok)).into_any_element(),
        Some(Activity::Working) => slot
            .child(dot(ok).with_animation(
                id,
                Animation::new(std::time::Duration::from_millis(1200)).repeat().with_max_fps(20.0).with_easing(gpui_kit::pulsating_between(0.3, 1.0)),
                |d, v| d.opacity(v),
            ))
            .into_any_element(),
    }
}

/// Fixed status bar height (py_1 + text_xs line, no border).
pub const STATUS_BAR_HEIGHT: f32 = 24.0;
/// Border width around each pane (per side).
/// Space around a pane's content (`ui.pane_padding`).
pub fn pane_padding() -> f32 {
    config::get().ui.pane_padding
}
/// Top row under the transparent native title bar (traffic lights + sidebar toggle).
pub const TITLEBAR_INSET: f32 = 28.0;
/// Left padding of that row so the toggle sits right of the traffic lights.
const TITLEBAR_LEFT: f32 = 78.0;
/// Left padding of that row while `window.titlebar_style: hidden` (no traffic lights).
const TITLEBAR_LEFT_HIDDEN: f32 = 10.0;
/// Width of the sidebar toggle button in the top row.
const TOPBAR_TOGGLE_W: f32 = 30.0;

/// Height of the top row in effect: it also holds the tab strip (unless `ui.group_tabs` puts the groups there), so it
/// is as tall as the tab bar.
pub fn topbar_height() -> f32 {
    if config::get().ui.group_tabs { TITLEBAR_INSET } else { TITLEBAR_INSET.max(tab_bar_height()) }
}

/// Left padding of the top row in effect (`window.titlebar_style`).
fn titlebar_left() -> f32 {
    if config::get().window.titlebar_style == config::TitlebarStyle::Hidden { TITLEBAR_LEFT_HIDDEN } else { TITLEBAR_LEFT }
}
/// Width of the invisible drag handle on the sidebar's right edge.
const SIDEBAR_GRAB: f32 = 6.0;
fn tab_bar_height() -> f32 {
    config::get().ui.tab_bar_height
}
/// Pill tab strip: padding left/right and above/below the pills (the pills are centred in the bar).
const TAB_BAR_PAD_X: f32 = 8.0;
const TAB_BAR_PAD_Y: f32 = 6.0;
/// Height of one pill tab (= bar - top and bottom padding).
fn tab_height() -> f32 {
    tab_bar_height() - TAB_BAR_PAD_Y * 2.0
}
fn tab_radius() -> f32 {
    // Full pill (half the height); 0 (square) stays square.
    if ui_tokens::radius_md() <= 0.0 { 0.0 } else { tab_height() / 2.0 }
}
/// Gap between pills, and the status dot of a tab.
const TAB_GAP: f32 = 4.0;
const TAB_DOT_SIZE: f32 = 6.0;
/// Preferred / minimum tab width (tabs shrink evenly when the strip is full, like Chrome).
const TAB_MAX_WIDTH: f32 = 200.0;
const TAB_MIN_WIDTH: f32 = 56.0;
/// Tab label font size and the padding around label and close button.
const TAB_FONT_SIZE: f32 = 12.0;
const TAB_PAD_X: f32 = 12.0;
/// Inset of the accent underline of the selected pill from the pill's left/right edges.
const TAB_UNDERLINE_INSET: f32 = 12.0;
/// Close "×" button diameter.
const TAB_CLOSE_SIZE: f32 = 16.0;
/// Diameter of the round "+" button and its gap from the last tab.
const TAB_PLUS_SIZE: f32 = 28.0;
const TAB_PLUS_FONT_SIZE: f32 = 15.0;
const TAB_PLUS_GAP: f32 = 4.0;

/// Display width of `s` in half-em units: ASCII 1, anything else 2.
fn text_units(s: &str) -> usize {
    s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

/// `path` cut from the left to at most `max` units, marked with a leading "…" (cut at a `/` when one is left).
fn fit_tail(path: &str, max: usize) -> String {
    if text_units(path) <= max {
        return path.to_string();
    }
    let mut tail: Vec<char> = Vec::new();
    let mut used = 1; // the "…"
    for c in path.chars().rev() {
        let w = if c.is_ascii() { 1 } else { 2 };
        if used + w > max {
            break;
        }
        used += w;
        tail.push(c);
    }
    tail.reverse();
    let mut tail: String = tail.into_iter().collect();
    if let Some(i) = tail.find('/').filter(|i| *i > 0) {
        tail = tail[i..].to_string();
    }
    format!("…{tail}")
}

/// The shell's directory with `$HOME` shown as `~`.
fn pretty_dir(dir: &std::path::Path) -> String {
    let d = dir.display().to_string();
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && (d == h || d.starts_with(&format!("{h}/"))) => format!("~{}", &d[h.len()..]),
        _ => d,
    }
}

/// Name of a tab for the tab bar, by its `name_mode` (`max_units`: room for the directory path).
fn tab_name(t: &TabState, cx: &App, max_units: usize) -> String {
    use session::TabNameMode as M;
    let own = || t.title.clone().or_else(|| t.active.title(cx)).unwrap_or_else(|| t.active.fallback_title());
    let capped = |s: String| s.chars().take(24).collect::<String>();
    let term = match &t.active {
        Pane::Term(p) => Some(p.clone()),
        Pane::Edit(_) => None,
    };
    match t.name_mode {
        None => capped(own()),
        Some(M::Custom) => t.title.clone().filter(|x| !x.is_empty()).unwrap_or_else(|| "新しいタブ".into()),
        Some(M::Program) => {
            let procs = term.as_ref().and_then(|p| p.read(cx).probe.as_ref().map(|pr| pr.procs())).unwrap_or_default();
            let agent = config::get().ui.group_icons.iter().find(|r| r.name == "claude" && r.matches_any(&procs));
            match (agent, crate::ui::agent_icons::program_name(&procs)) {
                (Some(_), _) => "claude code".into(),
                (None, Some(n)) => capped(n),
                (None, None) => capped(own()),
            }
        }
        Some(M::Dir) => match term.and_then(|p| p.read(cx).cwd()) {
            Some(d) => fit_tail(&pretty_dir(&d), max_units),
            None => capped(own()),
        },
    }
}

/// The `ui.mascot` cat: solid rectangles on whole-pixel dots (`mascot::SCALE`), eyes in the background colour.
fn mascot_element(frame: usize, body: Hsla, eye: Hsla) -> impl IntoElement {
    use crate::ui::mascot::{runs, HEIGHT, SCALE, WIDTH};
    gpui_kit::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            // Snap the origin to a whole pixel so no dot is blurred.
            let (x0, y0) = (f32::from(bounds.origin.x).round(), f32::from(bounds.origin.y).round());
            for (ch, color) in [('#', body), ('o', eye)] {
                for (row, col, n) in runs(frame, ch) {
                    let origin = gpui_kit::point(px(x0 + col as f32 * SCALE), px(y0 + row as f32 * SCALE));
                    let size = gpui_kit::size(px(n as f32 * SCALE), px(SCALE));
                    window.paint_quad(gpui_kit::fill(gpui_kit::Bounds { origin, size }, color));
                }
            }
        },
    )
    .flex_none()
    .mx(px(8.))
    .w(px(WIDTH as f32 * SCALE))
    .h(px(HEIGHT as f32 * SCALE))
}

actions!(
    terminal,
    [
        Quit, ReloadConfig, InstallClaudeSkill, ManageBuiltinSkills, OpenConfig, NewTab, ClosePane, SplitRight, SplitDown, NextTab, PrevTab,
        NextPane, ToggleSidebar, NewGroup, NextGroup, PrevGroup, NewEditorTab, SplitEditorRight,
        SplitEditorDown, SplitEditorLeft, SplitEditorUp, ToggleFileTree, RevealInTree, PrevPane, ShowShortcuts, HideApp,
        MinimizeWindow, ToggleFullscreen, SelectTab1, SelectTab2, SelectTab3, SelectTab4,
        SelectTab5, SelectTab6, SelectTab7, SelectTab8, SelectTab9, PromptTab, ToggleMinimizePane, ToggleMaximizePane,
        FocusPaneLeft, FocusPaneRight, FocusPaneUp, FocusPaneDown,
        SelectGroup1, SelectGroup2, SelectGroup3, SelectGroup4, SelectGroup5, SelectGroup6, SelectGroup7, SelectGroup8, SelectGroup9
    ]
);

pub fn apply_theme_mode(cx: &mut App) {
    use crate::settings::config::ThemeModeSetting;
    use gpui_kit::component::theme::{Theme, ThemeMode};
    match config::get().theme.mode {
        ThemeModeSetting::Dark => Theme::change(ThemeMode::Dark, None, cx),
        ThemeModeSetting::Light => Theme::change(ThemeMode::Light, None, cx),
        ThemeModeSetting::System => Theme::sync_system_appearance(None, cx),
    }
}

/// Make the window see-through (or not) to match `window.opacity` / `window.blur`.
/// gpui-component's Root plugin paints the whole window with the opaque
/// `theme.tokens.background`, which would hide a transparent/blurred window, so
/// Root's own style (refined after the plugin's) overrides it: clear when translucent,
/// the theme background otherwise. Called at startup and after every config reload, so
/// crossing opacity 1.0 or toggling blur needs no restart.
/// Show or hide the traffic-light buttons (`window.titlebar_style`); a no-op off macOS.
pub fn apply_titlebar_style(window: &mut Window) {
    #[cfg(target_os = "macos")]
    window.set_native_titlebar_visibility(config::get().window.titlebar_style != config::TitlebarStyle::Hidden);
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}

pub fn apply_window_background(window: &mut Window, cx: &mut App) {
    apply_titlebar_style(window);
    use gpui_kit::{base::Root, Styled as _, WindowBackgroundAppearance};
    let w = config::get().window.clone();
    let translucent = w.opacity < 1.0;
    window.set_background_appearance(match (translucent, w.blur) {
        (false, _) => WindowBackgroundAppearance::Opaque,
        (true, true) => WindowBackgroundAppearance::Blurred,
        (true, false) => WindowBackgroundAppearance::Transparent,
    });
    let bg = if translucent {
        gpui_kit::hsla(0., 0., 0., 0.)
    } else {
        hsla(config::get().theme.background)
    };
    Root::update(window, cx, |root, _, cx| {
        root.style().background = Some(bg.into());
        cx.notify();
    });
}

/// Install the key bindings and menus (see `keymap`); called again after a config reload.
pub fn bind_keys(cx: &mut App) {
    crate::settings::keymap::apply(cx);
}

/// Thickness of a minimized pane's bar along a split of this axis: stacked panes (`Vertical`) fold into a
/// one-line bar, side-by-side panes (`Horizontal`) into a narrow vertical strip.
pub const BAR_HEIGHT: f32 = 22.0;
pub const BAR_WIDTH: f32 = 28.0;

fn bar_thickness(axis: Axis) -> f32 {
    match axis {
        Axis::Vertical => BAR_HEIGHT,
        Axis::Horizontal => BAR_WIDTH,
    }
}

/// What a pane shows: a terminal or an editor. Tabs, splits, focus and closing
/// treat both alike.
#[derive(Clone)]
enum Pane {
    Term(Entity<TerminalPane>),
    Edit(Entity<EditorPane>),
}

impl Pane {
    fn id(&self) -> EntityId {
        match self {
            Pane::Term(p) => p.entity_id(),
            Pane::Edit(p) => p.entity_id(),
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Pane::Term(p) => p.focus_handle(cx),
            Pane::Edit(p) => p.focus_handle(cx),
        }
    }

    fn shutdown(&self, cx: &App) {
        if let Pane::Term(p) = self {
            p.read(cx).shutdown();
        }
    }

    fn element(&self) -> AnyElement {
        match self {
            Pane::Term(p) => p.clone().into_any_element(),
            Pane::Edit(p) => p.clone().into_any_element(),
        }
    }

    /// Terminal: the shell's title. Editor: file name with the unsaved mark.
    fn title(&self, cx: &App) -> Option<String> {
        match self {
            Pane::Term(p) => p.read(cx).title.clone(),
            Pane::Edit(p) => Some(p.read(cx).display_title()),
        }
    }

    /// Title shown in a minimized bar: the shell's title, else the working directory's name.
    fn bar_title(&self, cx: &App) -> String {
        if let Some(t) = self.title(cx).filter(|t| !t.is_empty()) {
            return t;
        }
        match self {
            Pane::Term(p) => p
                .read(cx)
                .cwd()
                .and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "Terminal".into()),
            Pane::Edit(_) => "Untitled".into(),
        }
    }

    /// Glyph for the narrow strip (no room for a title).
    fn bar_icon(&self) -> &'static str {
        match self {
            Pane::Term(_) => "▸",
            Pane::Edit(_) => "✎",
        }
    }

    fn fallback_title(&self) -> String {
        match self {
            Pane::Term(_) => "新しいタブ".into(),
            Pane::Edit(_) => "Untitled".into(),
        }
    }

    fn is_dirty(&self, cx: &App) -> bool {
        matches!(self, Pane::Edit(p) if p.read(cx).is_dirty())
    }

    fn refresh_metrics(&self, window: &mut Window, cx: &mut App) {
        match self {
            Pane::Term(p) => p.update(cx, |p, cx| p.refresh_metrics(window, cx)),
            Pane::Edit(p) => p.update(cx, |p, cx| p.refresh_metrics(window, cx)),
        }
    }
}

enum Node {
    Leaf(Pane),
    Split {
        axis: Axis,
        state: Entity<ResizableState>,
        children: Vec<Node>,
        /// Initial panel sizes in px (from a startup `ratio`); empty = equal split.
        init: Vec<f32>,
    },
}

impl Node {
    fn contains(&self, id: EntityId) -> bool {
        match self {
            Node::Leaf(p) => p.id() == id,
            Node::Split { children, .. } => children.iter().any(|c| c.contains(id)),
        }
    }

    /// Some ancestor split of leaf `id` has its panes side by side (`Axis::Horizontal`).
    /// `None` when `id` is not under this node.
    fn in_side_by_side(&self, id: EntityId, above: bool) -> Option<bool> {
        match self {
            Node::Leaf(p) => (p.id() == id).then_some(above),
            Node::Split { axis, children, .. } => {
                children.iter().find_map(|c| c.in_side_by_side(id, above || *axis == Axis::Horizontal))
            }
        }
    }

    /// Size along `axis` when every leaf under this node is minimized (so the node can be a fixed-size
    /// bar region in its parent split); `None` when something is still shown.
    fn bar_extent(&self, axis: Axis, min: &std::collections::HashSet<EntityId>) -> Option<f32> {
        match self {
            Node::Leaf(p) => min.contains(&p.id()).then_some(bar_thickness(axis)),
            Node::Split { axis: a, children, .. } => {
                let ext: Option<Vec<f32>> = children.iter().map(|c| c.bar_extent(axis, min)).collect();
                let ext = ext?;
                Some(if *a == axis { ext.iter().sum() } else { ext.into_iter().fold(0.0, f32::max) })
            }
        }
    }

    /// The pane adjacent to leaf `id` in direction `dir` along `axis` (see `focus_pane_dir`).
    fn neighbour(&self, id: EntityId, axis: Axis, dir: isize, min: &std::collections::HashSet<EntityId>) -> Option<Pane> {
        let Node::Split { axis: a, children, .. } = self else { return None };
        let ci = children.iter().position(|c| c.contains(id))?;
        if let Some(p) = children[ci].neighbour(id, axis, dir, min) {
            return Some(p);
        }
        if *a != axis {
            return None;
        }
        let mut i = ci as isize + dir;
        while i >= 0 && (i as usize) < children.len() {
            if let Some(p) = children[i as usize].edge_leaf(dir, axis, min) {
                return Some(p);
            }
            i += dir;
        }
        None
    }

    /// The shown leaf at the edge of this node facing the side we come from (`dir` > 0: first one).
    fn edge_leaf(&self, dir: isize, axis: Axis, min: &std::collections::HashSet<EntityId>) -> Option<Pane> {
        match self {
            Node::Leaf(p) => (!min.contains(&p.id())).then(|| p.clone()),
            Node::Split { axis: a, children, .. } => {
                let forward = *a != axis || dir > 0;
                if forward {
                    children.iter().find_map(|c| c.edge_leaf(dir, axis, min))
                } else {
                    children.iter().rev().find_map(|c| c.edge_leaf(dir, axis, min))
                }
            }
        }
    }

    fn leaves(&self, out: &mut Vec<Pane>) {
        match self {
            Node::Leaf(p) => out.push(p.clone()),
            Node::Split { children, .. } => children.iter().for_each(|c| c.leaves(out)),
        }
    }

    /// Terminate the PTY of every pane under this node.
    fn shutdown(&self, cx: &App) {
        let mut v = Vec::new();
        self.leaves(&mut v);
        for p in v {
            p.shutdown(cx);
        }
    }

    /// Put `new` in the place of the leaf `id` (same position in the tree).
    fn replace_leaf(&mut self, id: EntityId, new: &Pane) -> bool {
        match self {
            Node::Leaf(p) if p.id() == id => {
                *p = new.clone();
                true
            }
            Node::Leaf(_) => false,
            Node::Split { children, .. } => children.iter_mut().any(|c| c.replace_leaf(id, new)),
        }
    }

    /// Exchange the places of the leaves `a` and `b` (each slot keeps its size).
    fn swap_leaves(&mut self, a: &Pane, b: &Pane) {
        match self {
            Node::Leaf(p) if p.id() == a.id() => *p = b.clone(),
            Node::Leaf(p) if p.id() == b.id() => *p = a.clone(),
            Node::Leaf(_) => {}
            Node::Split { children, .. } => children.iter_mut().for_each(|c| c.swap_leaves(a, b)),
        }
    }

    /// Replace the leaf `id` with a split containing it and `new`.
    fn split(
        &mut self,
        id: EntityId,
        axis: Axis,
        new: &Pane,
        before: bool,
        state: &Entity<ResizableState>,
    ) -> bool {
        match self {
            Node::Leaf(p) if p.id() == id => {
                let old = p.clone();
                *self = Node::Split {
                    axis,
                    state: state.clone(),
                    children: if before {
                        vec![Node::Leaf(new.clone()), Node::Leaf(old)]
                    } else {
                        vec![Node::Leaf(old), Node::Leaf(new.clone())]
                    },
                    init: Vec::new(),
                };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { children, .. } => {
                children.iter_mut().any(|c| c.split(id, axis, new, before, state))
            }
        }
    }

    /// Panel sizes (px) this split lays out with now: the measured ones, else the startup `init` ones;
    /// empty when neither is known (equal split).
    fn basis(state: &Entity<ResizableState>, init: &[f32], n: usize, cx: &App) -> Vec<f32> {
        let sizes: Vec<f32> = state.read(cx).sizes().iter().map(|s| f32::from(*s)).collect();
        if sizes.len() == n && sizes.iter().sum::<f32>() > 0.0 {
            sizes
        } else if init.len() == n {
            init.to_vec()
        } else {
            Vec::new()
        }
    }

    /// Remove the leaf `id`, collapsing splits that are left with one child. A split that loses a child keeps
    /// the other children's proportions (the freed space is shared among them in proportion to their sizes);
    /// splits that do not contain `id` are untouched. `folded`: panes shown as fixed-size bars.
    fn remove(self, id: EntityId, folded: &std::collections::HashSet<EntityId>, cx: &mut App) -> Option<Node> {
        match self {
            Node::Leaf(p) => (p.id() != id).then_some(Node::Leaf(p)),
            Node::Split {
                axis,
                state,
                children,
                init,
            } => {
                let before = children.len();
                let fixed: Vec<bool> = children.iter().map(|c| c.bar_extent(axis, folded).is_some()).collect();
                let old = Self::basis(&state, &init, before, cx);
                let mut keep = Vec::with_capacity(before);
                let mut kids: Vec<Node> = Vec::new();
                for c in children {
                    let c = c.remove(id, folded, cx);
                    keep.push(c.is_some());
                    kids.extend(c);
                }
                match kids.len() {
                    0 => None,
                    1 => kids.pop(),
                    n if n == before => Some(Node::Split { axis, init, state, children: kids }),
                    _ => Some(Node::Split {
                        axis,
                        // The panel count changed, so the old state is stale: start a new one from the sizes
                        // the remaining panels had, instead of falling back to an equal split.
                        init: if old.is_empty() { Vec::new() } else { shrink_sizes(&old, &fixed, &keep) },
                        state: cx.new(|_| ResizableState::default()),
                        children: kids,
                    }),
                }
            }
        }
    }
}

/// Sizes of the panels that remain (`keep`) after the others are closed: the space of the closed ones is
/// shared among the remaining non-`fixed` panels in proportion to their sizes. `fixed` panels (folded bars)
/// keep their size, and a closed fixed panel frees nothing (the layout fills that gap by itself).
fn shrink_sizes(old: &[f32], fixed: &[bool], keep: &[bool]) -> Vec<f32> {
    let flex = |i: usize| !fixed[i];
    let kept: f32 = (0..old.len()).filter(|&i| keep[i] && flex(i)).map(|i| old[i]).sum();
    let freed: f32 = (0..old.len()).filter(|&i| !keep[i] && flex(i)).map(|i| old[i]).sum();
    let factor = if kept > 0.0 { (kept + freed) / kept } else { 1.0 };
    (0..old.len()).filter(|&i| keep[i]).map(|i| if flex(i) { old[i] * factor } else { old[i] }).collect()
}

/// `MINIMAL_TERMINAL_DEBUG_WAITING=1`: log (stderr) what the waiting-for-permission detection sees.
fn debug_waiting() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("MINIMAL_TERMINAL_DEBUG_WAITING").is_some_and(|v| !v.is_empty() && v != "0"))
}

/// True about every 10 s (the poll runs twice a second) so the debug log shows the steady state too.
fn debug_tick() -> bool {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 20 == 0
}

/// `order` := the members of `now`, keeping the existing order and appending new ones (sorted by id so the
/// result does not depend on hash order). True when it changed.
fn sync_order<T: Copy + Eq + std::hash::Hash + Ord>(order: &mut Vec<T>, now: &std::collections::HashSet<T>) -> bool {
    let before = order.clone();
    order.retain(|x| now.contains(x));
    let mut fresh: Vec<T> = now.iter().filter(|x| !order.contains(x)).copied().collect();
    fresh.sort();
    order.extend(fresh);
    *order != before
}

/// Payload of a pane being dragged by its handle (the pane's `EntityId`).
#[derive(Clone)]
struct PaneDrag {
    id: EntityId,
}

/// Payload of a tab being dragged along the tab bar (`from` = its index in the current group).
#[derive(Clone)]
struct TabDrag {
    from: usize,
}

/// What follows the pointer while a pane (or a tab) is dragged.
struct PaneDragView(String);

impl Render for PaneDragView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let th = &config::get().theme;
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(ui_tokens::radius_md()))
            .border_1()
            .border_color(hsla(mix(th.background, th.foreground, 0.25)))
            .bg(hsla(mix(th.background, th.foreground, 0.12)))
            .text_color(hsla(th.foreground))
            .text_size(px(12.))
            .child(self.0.clone())
    }
}

/// Where a dragged pane lands on the pane under the pointer: next to it on one side, or in its place.
#[derive(Clone, Copy, PartialEq, Debug)]
enum DropZone {
    Left,
    Right,
    Top,
    Bottom,
    /// Swap the two panes.
    Center,
}

/// Zone of the point (`x`, `y`) in a `w` x `h` pane: the outer quarter nearest an edge, else the centre.
fn drop_zone(w: f32, h: f32, x: f32, y: f32) -> DropZone {
    const EDGE: f32 = 0.25;
    if w <= 0.0 || h <= 0.0 {
        return DropZone::Center;
    }
    let (nx, ny) = ((x / w).clamp(0.0, 1.0), (y / h).clamp(0.0, 1.0));
    let near = [(nx, DropZone::Left), (1.0 - nx, DropZone::Right), (ny, DropZone::Top), (1.0 - ny, DropZone::Bottom)];
    let (d, zone) = near.into_iter().fold((f32::MAX, DropZone::Center), |b, c| if c.0 < b.0 { c } else { b });
    if d < EDGE { zone } else { DropZone::Center }
}

/// Result of `Workspace::unlink_pane`.
#[derive(PartialEq)]
enum Unlink {
    NotFound,
    Done,
    /// The last group went away.
    NoGroups,
}

/// Where a dragged pane goes when it leaves its tab (see `Workspace::move_pane_to`).
#[derive(Clone, Copy, Debug)]
enum MoveTo {
    /// The tab holding this pane.
    Tab(EntityId),
    /// A new tab at the end of the current group.
    NewTab,
    /// The group with this `uid` (its active tab).
    Group(u64),
}

/// Index of the item that was at `ix` after item `from` is moved to `to` (the others shift by one).
fn reorder_index(ix: usize, from: usize, to: usize) -> usize {
    if ix == from {
        to
    } else if from < ix && ix <= to {
        ix - 1
    } else if to <= ix && ix < from {
        ix + 1
    } else {
        ix
    }
}

struct TabState {
    /// Fixed title from `startup`, or the name typed for `TabNameMode::Custom` (never replaced by the shell's OSC title).
    title: Option<String>,
    /// What the tab's name shows; None = original behaviour (see `session::Tab::name_mode`).
    name_mode: Option<session::TabNameMode>,
    root: Node,
    active: Pane,
}

/// A set of tabs; only the current group's tabs are shown in the tab bar.
struct Group {
    name: String,
    tabs: Vec<TabState>,
    active_tab: usize,
    /// Identity that survives renames, reordering and deletions of other groups (keys `side`).
    uid: u64,
    /// Sidebar fold state this group had when it was last left (`None` = never left: defaults).
    side: Option<session::SideState>,
}

/// Whose sidebar fold state the live fields (`tree_open`, ...) currently hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SideOwner {
    Group(u64),
}

/// The fold state to load when entering a tab: its saved one, else the defaults, except on the very first frame
/// (`had_prev` false) where the state the session restored stays.
fn side_to_apply(had_prev: bool, saved: Option<session::SideState>) -> Option<session::SideState> {
    match (had_prev, saved) {
        (_, Some(s)) => Some(s),
        (true, None) => Some(session::SideState::default()),
        (false, None) => None,
    }
}

fn next_group_uid() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The file tab a closing is limited to (`None` = everything inside it).
fn only_doc(closing: &Closing) -> Option<u64> {
    match closing {
        Closing::FileTab(_, doc) => Some(*doc),
        _ => None,
    }
}

/// What is being closed; unsaved editors inside it are confirmed first.
#[derive(Clone)]
enum Closing {
    Pane(EntityId),
    /// The tab containing this pane.
    Tab(EntityId),
    Group(usize),
    Quit,
    /// One file tab (its id) of an editor pane that has several.
    FileTab(EntityId, u64),
}

#[derive(Clone, Copy)]
enum OpenTarget {
    Tab,
    Right,
    Down,
    Left,
    Up,
}

enum PromptKind {
    /// Path of the file to open in a new editor pane.
    Open(OpenTarget),
    /// Save destination of an untitled buffer; `then` resumes a pending close.
    SaveAs { pane: EntityId, then: Option<Closing> },
    /// Typed name of the tab whose active pane is `pane` (double click on the tab).
    RenameTab { pane: EntityId },
}

/// The in-window mini prompt (path input). IME composition text lives in `rename_marked`.
struct PromptState {
    kind: PromptKind,
    input: LineInput,
    error: Option<String>,
    /// Existing path the user was warned about; a second Enter overwrites it.
    armed: Option<PathBuf>,
}

/// "Save / Don't save / Cancel" dialog for unsaved editors.
struct ConfirmState {
    closing: Closing,
    names: Vec<String>,
    /// Set when the dialog is about an `mt-edit` request swapping the file of `closing`'s editor.
    job: Option<Box<OpenJob>>,
}

/// "This file is XX MB. Open it?" dialog (`editor.large_file_warn_bytes`).
struct LargeState {
    path: PathBuf,
    size: u64,
    action: LargeAction,
}

/// What opening the large file continues.
enum LargeAction {
    /// The open-file prompt (new tab / split) with the path already resolved.
    Prompt(OpenTarget),
    /// An `mt-edit` / file tree request paused at this file (the first entry of `job.plans`).
    Job(Box<OpenJob>),
}

/// Reply error of a request the user cancelled (the file tree stays quiet about it).
const CANCELLED_PREFIX: &str = "not opened: cancelled";

const PROMPT_WIDTH: f32 = 560.0;

/// Approximate advance of one prompt text column (for the IME candidate window).
const PROMPT_COL_PX: f32 = 7.0;
fn prompt_top() -> f32 {
    topbar_height() + 10.0
}

/// One file of an `mt-edit` request, ready to open.
enum Plan {
    /// An editor pane already has it.
    Existing(Entity<EditorPane>, PathBuf),
    New(crate::editing::buffer::Buffer, PathBuf),
    /// Over `editor.large_file_warn_bytes` (size): not read yet; asked about when its turn comes.
    Large(PathBuf, u64),
}

/// An `mt-edit` request being served. Paused while the unsaved-changes dialog for the
/// editor to be reused is open (it is kept in `ConfirmState`).
struct OpenJob {
    plans: std::collections::VecDeque<(Plan, Option<u32>)>,
    /// The pane the next new editor is split next to (the calling pane, then each opened one).
    anchor: Option<EntityId>,
    /// Editor panes that hold the requested files (what `--wait` waits for).
    ids: Vec<(EntityId, u64)>,
    /// No file has been placed yet (only the first one may reuse an editor pane).
    first: bool,
    wait: bool,
    reply: smol::channel::Sender<Reply>,
    /// Calling tab's editor chosen for reuse while the dialog asks about its unsaved changes.
    replacing: Option<Entity<EditorPane>>,
    /// Split direction, decided at the first split of the request and kept for the rest
    /// (so a chain of files all go the same way).
    /// Axis and whether the new editor goes before (left / above) the anchor; decided once per request.
    axis: Option<(Axis, bool)>,
    /// A direction chosen explicitly (file tree context menu): the first new editor always
    /// splits that way, never reusing an editor pane, regardless of `editor.open_split`.
    forced: Option<openplan::SplitAxis>,
    /// `mt-edit --here`: the first new editor takes the calling terminal pane's place (the
    /// terminal stays alive in `Workspace::covered`). Cleared once the first file is placed.
    here: bool,
}

/// The file tree's right-click menu: the file and where the menu was opened (window coords).
struct TreeMenu {
    path: PathBuf,
    pos: Point<Pixels>,
}

/// The right-click menu of a sidebar AGENTS row: the name the row shows and where the menu was opened.
struct AgentMenu {
    name: String,
    pos: Point<Pixels>,
}

/// Height of one row of a right-click menu.
const MENU_ROW_H: f32 = 24.;

/// Height of a right-click menu besides its rows: padding and border.
const MENU_EXTRA_H: f32 = 10.;

/// One row of a right-click menu.
enum MenuRow {
    Item(&'static str, Box<dyn Fn(&mut Window, &mut App)>),
    /// A caption over the `SubItem`s that follow; not clickable.
    Heading(&'static str),
    /// An item indented one level under a `Heading`.
    SubItem(&'static str, Box<dyn Fn(&mut Window, &mut App)>),
}

/// A right-click menu at `pos` (window coords) over a full-window backdrop; a click outside it calls `on_close`.
fn context_menu(
    id: &'static str,
    pos: Point<Pixels>,
    width: f32,
    rows: Vec<MenuRow>,
    on_close: impl Fn(&mut App) + Clone + 'static,
) -> AnyElement {
    let th = &config::get().theme;
    let towards = surface_towards(th);
    let fg = hsla(th.foreground);
    let panel = hsla(mix(th.background, towards, ui_tokens::SURFACE_2));
    let edge = hsla(mix(th.background, towards, ui_tokens::BORDER));
    let hover = hsla(mix(th.background, towards, ui_tokens::SURFACE_3));
    let list = div()
        .absolute()
        .left(pos.x)
        .top(pos.y)
        .w(px(width))
        .py(px(4.))
        .rounded(px(ui_tokens::radius_md()))
        .shadow(float_shadow())
        .bg(panel)
        .border_1()
        .border_color(edge)
        .text_size(px(12.))
        .text_color(fg)
        .flex()
        .flex_col()
        .children(rows.into_iter().enumerate().map(|(i, row)| {
            let base = div().h(px(MENU_ROW_H)).px(px(10.)).flex().items_center();
            let (base, label, pick) = match row {
                MenuRow::Item(label, pick) => (base, label, pick),
                MenuRow::SubItem(label, pick) => (base.pl(px(22.)), label, pick),
                // Swallow the click so that it does not reach the backdrop and close the menu.
                MenuRow::Heading(label) => {
                    return base
                        .text_color(fg.opacity(0.55))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(label)
                        .into_any_element();
                }
            };
            base.id(ElementId::NamedInteger(id.into(), i as u64))
                .cursor_pointer()
                .hover(|h| h.bg(hover))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    pick(window, cx);
                })
                .child(label)
                .into_any_element()
        }));
    let close = on_close.clone();
    div()
        .id(id)
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .occlude()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| close(cx))
        .on_mouse_down(MouseButton::Right, move |_, _, cx| on_close(cx))
        .child(list)
        .into_any_element()
}

pub struct Workspace {
    groups: Vec<Group>,
    cur: usize,
    /// Total groups ever created (for default names).
    group_seq: usize,
    sidebar: bool,
    /// Group being renamed in the sidebar: (index, text).
    renaming: Option<(usize, String)>,
    /// IME composition text of the rename field (UTF-16 caret range inside it).
    rename_marked: Option<(String, Range<usize>)>,
    /// Sidebar width set by dragging; wins over `ui.sidebar_width` (also across reloads).
    sidebar_width: Option<f32>,
    resizing_sidebar: bool,
    focus_handle: FocusHandle,
    prompt: Option<PromptState>,
    confirm: Option<ConfirmState>,
    large: Option<LargeState>,
    tree_menu: Option<TreeMenu>,
    agent_menu: Option<AgentMenu>,
    /// Startup `editor:` files left closed for their size (reported once the layout is built).
    startup_skipped: Vec<PathBuf>,
    /// Set right before quitting so the window-close hook lets it through.
    force_quit: bool,
    /// Transient status-bar message (generation, text), e.g. reload result.
    notice: Option<(u64, String)>,
    notice_gen: u64,
    /// Pending `mt-edit --wait` requests by the editor pane they wait for.
    /// `--wait` requests by (editor pane, file tab id).
    waiters: Waiters<(EntityId, u64)>,
    /// Editor panes by last focus, most recent last (`mt-edit` reuses the latest of a tab).
    editor_mru: std::cell::RefCell<Vec<EntityId>>,
    /// Panes folded into a bar (`ToggleMinimizePane`). Their PTY / buffer keeps running; only the view is replaced.
    minimized: std::collections::HashSet<EntityId>,
    /// `mt-edit --here`: editor pane -> the terminal pane it stands in for. The shell keeps
    /// running while off screen; closing the editor puts it back (see `uncover_term`).
    covered: std::collections::HashMap<EntityId, Pane>,
    /// Maximized panes (every other pane of their tab folded), with the panes that were already folded before.
    maximized: std::collections::HashMap<EntityId, std::collections::HashSet<EntityId>>,
    /// The pane whose handle is being dragged, and the pane / zone the pointer is over.
    pane_drag: Option<EntityId>,
    pane_drop: Option<(EntityId, DropZone)>,
    /// The session last written (or restored), to skip writes when nothing changed.
    session_last: Option<session::Session>,
    /// A session write failure was already reported on stderr.
    session_err_logged: bool,
    /// What the sidebar lists (groups or the file tree).
    sidebar_mode: session::SidebarMode,
    /// Whose fold state the live fields hold (see `sync_side`); `None` until the first frame.
    side_owner: Option<SideOwner>,
    /// The Issue list screen (#206): state, and whether it replaces the tab area.
    issues: crate::github::issues_screen::IssuesState,
    issues_open: bool,
    issues_scroll: UniformListScrollHandle,
    /// GitHub repositories found behind the open directories (the `origin` lookup runs off the UI thread).
    origin_scan: crate::github::gh_repos::OriginScan,
    issue_discovered: Vec<crate::github::gh_issues::RepoId>,
    /// The Issue detail / edit screen (#207) bound to the issue it was opened with, and its body editor (edit mode).
    detail: Option<crate::github::issue_detail::DetailState>,
    detail_body: Option<Entity<EditorPane>>,
    /// The sidebar's FILE TREE section is unfolded (memory only).
    tree_open: bool,
    /// Dotfile visibility toggled from the tree (memory only); wins over `filetree.show_hidden`
    /// until that setting is changed in the config.
    tree_hidden: Option<bool>,
    /// `filetree.show_hidden` as last seen, to tell when a reload changed it.
    tree_cfg_hidden: bool,
    /// Frame of the `ui.mascot` cat (`mascot::REST` except for a moment during a blink / tail flick).
    mascot_frame: usize,
    /// Terminal panes (of normal groups) whose screen shows a Claude Code permission prompt; refreshed by the poller.
    attention_panes: std::collections::HashSet<EntityId>,
    /// Terminal panes of normal groups whose claude finished a turn and was not looked at since (`ui.notify_on_done`).
    done_panes: std::collections::HashSet<EntityId>,
    /// Terminal panes where Claude Code is generating now (screen-detected; drives the sidebar's AGENTS state).
    working_panes: std::collections::HashSet<EntityId>,
    /// The sidebar's GROUPS / AGENTS sections are unfolded (memory only).
    groups_open: bool,
    agents_open: bool,
    /// `ui.show_tab_meta`: branch / foreground command per group (key: `Group::uid`), refreshed by `watch_agents`.
    tab_meta: std::collections::HashMap<u64, crate::ui::tab_meta::TabMeta>,
    /// Working -> stopped transitions of those panes, from the screen.
    done_detector: crate::ui::agent_icons::DoneDetector<EntityId>,
    /// Every pane waiting for a permission (normal + bot), oldest first: the sidebar's bottom list (issue #51).
    waiting_order: Vec<EntityId>,
    /// Last read `claude-usage.json` (raw, expiry applied when shown) and the mtime it came from.
    usage: Option<(crate::ui::usage::Usage, Option<std::time::SystemTime>)>,
    /// What the status bar shows (`usage.visible(now)`): (label, percent) items and whether any is high.
    usage_shown: (Vec<(&'static str, u32)>, bool),
    /// Status bar clock text (`HH:MM`, empty when off); recomputed on the poll tick.
    clock_shown: String,
    tree: filetree::Tree,
    /// `tree.rows()` of the last change (rebuilt lazily; `None` = stale).
    tree_rows: Option<Rc<Vec<Row>>>,
    /// Git status of the tree's files (fetched on a worker thread).
    git: Rc<crate::ui::gitstatus::GitStatus>,
    git_watch: crate::ui::gitstatus::GitWatcher,
    tree_focus: FocusHandle,
    tree_scroll: UniformListScrollHandle,
    /// `ui.group_tabs`: scroll of the tab strip, the group it was last scrolled to show, and where the tab being
    /// renamed was painted (window coordinates; places the IME window).
    gtab_scroll: ScrollHandle,
    /// Scroll of the sidebar's AGENTS rows (they scroll inside a capped area when there are many).
    agents_scroll: ScrollHandle,
    gtab_seen: std::cell::Cell<Option<usize>>,
    gtab_rename_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let startup = config::get().startup.clone();
        let default_startup = config::get().startup_is_default;
        let mut this = Self {
            groups: vec![Group {
                name: "Group 1".into(),
                tabs: Vec::new(),
                active_tab: 0,
                uid: next_group_uid(),
                side: None,
            }],
            cur: 0,
            group_seq: 1,
            sidebar: false,
            renaming: None,
            rename_marked: None,
            sidebar_width: None,
            resizing_sidebar: false,
            focus_handle: cx.focus_handle(),
            prompt: None,
            confirm: None,
            large: None,
            tree_menu: None,
            agent_menu: None,
            startup_skipped: Vec::new(),
            force_quit: false,
            notice: None,
            notice_gen: 0,
            waiters: Waiters::default(),
            editor_mru: Default::default(),
            minimized: Default::default(),
            covered: Default::default(),
            maximized: Default::default(),
            pane_drag: None,
            pane_drop: None,
            session_last: None,
            session_err_logged: false,
            sidebar_mode: session::SidebarMode::Groups,
            side_owner: None,
            issues: crate::github::issues_screen::IssuesState::new(crate::github::gh_issues::GhClient::with_real_gh()),
            issues_open: false,
            issues_scroll: UniformListScrollHandle::default(),
            origin_scan: crate::github::gh_repos::OriginScan::with_git(),
            issue_discovered: Vec::new(),
            detail: None,
            detail_body: None,
            tree_open: true,
            tree_hidden: None,
            tree_cfg_hidden: config::get().filetree.show_hidden,
            mascot_frame: crate::ui::mascot::REST,
            attention_panes: Default::default(),
            done_panes: Default::default(),
            working_panes: Default::default(),
            groups_open: true,
            agents_open: true,
            tab_meta: Default::default(),
            done_detector: Default::default(),
            waiting_order: Vec::new(),
            usage: None,
            usage_shown: Default::default(),
            clock_shown: String::new(),
            tree: filetree::Tree::new(PathBuf::from("/"), Self::tree_opts(None)),
            tree_rows: None,
            git: Rc::default(),
            git_watch: Default::default(),
            tree_focus: cx.focus_handle(),
            tree_scroll: UniformListScrollHandle::default(),
            gtab_scroll: ScrollHandle::new(),
            agents_scroll: ScrollHandle::new(),
            gtab_seen: Default::default(),
            gtab_rename_bounds: Default::default(),
        };
        match startup {
            // An explicit `startup:` wins over the saved session.
            Some(s) if !default_startup => this.build_startup(&s, window, cx),
            // Otherwise a saved session wins; the embedded default layout only fills in when
            // there is nothing to restore (first launch, `session.restore: false`, bad file).
            other => {
                if !this.restore_session(window, cx) {
                    match other {
                        Some(s) => this.build_startup(&s, window, cx),
                        None => this.new_tab(window, cx),
                    }
                }
            }
        }
        let root = this.compute_root(cx);
        this.tree.set_root(root);
        this.watch_tree(window, cx);
        this.watch_mascot(window, cx);
        this.watch_config(window, cx);
        this.watch_agents(window, cx);
        this.watch_issues(window, cx);
        this.watch_files(window, cx);
        this.watch_session(window, cx);
        this.watch_ipc(window, cx);
        // Shortly after the window is up (the restored/startup layout exists by then).
        cx.spawn_in(window, async move |this, cx| {
            smol::Timer::after(std::time::Duration::from_millis(1200)).await;
            let _ = this.update_in(cx, |this, window, cx| this.claude_skill_at_launch(window, cx));
        })
        .detach();
        // The red close button goes through the same unsaved-changes check as Cmd+Q.
        let me = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            me.update(cx, |ws, cx| ws.allow_window_close(window, cx)).unwrap_or(true)
        });
        this
    }

    fn set_notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice_gen += 1;
        let id = self.notice_gen;
        self.notice = Some((id, text));
        cx.notify();
        cx.spawn(async move |this, cx| {
            smol::Timer::after(std::time::Duration::from_secs(6)).await;
            let _ = this.update(cx, |this, cx| {
                if this.notice.as_ref().is_some_and(|(g, _)| *g == id) {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Re-read config.yaml. On failure the previous config stays active.
    fn reload_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match config::reload() {
            Ok(o) => {
                apply_theme_mode(cx);
                apply_window_background(window, cx);
                // Drops the old bindings and installs the new ones (+ menu hints).
                crate::settings::keymap::apply(cx);
                self.apply_filetree_config();
                let mut panes = Vec::new();
                for t in self.groups.iter().flat_map(|g| &g.tabs) {
                    t.root.leaves(&mut panes);
                }
                for p in panes {
                    p.refresh_metrics(window, cx);
                }
                let mut msg = String::from("Config reloaded");
                if o.warnings > 0 {
                    msg += &format!(" ({} warning(s), see stderr)", o.warnings);
                }
                if !o.restart_required.is_empty() {
                    let r = o.restart_required.join(", ");
                    eprintln!("minimal-terminal: config: restart required for: {r}");
                    msg += &format!(" - restart required: {r}");
                }
                self.set_notice(msg, cx);
            }
            Err(e) => {
                eprintln!("minimal-terminal: config reload failed: {e}; keeping previous config");
                self.set_notice(format!("Config reload failed (kept previous): {e}"), cx);
            }
        }
    }

    /// Write the effective shortcut list next to the generated docs and open it in an editor pane.
    fn show_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = config::home().map(|h| h.join(".config/minimal-terminal/docs")) else {
            return self.set_notice("Cannot show shortcuts: no home directory".into(), cx);
        };
        let path = dir.join("shortcuts.md");
        let text = crate::settings::keymap::cheat_sheet(&config::get().keybindings);
        let res = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, text));
        match res {
            Ok(()) => self.tree_open(path, window, cx),
            Err(e) => self.set_notice(format!("Cannot write {}: {e}", path.display()), cx),
        }
    }

    /// Open the config YAML in the built-in editor (an already open tab is just revealed). Saving
    /// there changes the file's mtime, which `watch_config` picks up and reloads.
    fn open_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match config::path_for_editing() {
            Ok(p) => self.tree_open(p, window, cx),
            Err(e) => {
                eprintln!("minimal-terminal: open config failed: {e}");
                self.set_notice(format!("Cannot open config: {e}"), cx);
            }
        }
    }

    /// Open a new tab that runs the Claude Code skill installer script (interactive; see
    /// skills/install.sh). The script is the pane's process, not typed into a shell, so it does not
    /// show up in the shell history; the tab closes when the script ends.
    fn run_skill_installer(&mut self, skill: &'static str, manual: bool, window: &mut Window, cx: &mut Context<Self>) {
        use crate::skills::claude_skill as cs;
        let Some(env) = cs::Env::for_skill(skill) else { return };
        let script = match cs::write_script(&env) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("minimal-terminal: claude skill: {e}");
                if manual {
                    self.set_notice(format!("Cannot start the installer: {e}"), cx);
                }
                return;
            }
        };
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "minimal-terminal".into());
        let mut args = vec![script.display().to_string(), "--skill".into(), skill.into()];
        if manual {
            args.push("--manual".into());
        }
        let pane = cx.new(|cx| TerminalPane::new_program(window, cx, "/bin/sh".into(), args, vec![("MINIMAL_TERMINAL_BIN".into(), exe)]));
        cx.subscribe_in(&pane, window, |this, p, ev, window, cx| this.on_pane_event(Pane::Term(p.clone()), ev, window, cx)).detach();
        self.new_tab_with(Pane::Term(pane), window, cx);
    }

    /// Menu "Manage Built-in Skills…": the checkbox list (skills/builtin-skills.sh) in a new terminal tab. It only
    /// calls `minimal-terminal skills ...`, which does the copying (builtin_skills.rs).
    fn manage_builtin_skills(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(env) = crate::skills::builtin_skills::Env::from_process() else { return };
        let script = match crate::skills::builtin_skills::write_script(&env) {
            Ok(p) => p,
            Err(e) => return self.set_notice(format!("Cannot start the skills manager: {e}"), cx),
        };
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "minimal-terminal".into());
        let pane = cx.new(|cx| TerminalPane::new_program(window, cx, "/bin/sh".into(), vec![script.display().to_string()], vec![("MINIMAL_TERMINAL_BIN".into(), exe)]));
        cx.subscribe_in(&pane, window, |this, p, ev, window, cx| this.on_pane_event(Pane::Term(p.clone()), ev, window, cx)).detach();
        self.new_tab_with(Pane::Term(pane), window, cx);
    }

    /// At launch: install / update the Claude Code skill as `ai.claude_skill.install` and the recorded
    /// state say (`claude_skill::decide`). Only `ask` shows anything (the installer tab).
    fn claude_skill_at_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::skills::claude_skill as cs;
        let mode = config::get().ai.claude_skill_install;
        if mode == cs::InstallMode::Never {
            return;
        }
        // Each skill is decided on its own (own mark / answer); `ask` opens one installer tab per skill.
        for &name in cs::SKILLS {
            let (Some(env), Some(files)) = (cs::Env::for_skill(name), cs::files_of(name)) else { continue };
            let st = cs::load_state(&env);
            let plan = cs::decide(mode, &cs::probe(&env, &st, files), &st, cs::now_secs());
            match plan {
                cs::Plan::Nothing => {}
                cs::Plan::Installer => self.run_skill_installer(name, false, window, cx),
                cs::Plan::Install | cs::Plan::Update => match cs::run_plan(plan, &env, files) {
                    Ok(_) => eprintln!("minimal-terminal: claude skill: {plan:?} done: {}", env.skill_dir().display()),
                    Err(e) => eprintln!("minimal-terminal: warning: claude skill {name}: {e}; continuing"),
                },
            }
        }
    }

    /// Auto-reload: poll the file's mtime; reload once it has been stable for
    /// one tick (debounce). A half-written/broken file just fails and keeps the old config.
    fn watch_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let mut last = config::config_mtime();
            let mut pending = None;
            loop {
                smol::Timer::after(std::time::Duration::from_millis(500)).await;
                if this.update(cx, |this, cx| this.poll_state(cx)).is_err() {
                    break;
                }
                let m = config::config_mtime();
                if m == last {
                    pending = None;
                    continue;
                }
                if pending != Some(m) {
                    pending = Some(m);
                    continue;
                }
                last = m;
                pending = None;
                if this
                    .update_in(cx, |this, window, cx| this.reload_config(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// Poll the foreground process of every terminal pane (about once a second, off the UI
    /// thread) so the sidebar can show which agent CLI runs in a group. Only while the group
    /// list is visible and `ui.show_group_icons` or `ui.show_tab_meta` is on (the latter also reads each group's
    /// git branch there).
    fn watch_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                smol::Timer::after(std::time::Duration::from_secs(1)).await;
                let probes = match this.update(cx, |this, cx| {
                    let list_visible = config::get().ui.group_tabs || (this.sidebar && this.sidebar_mode == session::SidebarMode::Groups);
                    let ui = &config::get().ui;
                    if !list_visible || !(ui.show_group_icons || ui.show_tab_meta || ui.show_agent_sessions) {
                        if !this.tab_meta.is_empty() {
                            this.tab_meta.clear();
                        }
                        return (Vec::new(), Vec::new());
                    }
                    // One terminal per group stands for it: the active tab's active pane, else any terminal there.
                    let mut reps = Vec::new();
                    if ui.show_tab_meta {
                        for g in this.groups.iter() {
                            let Some(t) = g.tabs.get(g.active_tab) else { continue };
                            let mut leaves = vec![t.active.clone()];
                            t.root.leaves(&mut leaves);
                            if let Some(Pane::Term(p)) = leaves.into_iter().find(|l| matches!(l, Pane::Term(_))) {
                                let p = p.read(cx);
                                if let Some(probe) = p.probe.clone() {
                                    reps.push((g.uid, p.shell_pid(), probe));
                                }
                            }
                        }
                    }
                    let mut v = Vec::new();
                    for t in this.groups.iter().flat_map(|g| &g.tabs) {
                        let mut leaves = Vec::new();
                        t.root.leaves(&mut leaves);
                        for l in leaves {
                            if let Pane::Term(p) = l {
                                v.extend(p.read(cx).probe.clone());
                            }
                        }
                    }
                    (v, reps)
                }) {
                    Ok(v) => v,
                    Err(_) => break,
                };
                let (probes, reps) = probes;
                if probes.is_empty() {
                    continue;
                }
                // All blocking work (process list, cwd, `.git/HEAD`) runs here, off the UI thread.
                let (scanned, metas) = cx
                    .background_executor()
                    .spawn(async move {
                        let scanned = probes.into_iter().map(|p| { let r = p.scan(); (p, r) }).collect::<Vec<_>>();
                        let metas = reps
                            .into_iter()
                            .map(|(uid, pid, probe)| {
                                let procs = scanned.iter().find(|(p, _)| std::sync::Arc::ptr_eq(p, &probe)).map(|(_, r)| r.as_slice()).unwrap_or(&[]);
                                let meta = crate::ui::tab_meta::TabMeta {
                                    branch: crate::pane::terminal::shell_cwd(pid).and_then(|d| crate::ui::tab_meta::git_branch(&d)),
                                    command: crate::ui::tab_meta::foreground_command(procs),
                                };
                                (uid, meta)
                            })
                            .collect::<std::collections::HashMap<_, _>>();
                        (scanned, metas)
                    })
                    .await;
                let mut changed = scanned.into_iter().fold(false, |c, (p, r)| p.store(r) | c);
                let Ok(meta_changed) = this.update(cx, |this, _| {
                    let on = config::get().ui.show_tab_meta;
                    let new = if on { metas } else { Default::default() };
                    if this.tab_meta == new {
                        return false;
                    }
                    this.tab_meta = new;
                    true
                }) else {
                    break;
                };
                changed |= meta_changed;
                if changed && this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// The agent rule running in group `g`: terminal panes in priority order (the active
    /// tab's active pane first), the first one with a match decides.
    fn group_agent(&self, g: &Group, cx: &App) -> Option<&'static crate::ui::agent_icons::IconRule> {
        let mut panes = Vec::new();
        let order = std::iter::once(g.active_tab).chain((0..g.tabs.len()).filter(|i| *i != g.active_tab));
        for ti in order {
            let Some(t) = g.tabs.get(ti) else { continue };
            let mut leaves = Vec::new();
            t.root.leaves(&mut leaves);
            let active = t.active.id();
            leaves.sort_by_key(|l| l.id() != active);
            for l in leaves {
                if let Pane::Term(p) = l {
                    if let Some(pr) = &p.read(cx).probe {
                        panes.push(pr.procs());
                    }
                }
            }
        }
        crate::ui::agent_icons::pick(&config::get().ui.group_icons, &panes)
    }

    /// Claude Code / Antigravity sessions in every tab of every normal group: `(pane id, label, agent rule)`.
    /// A pane counts when a foreground process matches the `claude` / `antigravity` rules of `ui.group_icons`.
    fn agent_sessions(&self, cx: &App) -> Vec<AgentSession> {
        let rules: Vec<&'static crate::ui::agent_icons::IconRule> =
            config::get().ui.group_icons.iter().filter(|r| matches!(r.name.as_str(), "claude" | "antigravity")).collect();
        let mut out = Vec::new();
        for g in self.groups.iter() {
            for t in &g.tabs {
                let mut leaves = Vec::new();
                t.root.leaves(&mut leaves);
                for l in leaves {
                    let Pane::Term(p) = &l else { continue };
                    let Some(pr) = &p.read(cx).probe else { continue };
                    let procs = pr.procs();
                    let Some(rule) = rules.iter().copied().find(|r| r.matches_any(&procs)) else { continue };
                    let tab = t.title.clone().filter(|x| !x.is_empty()).unwrap_or_else(|| l.bar_title(cx));
                    let id = l.id();
                    // Only Claude Code's screen is read, so other agents (agy) have no state.
                    let activity = (rule.name == "claude")
                        .then(|| agent_activity(self.attention_panes.contains(&id), self.done_panes.contains(&id), self.working_panes.contains(&id)))
                        .flatten();
                    out.push(AgentSession { id, uid: g.uid, group: g.name.clone(), tab, rule, activity });
                }
            }
        }
        out
    }

    /// Estimated pane area, used only to turn ratios into initial panel sizes.
    fn estimated_area(window: &Window) -> (f32, f32) {
        let cfg = config::get();
        if session::WINDOW_RESTORED.load(std::sync::atomic::Ordering::Relaxed) {
            // The window has the restored size, not columns x rows: use what is really there.
            let b = window.bounds().size;
            let (w, h) = (f32::from(b.width), f32::from(b.height));
            if w > 0.0 && h > 0.0 {
                return (
                    (w - pane_padding() * 2.0).max(1.0),
                    (h - topbar_height() - STATUS_BAR_HEIGHT - pane_padding() * 2.0).max(1.0),
                );
            }
        }
        let cell = (f32::from(crate::pane::terminal::cell_width(window)), f32::from(crate::pane::terminal::line_height()));
        (cfg.window.columns as f32 * cell.0, cfg.window.rows as f32 * cell.1)
    }

    // ---- editors on disk ---------------------------------------------------------

    /// Check every editor's file for external changes (about once a second, and when
    /// the window comes back to the front).
    fn watch_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                smol::Timer::after(std::time::Duration::from_secs(1)).await;
                if this.update_in(cx, |this, _, cx| this.poll_files(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.poll_files(cx);
            }
        })
        .detach();
    }

    fn poll_files(&mut self, cx: &mut Context<Self>) {
        for p in self.all_panes() {
            if let Pane::Edit(e) = p {
                e.update(cx, |e, cx| e.poll_external(cx));
            }
        }
    }

    // ---- session save / restore ----------------------------------------------------

    fn snapshot(&self, window: &Window, cx: &App) -> session::Session {
        let active_group = self.cur;
        let live_side = self.live_side();
        let groups = self
            .groups
            .iter()
            
            .map(|g| session::Group {
                name: g.name.clone(),
                active_tab: g.active_tab,
                side: if self.side_owner == Some(SideOwner::Group(g.uid)) { Some(live_side.clone()) } else { g.side.clone() },
                tabs: g
                    .tabs
                    .iter()
                    .map(|t| {
                        let mut leaves = Vec::new();
                        t.root.leaves(&mut leaves);
                        session::Tab {
                            title: t.title.clone(),
                            name_mode: t.name_mode,
                            active_pane: leaves.iter().position(|p| p.id() == t.active.id()).unwrap_or(0),
                            layout: self.node_state(&t.root, cx),
                        }
                    })
                    .collect(),
            })
            .collect();
        session::Session {
            version: session::VERSION,
            active_group,
            sidebar: self.sidebar_mode,
            sidebar_open: Some(self.sidebar),
            sidebar_width: self.sidebar_width,
            window: config::get().session.restore_window.then(|| Self::window_state(window)),
            filetree_expanded: self.tree.expanded_paths(),
            github_repo: self.issues.repos.selected_string(),
            github_repos: self.issues.added.iter().map(|r| r.to_string()).collect(),
            groups,
        }
    }

    /// Size / position / maximized state of the window (the restore bounds while maximized
    /// or fullscreen). Written through the debounced session save, never on every resize.
    fn window_state(window: &Window) -> session::WindowState {
        use session::WindowMode;
        let (mode, b) = match window.window_bounds() {
            WindowBounds::Windowed(b) => (WindowMode::Windowed, b),
            WindowBounds::Maximized(b) => (WindowMode::Maximized, b),
            WindowBounds::Fullscreen(b) => (WindowMode::Fullscreen, b),
        };
        // whole pixels: sub-pixel jitter must not look like a change
        let r = |p: gpui_kit::Pixels| f32::from(p).round();
        session::WindowState {
            width: r(b.size.width),
            height: r(b.size.height),
            x: Some(r(b.origin.x)),
            y: Some(r(b.origin.y)),
            mode,
        }
    }

    fn node_state(&self, n: &Node, cx: &App) -> session::Node {
        match n {
            Node::Leaf(Pane::Term(t)) => {
                let term = t.read(cx);
                // A Claude Code session running in this pane is resumed at restore.
                let claude = config::get().session.resume_claude
                    .then(|| term.probe.as_ref().zip(config::home()))
                    .flatten()
                    .and_then(|(p, home)| crate::ui::agent_icons::claude_session(&p.scan(), &home));
                match claude {
                    Some((id, cwd)) => session::Node::Terminal { cwd: Some(cwd), claude_session: Some(id) },
                    None => session::Node::Terminal { cwd: term.cwd(), claude_session: None },
                }
            }
            Node::Leaf(Pane::Edit(e)) => {
                let (tabs, active) = e.read(cx).tab_states();
                session::Node::editor_tabs(tabs, active)
            }
            Node::Split { axis, state, children, init } => {
                let basis = Node::basis(state, init, children.len(), cx);
                session::Node::Split {
                    dir: if *axis == Axis::Horizontal { session::Dir::Right } else { session::Dir::Down },
                    ratios: session::normalize_ratios(&basis, children.len()),
                    children: children.iter().map(|c| self.node_state(c, cx)).collect(),
                }
            }
        }
    }

    /// Write the session file when it differs from the last write (or `force`).
    fn save_session(&mut self, force: bool, window: &Window, cx: &App) {
        if !session::enabled() {
            return;
        }
        let Some(path) = session::session_path() else { return };
        let snap = self.snapshot(window, cx);
        if !force && self.session_last.as_ref() == Some(&snap) {
            return;
        }
        match session::write_atomic(&path, &snap) {
            Ok(()) => {
                self.session_last = Some(snap);
                self.session_err_logged = false;
            }
            Err(e) => {
                if !self.session_err_logged {
                    eprintln!("minimal-terminal: session: cannot write {}: {e}", path.display());
                }
                self.session_err_logged = true;
            }
        }
    }

    /// While the state changes, write it at most every `session.save_interval_secs`.
    fn watch_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let secs = config::get().session.save_interval_secs.max(1);
                smol::Timer::after(std::time::Duration::from_secs(secs)).await;
                if this.update_in(cx, |this, window, cx| this.save_session(false, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Rebuild the last session. `false` = nothing restored (disabled, no file, or a
    /// broken one: warned about) and the caller starts normally.
    fn restore_session(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !session::enabled() {
            return false;
        }
        let Some(path) = session::session_path() else { return false };
        let mut s = match session::read(&path) {
            Ok(Some(s)) => s,
            Ok(None) => return false,
            Err(e) => {
                // Keep the unusable file (it may belong to a newer version) before it gets overwritten.
                let bad = path.with_extension("json.bad");
                let kept = std::fs::rename(&path, &bad).is_ok();
                eprintln!(
                    "minimal-terminal: session: {e}; starting normally{}",
                    if kept { format!(" (moved to {})", bad.display()) } else { String::new() }
                );
                self.set_notice(format!("セッションを復元できませんでした (通常起動): {e}"), cx);
                return false;
            }
        };
        let mut missing = Vec::new();
        let mut too_large = Vec::new();
        let warn = config::get().editor.large_file_warn_bytes;
        for t in s.groups.iter_mut().flat_map(|g| g.tabs.iter_mut()) {
            missing.extend(t.layout.replace_missing(&|p| p.is_file(), &|p| p.is_dir()));
            // Never stop at a dialog while restoring: over the threshold stays closed.
            too_large.extend(t.layout.replace_large(&|p| largefile::skip_at_startup(p, warn).is_some(), &|p| p.is_dir()));
        }
        for p in &too_large {
            eprintln!("minimal-terminal: session: {} is over editor.large_file_warn_bytes; opened a terminal instead", p.display());
        }
        let area = Self::estimated_area(window);
        self.groups.clear();
        for g in &s.groups {
            let mut tabs = Vec::new();
            for t in &g.tabs {
                let mut panes = Vec::new();
                let root = self.build_restored(&t.layout, area, &mut panes, window, cx);
                let active = panes.get(t.active_pane).or(panes.first()).cloned().expect("a tab has a pane");
                tabs.push(TabState { title: t.title.clone(), name_mode: t.name_mode, root, active });
            }
            self.groups.push(Group { name: g.name.clone(), tabs, active_tab: g.active_tab, uid: next_group_uid(), side: g.side.clone() });
        }
        self.group_seq = self.groups.len();
        self.cur = s.active_group.min(self.groups.len() - 1);
        self.sidebar_mode = s.sidebar;
        self.sidebar = s.sidebar_open.unwrap_or(false);
        self.sidebar_width = s.sidebar_width;
        self.tree.set_expanded(s.filetree_expanded.clone());
        self.issues.repos = crate::github::gh_repos::RepoSelection::restored(s.github_repo.as_deref());
        self.issues.restore_added(s.github_repos.iter().filter_map(|r| crate::github::gh_issues::RepoId::parse(r)).collect());
        self.tree_rows = None;
        if !missing.is_empty() {
            for m in &missing {
                eprintln!("minimal-terminal: session: {} no longer exists; opened a terminal instead", m.display());
            }
            self.set_notice(
                format!("復元: 見つからないファイル {} 件はターミナルに置き換えました ({})", missing.len(), missing[0].display()),
                cx,
            );
        }
        if let Some(msg) = largefile::skipped_notice(&too_large) {
            self.set_notice(msg, cx);
        }
        self.focus_active(window, cx);
        cx.notify();
        true
    }

    fn build_restored(
        &mut self,
        n: &session::Node,
        area: (f32, f32),
        panes: &mut Vec<Pane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Node {
        match n {
            session::Node::Terminal { cwd, claude_session } => {
                let resume = claude_session
                    .as_deref()
                    .filter(|id| config::get().session.resume_claude && crate::ui::agent_icons::valid_session_id(id))
                    .map(|id| format!("claude --resume {id}"));
                let pane = Pane::Term(self.new_pane(window, cx, cwd.clone(), resume));
                panes.push(pane.clone());
                Node::Leaf(pane)
            }
            session::Node::Editor { path, view, tabs } => {
                // The file tabs in order (older session files have just the one file), the active one shown last.
                let single = [session::EditorTab { path: path.clone(), view: *view }];
                let files: &[session::EditorTab] = if tabs.is_empty() { &single } else { tabs };
                let mut pane: Option<Pane> = None;
                for t in files {
                    match editor::load(Some(&t.path)) {
                        Ok(buf) => match &pane {
                            None => {
                                let p = self.new_editor_pane(buf, Some(t.path.clone()), window, cx);
                                if let Pane::Edit(e) = &p {
                                    e.update(cx, |e, _| e.restore_view(&t.view));
                                }
                                pane = Some(p);
                            }
                            Some(Pane::Edit(e)) => e.update(cx, |e, cx| {
                                e.open_tab(buf, t.path.clone(), cx);
                                e.restore_view(&t.view);
                            }),
                            Some(_) => {}
                        },
                        Err(e) => eprintln!("minimal-terminal: session: cannot open {}: {e}", t.path.display()),
                    }
                }
                if let Some(Pane::Edit(e)) = &pane {
                    let key = canon_key(path);
                    e.update(cx, |e, cx| e.show_path(&key, cx));
                }
                let pane = match pane {
                    Some(p) => p,
                    None => {
                        eprintln!("minimal-terminal: session: cannot open {}; opening a terminal instead", path.display());
                        let dir = path.parent().filter(|d| d.is_dir()).map(|d| d.to_path_buf());
                        Pane::Term(self.new_pane(window, cx, dir, None))
                    }
                };
                panes.push(pane.clone());
                Node::Leaf(pane)
            }
            session::Node::Split { dir, ratios, children } => {
                let (axis, total) = match dir {
                    session::Dir::Right => (Axis::Horizontal, area.0),
                    session::Dir::Down => (Axis::Vertical, area.1),
                };
                let init = ratios.iter().map(|f| f * total).collect();
                let kids = children
                    .iter()
                    .zip(ratios)
                    .map(|(c, f)| {
                        let a = match dir {
                            session::Dir::Right => (area.0 * f, area.1),
                            session::Dir::Down => (area.0, area.1 * f),
                        };
                        self.build_restored(c, a, panes, window, cx)
                    })
                    .collect();
                Node::Split { axis, state: cx.new(|_| ResizableState::default()), children: kids, init }
            }
        }
    }

    /// Instantiate the `startup:` layout (called once, at launch).
    fn build_startup(&mut self, s: &crate::settings::startup::StartupConfig, window: &mut Window, cx: &mut Context<Self>) {
        let area = Self::estimated_area(window);
        self.groups.clear();
        for (gi, g) in s.groups.iter().enumerate() {
            let mut tabs = Vec::new();
            for t in &g.tabs {
                let mut panes = Vec::new();
                let root = self.build_layout(&t.layout, area, &mut panes, window, cx);
                let active = panes.get(t.layout.focus_index()).or(panes.first()).cloned().expect("a tab has a pane");
                tabs.push(TabState { title: t.title.clone(), name_mode: None, root, active });
            }
            self.groups.push(Group {
                name: g.name.clone().unwrap_or_else(|| format!("Group {}", gi + 1)),
                tabs,
                active_tab: g.active_tab,
                uid: next_group_uid(),
                side: None,
            });
        }
        self.group_seq = self.groups.len();
        self.cur = s.active_group.min(self.groups.len() - 1);
        if let Some(msg) = largefile::skipped_notice(&std::mem::take(&mut self.startup_skipped)) {
            self.set_notice(msg, cx);
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    fn build_layout(
        &mut self,
        l: &Layout,
        area: (f32, f32),
        panes: &mut Vec<Pane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Node {
        match l {
            Layout::Pane(p) => {
                let pane = match p.editor.as_ref().and_then(|e| self.startup_editor(e, window, cx)) {
                    Some(editor) => editor,
                    None => Pane::Term(self.new_pane(window, cx, p.cwd.clone(), p.command.clone())),
                };
                panes.push(pane.clone());
                Node::Leaf(pane)
            }
            Layout::Split { dir, ratio, children } => {
                let (axis, total) = match dir {
                    SplitDir::Right => (Axis::Horizontal, area.0),
                    SplitDir::Down => (Axis::Vertical, area.1),
                };
                let fr = Layout::fractions(*ratio, children.len());
                let init = fr.iter().map(|f| f * total).collect();
                let kids = children
                    .iter()
                    .zip(&fr)
                    .map(|(c, f)| {
                        let a = match dir {
                            SplitDir::Right => (area.0 * f, area.1),
                            SplitDir::Down => (area.0, area.1 * f),
                        };
                        self.build_layout(c, a, panes, window, cx)
                    })
                    .collect();
                Node::Split { axis, state: cx.new(|_| ResizableState::default()), children: kids, init }
            }
        }
    }

    /// Editor pane for a startup `editor:` path (relative paths use
    /// `terminal.working_directory`). On failure the pane falls back to a terminal.
    fn startup_editor(&mut self, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) -> Option<Pane> {
        let path = if path.is_absolute() { path.to_path_buf() } else { prompt::default_base().join(path) };
        // No dialog at launch: a file over the threshold stays closed (a terminal opens instead).
        if let Some(size) = largefile::skip_at_startup(&path, config::get().editor.large_file_warn_bytes) {
            eprintln!(
                "minimal-terminal: startup: {} is {} (over editor.large_file_warn_bytes); opening a terminal instead",
                path.display(),
                largefile::format_mb(size)
            );
            self.startup_skipped.push(path);
            return None;
        }
        match editor::load(Some(&path)) {
            Ok(buf) => Some(self.new_editor_pane(buf, Some(path), window, cx)),
            Err(e) => {
                eprintln!("minimal-terminal: startup: cannot open editor file: {e}; opening a terminal instead");
                None
            }
        }
    }

    fn new_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        cwd: Option<std::path::PathBuf>,
        command: Option<String>,
    ) -> Entity<TerminalPane> {
        let pane = cx.new(|cx| TerminalPane::new(window, cx, cwd, command));
        cx.subscribe_in(&pane, window, |this, p, ev, window, cx| {
            this.on_pane_event(Pane::Term(p.clone()), ev, window, cx)
        })
        .detach();
        pane
    }

    fn new_editor_pane(&mut self, buf: crate::editing::buffer::Buffer, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Pane {
        let pane = cx.new(|cx| EditorPane::new(buf, path, window, cx));
        cx.subscribe_in(&pane, window, |this, p, ev, window, cx| {
            this.on_pane_event(Pane::Edit(p.clone()), ev, window, cx)
        })
        .detach();
        Pane::Edit(pane)
    }

    fn on_pane_event(&mut self, pane: Pane, event: &PaneEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PaneEvent::Exited => {
                // A shell that ends behind an editor: forget it, so closing the editor closes the pane.
                if let Some(ed) = self.covered.iter().find_map(|(e, t)| (t.id() == pane.id()).then_some(*e)) {
                    self.covered.remove(&ed);
                    return;
                }
                self.close_pane(pane.id(), window, cx)
            }
            PaneEvent::Changed => cx.notify(),
            PaneEvent::Focused => {
                if let Some(tab) = self
                    .groups
                    .iter_mut()
                    .flat_map(|g| g.tabs.iter_mut())
                    .find(|t| t.root.contains(pane.id()))
                {
                    tab.active = pane.clone();
                }
                if matches!(pane, Pane::Edit(_)) {
                    openplan::touch(&mut self.editor_mru.borrow_mut(), pane.id());
                }
                cx.notify();
            }
            PaneEvent::Notice(text) => self.set_notice(text.clone(), cx),
            PaneEvent::NeedSavePath => {
                self.open_prompt(PromptKind::SaveAs { pane: pane.id(), then: None }, window, cx)
            }
            PaneEvent::CloseFileTab(doc) => self.request_close(Closing::FileTab(pane.id(), *doc), window, cx),
        }
    }

    fn group(&self) -> &Group {
        &self.groups[self.cur]
    }

    fn group_mut(&mut self) -> &mut Group {
        &mut self.groups[self.cur]
    }

    fn focus_active(&self, window: &mut Window, cx: &mut App) {
        let g = self.group();
        if let Some(tab) = g.tabs.get(g.active_tab) {
            if matches!(tab.active, Pane::Edit(_)) {
                openplan::touch(&mut self.editor_mru.borrow_mut(), tab.active.id());
            }
            window.focus(&tab.active.focus_handle(cx), cx);
        }
    }

    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.issues_open = false;
        // `inherit`: the active pane's directory (None, e.g. unknown: configured default).
        let cwd = crate::pane::session::new_tab_cwd(config::get().terminal.new_tab_cwd, self.pane_cwd(cx), self.pane_claude_cwd(cx));
        let pane = Pane::Term(self.new_pane(window, cx, cwd, None));
        self.new_tab_with(pane, window, cx);
    }

    fn new_tab_with(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_rename();
        let g = self.group_mut();
        g.tabs.push(TabState {
            title: None,
            name_mode: None,
            root: Node::Leaf(pane.clone()),
            active: pane,
        });
        g.active_tab = g.tabs.len() - 1;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Move tab `from` to index `to` of the current group; the selected tab stays selected.
    fn move_tab(&mut self, from: usize, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let g = self.group_mut();
        if from == to || from >= g.tabs.len() || to >= g.tabs.len() {
            return;
        }
        g.active_tab = reorder_index(g.active_tab, from, to);
        let tab = g.tabs.remove(from);
        g.tabs.insert(to, tab);
        self.focus_active(window, cx);
        cx.notify();
    }

    fn select_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.group().tabs.len() {
            self.issues_open = false;
            self.commit_rename();
            self.group_mut().active_tab = ix;
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.group().tabs.len() as isize;
        let ix = (self.group().active_tab as isize + delta).rem_euclid(n) as usize;
        self.select_tab(ix, window, cx);
    }

    fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        // The new pane starts in the directory the focused pane is in (None: configured default).
        let cwd = self.pane_cwd(cx);
        let new = Pane::Term(self.new_pane(window, cx, cwd, None));
        self.split_with(axis, false, new, window, cx);
    }

    fn split_with(&mut self, axis: Axis, before: bool, new: Pane, window: &mut Window, cx: &mut Context<Self>) {
        let state = cx.new(|_| ResizableState::default());
        let g = self.group_mut();
        let Some(tab) = g.tabs.get_mut(g.active_tab) else {
            return;
        };
        let active = tab.active.id();
        self.split_in_tab(active, axis, before, new, state, window, cx);
    }

    /// Split the leaf `target` of the current tab; the new pane becomes active.
    fn split_in_tab(
        &mut self,
        target: EntityId,
        axis: Axis,
        before: bool,
        new: Pane,
        state: Entity<ResizableState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let g = self.group_mut();
        let Some(tab) = g.tabs.get_mut(g.active_tab) else {
            return;
        };
        let active = target;
        if tab.root.split(active, axis, &new, before, &state) {
            tab.active = new;
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Drop of the dragged pane `src` on `target` in the zone last shown.
    fn drop_pane(&mut self, src: EntityId, target: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let zone = self.pane_drop.filter(|(t, _)| *t == target).map(|(_, z)| z);
        self.pane_drag = None;
        self.pane_drop = None;
        if let Some(zone) = zone {
            self.move_pane(src, target, zone, window, cx);
        }
        cx.notify();
    }

    /// Move the pane `src` next to `target` (or swap them) inside their tab. The same `Pane` (entity) is
    /// re-placed, so its shell / buffer is kept. The panes left in the old split keep their proportions
    /// (`Node::remove`); the target's space is shared between it and `src`, other panes keep their size.
    fn move_pane(&mut self, src: EntityId, target: EntityId, zone: DropZone, window: &mut Window, cx: &mut Context<Self>) {
        if src == target || self.minimized.contains(&src) || self.minimized.contains(&target) {
            return;
        }
        let Some((gi, ti)) = self.groups.iter().enumerate().find_map(|(gi, g)| {
            g.tabs.iter().position(|t| t.root.contains(src) && t.root.contains(target)).map(|ti| (gi, ti))
        }) else {
            return;
        };
        let mut leaves = Vec::new();
        self.groups[gi].tabs[ti].root.leaves(&mut leaves);
        let (Some(ps), Some(pt)) = (
            leaves.iter().find(|p| p.id() == src).cloned(),
            leaves.iter().find(|p| p.id() == target).cloned(),
        ) else {
            return;
        };
        if zone == DropZone::Center {
            self.groups[gi].tabs[ti].root.swap_leaves(&ps, &pt);
        } else {
            let (axis, before) = match zone {
                DropZone::Left => (Axis::Horizontal, true),
                DropZone::Right => (Axis::Horizontal, false),
                DropZone::Top => (Axis::Vertical, true),
                _ => (Axis::Vertical, false),
            };
            let folded = self.minimized.clone();
            let tab = self.groups[gi].tabs.remove(ti);
            let TabState { title, name_mode, root, active } = tab;
            // At least `target` is left, so the tree is never empty here.
            let Some(mut root) = root.remove(src, &folded, cx) else {
                return;
            };
            let state = cx.new(|_| ResizableState::default());
            root.split(target, axis, &ps, before, &state);
            self.groups[gi].tabs.insert(ti, TabState { title, name_mode, root, active });
        }
        self.groups[gi].tabs[ti].active = ps;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Move the pane `src` into another tab / a new tab / another group. The same `Pane` (entity) is re-placed,
    /// so its shell / buffer is kept. In its new tab it splits the tab's active pane (side by side), so the
    /// other panes keep their size; the old tab keeps its proportions (`unlink_pane`).
    fn move_pane_to(&mut self, src: EntityId, to: MoveTo, window: &mut Window, cx: &mut Context<Self>) {
        let find = |this: &Self, id: EntityId| {
            this.groups.iter().enumerate().find_map(|(gi, g)| g.tabs.iter().position(|t| t.root.contains(id)).map(|ti| (gi, ti)))
        };
        let Some((sg, st)) = find(self, src) else { return };
        if self.minimized.contains(&src) {
            return;
        }
        let mut leaves = Vec::new();
        self.groups[sg].tabs[st].root.leaves(&mut leaves);
        let Some(pane) = leaves.iter().find(|p| p.id() == src).cloned() else { return };
        let dg = match to {
            MoveTo::Tab(leaf) => match find(self, leaf) {
                Some((dg, dt)) if (dg, dt) != (sg, st) => dg,
                _ => return,
            },
            MoveTo::NewTab => {
                // A lone pane of its tab would only get a new tab of its own.
                if leaves.len() < 2 {
                    return;
                }
                sg
            }
            MoveTo::Group(uid) => match self.groups.iter().position(|g| g.uid == uid) {
                Some(dg) if dg != sg => dg,
                _ => return,
            },
        };
        let (dest_uid, src_uid) = (self.groups[dg].uid, self.groups[sg].uid);
        if self.unlink_pane(src, window, cx) != Unlink::Done {
            return;
        }
        let Some(dg) = self.groups.iter().position(|g| g.uid == dest_uid) else { return };
        match to {
            MoveTo::NewTab => {
                let g = &mut self.groups[dg];
                g.tabs.push(TabState { title: None, name_mode: None, root: Node::Leaf(pane.clone()), active: pane });
                g.active_tab = g.tabs.len() - 1;
            }
            MoveTo::Tab(leaf) => {
                if let Some(dt) = self.groups[dg].tabs.iter().position(|t| t.root.contains(leaf)) {
                    self.insert_in_tab(dg, dt, pane, cx);
                    self.groups[dg].active_tab = dt;
                }
            }
            MoveTo::Group(_) => {
                let dt = self.groups[dg].active_tab.min(self.groups[dg].tabs.len().saturating_sub(1));
                self.insert_in_tab(dg, dt, pane, cx);
                // The group the pane came from is gone (it was its last pane): follow the pane there.
                if !self.groups.iter().any(|g| g.uid == src_uid) {
                    self.select_group(dg, window, cx);
                }
            }
        }
        self.drop_orphan_covered(cx);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Put `pane` into tab `dt` of group `dg`, next to (right of) the tab's active pane, which gives up half of
    /// its space; every other pane keeps its size. The tab's active pane becomes `pane`.
    fn insert_in_tab(&mut self, dg: usize, dt: usize, pane: Pane, cx: &mut Context<Self>) {
        let tab = &mut self.groups[dg].tabs[dt];
        let mut leaves = Vec::new();
        tab.root.leaves(&mut leaves);
        let shown = |p: &&Pane| !self.minimized.contains(&p.id());
        let target = if shown(&&tab.active) { Some(tab.active.clone()) } else { leaves.iter().find(shown).cloned() }
            .or_else(|| leaves.first().cloned());
        let Some(target) = target else { return };
        let state = cx.new(|_| ResizableState::default());
        tab.root.split(target.id(), Axis::Horizontal, &pane, false, &state);
        tab.active = pane;
    }

    fn close_pane(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.release_waiters(&[id]);
        if self.uncover_term(id, window, cx) {
            return;
        }
        match self.unlink_pane(id, window, cx) {
            Unlink::NotFound => return,
            Unlink::NoGroups => {
                ipc::cleanup();
                cx.quit();
                return;
            }
            Unlink::Done => {}
        }
        self.drop_orphan_covered(cx);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Take the leaf `id` out of its tab's tree (the other panes keep their proportions, see `Node::remove`)
    /// and tidy up: an emptied tab goes, and so does a group left without tabs. The `Pane` itself is not
    /// shut down (the caller closes it or re-places it).
    fn unlink_pane(&mut self, id: EntityId, _window: &mut Window, cx: &mut Context<Self>) -> Unlink {
        let folded = self.minimized.clone();
        self.minimized.remove(&id);
        self.maximized.remove(&id);
        let Some((gi, ti)) = self
            .groups
            .iter()
            .enumerate()
            .find_map(|(gi, g)| g.tabs.iter().position(|t| t.root.contains(id)).map(|ti| (gi, ti)))
        else {
            return Unlink::NotFound;
        };
        let g = &mut self.groups[gi];
        let tab = g.tabs.remove(ti);
        match tab.root.remove(id, &folded, cx) {
            Some(root) => {
                let active = if tab.active.id() == id {
                    let mut leaves = Vec::new();
                    root.leaves(&mut leaves);
                    // Prefer a pane that is shown; if the closed one was the last shown pane, bring the first back.
                    let ix = leaves.iter().position(|p| !self.minimized.contains(&p.id())).unwrap_or(0);
                    leaves.remove(ix)
                } else {
                    tab.active
                };
                self.minimized.remove(&active.id());
                g.tabs.insert(ti, TabState { title: tab.title, name_mode: tab.name_mode, root, active });
            }
            None => {
                if g.tabs.is_empty() {
                    // The group lost its last pane: drop it (quit if it was the only one).
                    self.remove_group_entry(gi, cx);
                    if self.groups.is_empty() {
                        return Unlink::NoGroups;
                    }
                } else if g.active_tab >= g.tabs.len() || ti < g.active_tab {
                    g.active_tab = g.active_tab.saturating_sub(1);
                }
            }
        }
        Unlink::Done
    }

    /// Whether pane `id` is a terminal in some tab.
    fn has_term(&self, id: EntityId) -> bool {
        self.all_panes().iter().any(|p| p.id() == id && matches!(p, Pane::Term(_)))
    }

    /// Swap the leaf `from` for `to` in its tab (keeps position and the tab's active pane).
    fn swap_leaf(&mut self, from: EntityId, to: &Pane) {
        for t in self.groups.iter_mut().flat_map(|g| g.tabs.iter_mut()) {
            if t.root.replace_leaf(from, to) {
                if t.active.id() == from {
                    t.active = to.clone();
                }
                let leaves = {
                    let mut v = Vec::new();
                    t.root.leaves(&mut v);
                    v
                };
                for p in leaves {
                    self.maximized.remove(&p.id());
                }
                self.minimized.remove(&from);
                return;
            }
        }
    }

    /// `mt-edit --here`: show editor `ed` where terminal `term` is; the terminal stays alive off screen.
    fn cover_term(&mut self, term: EntityId, ed: &Entity<EditorPane>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.all_panes().into_iter().find(|p| p.id() == term) else { return };
        self.swap_leaf(term, &Pane::Edit(ed.clone()));
        self.covered.insert(ed.entity_id(), t);
        self.reveal_pane(ed.entity_id());
        self.focus_active(window, cx);
        cx.notify();
    }

    /// The editor `id` closes: when it stood in for a terminal, that terminal takes its place back
    /// (true = handled, the pane count does not change).
    fn uncover_term(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(term) = self.covered.remove(&id) else { return false };
        self.swap_leaf(id, &term);
        self.reveal_pane(term.id());
        self.focus_active(window, cx);
        cx.notify();
        true
    }

    /// Terminals whose covering editor left with its tab / group: end their shells.
    fn drop_orphan_covered(&mut self, cx: &mut Context<Self>) {
        let live: std::collections::HashSet<EntityId> = self.all_panes().iter().map(Pane::id).collect();
        self.covered.retain(|ed, term| {
            let keep = live.contains(ed);
            if !keep {
                term.shutdown(cx);
            }
            keep
        });
    }

    /// Remove group `gi` from the list and keep `cur` / rename state consistent.
    fn remove_group_entry(&mut self, gi: usize, _cx: &mut Context<Self>) {
        self.groups.remove(gi);
        self.renaming = None;
        if gi < self.cur {
            self.cur -= 1;
        }
        if self.cur >= self.groups.len() {
            self.cur = self.groups.len().saturating_sub(1);
        }
    }

    /// Close the tab containing `pane` (all of its panes).
    fn close_tab(&mut self, pane: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.release_waiters(&self.leaves_of(&Closing::Tab(pane)).iter().map(Pane::id).collect::<Vec<_>>());
        let Some((gi, ti)) = self
            .groups
            .iter()
            .enumerate()
            .find_map(|(gi, g)| g.tabs.iter().position(|t| t.root.contains(pane)).map(|ti| (gi, ti)))
        else {
            return;
        };
        let g = &mut self.groups[gi];
        g.tabs.remove(ti);
        if g.tabs.is_empty() {
            self.remove_group_entry(gi, cx);
            if self.groups.is_empty() {
                ipc::cleanup();
                cx.quit();
                return;
            }
        } else if g.active_tab >= g.tabs.len() || ti < g.active_tab {
            g.active_tab = g.active_tab.saturating_sub(1);
        }
        self.drop_orphan_covered(cx);
        self.focus_active(window, cx);
        cx.notify();
    }

    fn next_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.step_pane(1, window, cx);
    }

    /// Move focus to the pane next to the active one in `dir` (-1 = left/up, 1 = right/down) along `axis`:
    /// the nearest ancestor split of that axis that has a sibling on that side decides, and focus lands on
    /// the edge pane of the sibling facing us. Minimized panes are skipped; no neighbour = nothing happens.
    fn focus_pane_dir(&mut self, axis: Axis, dir: isize, window: &mut Window, cx: &mut Context<Self>) {
        let g = self.group();
        let Some(tab) = g.tabs.get(g.active_tab) else { return };
        let Some(target) = tab.root.neighbour(tab.active.id(), axis, dir, &self.minimized) else { return };
        self.activate_pane(target.id(), window, cx);
    }

    fn step_pane(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let minimized = std::mem::take(&mut self.minimized);
        self.step_pane_among(delta, &minimized);
        self.minimized = minimized;
        self.focus_active(window, cx);
        cx.notify();
    }

    fn step_pane_among(&mut self, delta: isize, minimized: &std::collections::HashSet<EntityId>) {
        let g = self.group_mut();
        let Some(tab) = g.tabs.get_mut(g.active_tab) else {
            return;
        };
        let mut leaves = Vec::new();
        tab.root.leaves(&mut leaves);
        // Minimized panes are skipped (they have no view to focus).
        leaves.retain(|p| p.id() == tab.active.id() || !minimized.contains(&p.id()));
        let ix = leaves
            .iter()
            .position(|p| p.id() == tab.active.id())
            .unwrap_or(0);
        tab.active = leaves[(ix as isize + delta).rem_euclid(leaves.len() as isize) as usize].clone();
    }

    /// Fold the focused pane into a bar, or (when it is the only pane still shown) bring every folded pane
    /// of the tab back. The folded pane keeps running; focus moves to the next pane that is shown.
    fn toggle_minimize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let g = self.group();
        let Some(tab) = g.tabs.get(g.active_tab) else {
            return;
        };
        let mut leaves = Vec::new();
        tab.root.leaves(&mut leaves);
        let shown = leaves.iter().filter(|p| !self.minimized.contains(&p.id())).count();
        if shown <= 1 {
            // "Restore" of a maximized pane puts back what was folded before.
            let id = tab.active.id();
            if self.maximized.contains_key(&id) {
                self.toggle_maximize_pane(id, window, cx);
                return;
            }
            for p in &leaves {
                self.minimized.remove(&p.id());
            }
        } else {
            let id = tab.active.id();
            self.drop_maximized_in_tab_of(id);
            self.step_pane(1, window, cx);
            self.minimized.insert(id);
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Bar click: show the pane again and focus it (this ends a maximized state of its tab).
    fn restore_pane(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.activate_pane(id, window, cx);
    }

    /// Leaves of the tab that holds `id` (current group first).
    fn tab_leaves_of(&self, id: EntityId) -> Vec<Pane> {
        let mut v = Vec::new();
        for g in &self.groups {
            if let Some(t) = g.tabs.iter().find(|t| t.root.contains(id)) {
                t.root.leaves(&mut v);
                break;
            }
        }
        v
    }

    /// `id` is maximized: it is shown and every other pane of its tab is folded.
    fn is_maximized(&self, id: EntityId) -> bool {
        self.maximized.contains_key(&id)
            && !self.minimized.contains(&id)
            && self.tab_leaves_of(id).iter().all(|p| p.id() == id || self.minimized.contains(&p.id()))
    }

    /// Forget maximized states of the tab holding `id` (its folded set is being changed by hand).
    fn drop_maximized_in_tab_of(&mut self, id: EntityId) {
        for p in self.tab_leaves_of(id) {
            self.maximized.remove(&p.id());
        }
    }

    /// Fold the pane `id` (no-op when it is the last one shown).
    fn minimize_pane(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let leaves = self.tab_leaves_of(id);
        let shown = leaves.iter().filter(|p| !self.minimized.contains(&p.id())).count();
        if shown <= 1 || self.minimized.contains(&id) {
            return;
        }
        self.drop_maximized_in_tab_of(id);
        let was_active = self.groups[self.cur].tabs.get(self.groups[self.cur].active_tab).is_some_and(|t| t.active.id() == id);
        if was_active {
            self.step_pane(1, window, cx);
        }
        self.minimized.insert(id);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Maximize `id` (fold every other pane of its tab), or when it already is, return to the folded set
    /// from before maximizing.
    fn toggle_maximize_pane(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let leaves = self.tab_leaves_of(id);
        if self.is_maximized(id) {
            let before = self.maximized.remove(&id).unwrap_or_default();
            for p in &leaves {
                if before.contains(&p.id()) {
                    self.minimized.insert(p.id());
                } else {
                    self.minimized.remove(&p.id());
                }
            }
        } else {
            if leaves.len() < 2 {
                return;
            }
            self.drop_maximized_in_tab_of(id);
            let before = leaves.iter().map(|p| p.id()).filter(|i| self.minimized.contains(i)).collect();
            for p in &leaves {
                if p.id() != id {
                    self.minimized.insert(p.id());
                }
            }
            self.minimized.remove(&id);
            self.maximized.insert(id, before);
        }
        self.activate_pane_keep(id);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Make `id` its tab's active pane without touching the folded set.
    fn activate_pane_keep(&mut self, id: EntityId) {
        for g in self.groups.iter_mut() {
            if let Some(t) = g.tabs.iter_mut().find(|t| t.root.contains(id)) {
                let mut v = Vec::new();
                t.root.leaves(&mut v);
                if let Some(p) = v.into_iter().find(|p| p.id() == id) {
                    t.active = p;
                }
            }
        }
    }

    // ---- editor: open/save prompts and the unsaved-changes dialog ---------

    fn modal_active(&self) -> bool {
        self.prompt.is_some() || self.confirm.is_some() || self.large.is_some()
    }

    fn open_prompt(&mut self, kind: PromptKind, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_rename();
        self.drop_confirm();
        self.drop_large();
        self.rename_marked = None;
        // "Save as" starts from the buffer's current path.
        let mut input = LineInput::new();
        if let PromptKind::RenameTab { pane } = &kind {
            if let Some(t) = self.group().tabs.iter().find(|t| t.active.id() == *pane).and_then(|t| t.title.clone()) {
                input.set(&t);
            }
        }
        if let PromptKind::SaveAs { pane, .. } = &kind {
            if let Some(p) = self.find_editor(*pane).and_then(|e| e.read(cx).path().map(|p| p.display().to_string())) {
                input.set(&p);
            }
        }
        self.prompt = Some(PromptState { kind, input, error: None, armed: None });
        // Keystrokes (and IME) go to the workspace while the prompt is open.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Right click on a tab: typed name -> program -> directory -> typed name. A tab still on the original
    /// behaviour counts as its typed title (if any) or the program (the shell's own title).
    fn rotate_tab_name(&mut self, pane: EntityId, cx: &mut Context<Self>) {
        use session::TabNameMode as M;
        if let Some(t) = self.group_mut().tabs.iter_mut().find(|t| t.active.id() == pane) {
            let cur = t.name_mode.unwrap_or(if t.title.is_some() { M::Custom } else { M::Program });
            t.name_mode = Some(cur.next());
            cx.notify();
        }
    }

    fn cancel_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.rename_marked = None;
        self.focus_active(window, cx);
        cx.notify();
    }

    fn all_panes(&self) -> Vec<Pane> {
        let mut v = Vec::new();
        for t in self.groups.iter().flat_map(|g| &g.tabs) {
            t.root.leaves(&mut v);
        }
        v
    }

    fn find_editor(&self, id: EntityId) -> Option<Entity<EditorPane>> {
        self.all_panes().into_iter().find_map(|p| match p {
            Pane::Edit(e) if e.entity_id() == id => Some(e),
            _ => None,
        })
    }

    /// Show the tab holding pane `id` (so a save-as prompt refers to something visible).
    fn reveal_pane(&mut self, id: EntityId) {
        for (gi, g) in self.groups.iter_mut().enumerate() {
            if let Some(ti) = g.tabs.iter().position(|t| t.root.contains(id)) {
                let mut v = Vec::new();
                g.tabs[ti].root.leaves(&mut v);
                if let Some(p) = v.into_iter().find(|p| p.id() == id) {
                    g.tabs[ti].active = p;
                }
                // Selecting a minimized pane (IPC activation) brings it back.
                if self.minimized.remove(&id) {
                    let mut ids = Vec::new();
                    g.tabs[ti].root.leaves(&mut ids);
                    for p in ids {
                        self.maximized.remove(&p.id());
                    }
                }
                g.active_tab = ti;
                self.cur = gi;
                return;
            }
        }
    }

    fn commit_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut p) = self.prompt.take() else { return };
        self.rename_marked = None;
        match p.kind {
            PromptKind::RenameTab { pane } => {
                let name: String = p.input.text().trim().chars().take(40).collect();
                if let Some(t) = self.group_mut().tabs.iter_mut().find(|t| t.active.id() == pane) {
                    t.title = (!name.is_empty()).then_some(name);
                    t.name_mode = Some(session::TabNameMode::Custom);
                }
                self.focus_active(window, cx);
                cx.notify();
                return;
            }
            _ => {}
        }
        let path = prompt::resolve_input_path(&p.input.text(), &prompt::default_base());
        match &p.kind {
            PromptKind::RenameTab { .. } => {}
            PromptKind::Open(target) => {
                let target = *target;
                if let Some((path, size)) = path.as_ref().and_then(|f| Some((f.clone(), self.large_size(f)?))) {
                    // Ask about the size before reading anything.
                    self.large = Some(LargeState { path, size, action: LargeAction::Prompt(target) });
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                    return;
                }
                match editor::load(path.as_deref()) {
                    Ok(buf) => self.open_loaded(buf, path, target, window, cx),
                    Err(e) => {
                        p.error = Some(e);
                        self.prompt = Some(p);
                        cx.notify();
                    }
                }
            }
            PromptKind::SaveAs { pane, then } => {
                let (pane, then) = (*pane, then.clone());
                let Some(path) = path else {
                    p.error = Some("Enter a file path".into());
                    self.prompt = Some(p);
                    cx.notify();
                    return;
                };
                let Some(ed) = self.find_editor(pane) else {
                    self.focus_active(window, cx);
                    return;
                };
                let current = ed.read(cx).path().map(|p| p.to_path_buf());
                match prompt::check_save_target(&path, current.as_deref()) {
                    Err(e) => {
                        p.error = Some(e);
                        self.prompt = Some(p);
                        cx.notify();
                        return;
                    }
                    Ok(SaveTarget::Same) => {
                        // The buffer's own path: an ordinary save (with the external-change check).
                        ed.update(cx, |e, cx| e.request_save(cx));
                        self.focus_active(window, cx);
                        cx.notify();
                        return;
                    }
                    Ok(SaveTarget::Overwrite) if p.armed.as_ref() != Some(&path) => {
                        p.error = Some(format!("{} already exists - press Enter again to overwrite", path.display()));
                        p.armed = Some(path);
                        self.prompt = Some(p);
                        cx.notify();
                        return;
                    }
                    Ok(_) => {}
                }
                let res = ed.update(cx, |e, cx| {
                    let r = e.save_to(path.clone());
                    cx.notify();
                    r
                });
                match res {
                    Ok(()) => {
                        self.set_notice(format!("Saved {}", path.display()), cx);
                        match then {
                            Some(c) => self.continue_closing(c, window, cx),
                            None => self.focus_active(window, cx),
                        }
                    }
                    Err(e) => {
                        p.error = Some(format!("Save failed: {e}"));
                        self.prompt = Some(p);
                    }
                }
            }
        }
        cx.notify();
    }

    /// A buffer loaded by the open prompt becomes a new tab / split.
    fn open_loaded(&mut self, buf: crate::editing::buffer::Buffer, path: Option<PathBuf>, target: OpenTarget, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.new_editor_pane(buf, path, window, cx);
        match target {
            OpenTarget::Tab => self.new_tab_with(pane, window, cx),
            OpenTarget::Right => self.split_with(Axis::Horizontal, false, pane, window, cx),
            OpenTarget::Down => self.split_with(Axis::Vertical, false, pane, window, cx),
            OpenTarget::Left => self.split_with(Axis::Horizontal, true, pane, window, cx),
            OpenTarget::Up => self.split_with(Axis::Vertical, true, pane, window, cx),
        }
    }

    // ---- large file dialog ------------------------------------------------

    /// Size of `path` when it is over `editor.large_file_warn_bytes`.
    fn large_size(&self, path: &std::path::Path) -> Option<u64> {
        largefile::warn_size(path, config::get().editor.large_file_warn_bytes)
    }

    /// Close the large-file dialog without an answer; a request behind it is refused.
    fn drop_large(&mut self) {
        if let Some(LargeState { action: LargeAction::Job(job), size, .. }) = self.large.take() {
            let _ = job.reply.try_send(Reply::err(format!("{CANCELLED_PREFIX} ({} file)", largefile::format_mb(size))));
        }
    }

    fn on_large_key(&mut self, ks: &gpui_kit::Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        match ks.key.as_str() {
            "enter" => self.large_accept(window, cx),
            "escape" => self.large_cancel(window, cx),
            _ => {}
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn large_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_large();
        self.focus_active(window, cx);
        cx.notify();
    }

    /// "Open": read the file and carry on with what asked for it.
    fn large_accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(LargeState { path, action, .. }) = self.large.take() else { return };
        match action {
            LargeAction::Prompt(target) => match editor::load(Some(&path)) {
                Ok(buf) => self.open_loaded(buf, Some(path), target, window, cx),
                Err(e) => {
                    self.set_notice(format!("開けません: {e}"), cx);
                    self.focus_active(window, cx);
                }
            },
            LargeAction::Job(mut job) => match editor::load(Some(&path)) {
                Ok(buf) => {
                    // The decided file is the first of the remaining plans.
                    if let Some((plan, _)) = job.plans.front_mut() {
                        *plan = Plan::New(buf, path);
                    }
                    self.run_open_job(*job, window, cx);
                }
                Err(e) => {
                    let _ = job.reply.try_send(Reply::err(e));
                    self.focus_active(window, cx);
                }
            },
        }
        cx.notify();
    }

    fn leaves_of(&self, closing: &Closing) -> Vec<Pane> {
        let mut v = Vec::new();
        match closing {
            Closing::Pane(id) | Closing::FileTab(id, _) => v.extend(self.all_panes().into_iter().filter(|p| p.id() == *id)),
            Closing::Tab(id) => {
                if let Some(t) = self.groups.iter().flat_map(|g| &g.tabs).find(|t| t.root.contains(*id)) {
                    t.root.leaves(&mut v);
                }
            }
            Closing::Group(ix) => {
                if let Some(g) = self.groups.get(*ix) {
                    g.tabs.iter().for_each(|t| t.root.leaves(&mut v));
                }
            }
            Closing::Quit => v = self.all_panes(),
        }
        v
    }

    /// Editors with unsaved changes inside what is being closed.
    fn dirty_in(&self, closing: &Closing, cx: &App) -> Vec<Entity<EditorPane>> {
        self.leaves_of(closing)
            .into_iter()
            .filter_map(|p| match p {
                Pane::Edit(e) if !e.read(cx).dirty_titles(only_doc(closing)).is_empty() => Some(e),
                _ => None,
            })
            .collect()
    }

    /// Close something; with unsaved editors inside, ask first.
    fn request_close(&mut self, closing: Closing, window: &mut Window, cx: &mut Context<Self>) {
        if let Closing::Group(ix) = &closing {
            if !self.can_delete_group(*ix) {
                return; // the last group cannot be deleted
            }
        }
        let dirty = self.dirty_in(&closing, cx);
        if dirty.is_empty() {
            return self.perform_close(closing, window, cx);
        }
        self.commit_rename();
        self.prompt = None;
        self.rename_marked = None;
        let names = dirty.iter().flat_map(|e| e.read(cx).dirty_titles(only_doc(&closing))).collect();
        self.drop_confirm();
        self.drop_large();
        self.confirm = Some(ConfirmState { closing, names, job: None });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// "Save": write every unsaved editor; an untitled one asks for a path first
    /// (the close resumes afterwards). A failed save cancels the close.
    fn continue_closing(&mut self, closing: Closing, window: &mut Window, cx: &mut Context<Self>) {
        for ed in self.dirty_in(&closing, cx) {
            let only = only_doc(&closing);
            match ed.update(cx, |e, cx| {
                let r = e.save_dirty_docs(only, cx);
                cx.notify();
                r
            }) {
                Ok(true) => {}
                Ok(false) => {
                    self.reveal_pane(ed.entity_id());
                    let kind = PromptKind::SaveAs { pane: ed.entity_id(), then: Some(closing.clone()) };
                    return self.open_prompt(kind, window, cx);
                }
                Err(e) => {
                    self.reveal_pane(ed.entity_id());
                    self.set_notice(format!("Save failed: {e}"), cx);
                    self.focus_active(window, cx);
                    return;
                }
            }
        }
        self.perform_close(closing, window, cx);
    }

    fn perform_close(&mut self, closing: Closing, window: &mut Window, cx: &mut Context<Self>) {
        match closing {
            Closing::Pane(id) => self.close_pane(id, window, cx),
            Closing::Tab(id) => self.close_tab(id, window, cx),
            Closing::Group(ix) => self.delete_group(ix, window, cx),
            Closing::FileTab(pane, doc) => {
                let Some(ed) = self.find_editor(pane) else { return };
                // The last file tab closes the pane, as before; otherwise only the tab goes.
                if matches!(ed.update(cx, |e, cx| e.close_doc(doc, cx)), editor::TabClosed::LastOne) {
                    self.close_pane(pane, window, cx);
                } else {
                    self.waiters.release(&[(pane, doc)]); // `mt-edit --wait` of that file returns
                    cx.notify();
                }
            }
            Closing::Quit => {
                self.save_session(true, window, cx);
                self.force_quit = true;
                ipc::cleanup();
                cx.quit();
            }
        }
    }

    /// Window close button: allowed unless an editor has unsaved changes.
    fn allow_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.force_quit {
            return true;
        }
        if self.dirty_in(&Closing::Quit, cx).is_empty() {
            self.save_session(true, window, cx);
            return true;
        }
        self.request_close(Closing::Quit, window, cx);
        false
    }

    fn open_editor(&mut self, target: OpenTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.open_prompt(PromptKind::Open(target), window, cx);
    }

    fn on_confirm_key(&mut self, ks: &gpui_kit::Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let plain = !ks.modifiers.platform && !ks.modifiers.control && !ks.modifiers.alt;
        match ks.key.as_str() {
            "enter" => self.confirm_save(window, cx),
            "escape" => self.confirm_cancel(window, cx),
            "d" if plain => self.confirm_discard(window, cx),
            _ => {}
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Close the dialog without choosing; an `mt-edit` request behind it is refused.
    fn drop_confirm(&mut self) {
        if let Some(job) = self.confirm.take().and_then(|c| c.job) {
            let _ = job.reply.try_send(Reply::err("not opened: cancelled (the editor with unsaved changes was kept)"));
        }
    }

    fn confirm_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.confirm.take() {
            match c.job {
                Some(job) => self.replace_decided(*job, true, window, cx),
                None => self.continue_closing(c.closing, window, cx),
            }
        }
        cx.notify();
    }

    fn confirm_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.confirm.take() {
            match c.job {
                Some(job) => self.replace_decided(*job, false, window, cx),
                None => self.perform_close(c.closing, window, cx),
            }
        }
        cx.notify();
    }

    fn confirm_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_confirm();
        self.focus_active(window, cx);
        cx.notify();
    }

    fn on_prompt_key(&mut self, ks: &gpui_kit::Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let m = &ks.modifiers;
        let Some(p) = self.prompt.as_mut() else { return };
        match ks.key.as_str() {
            "enter" => return self.commit_prompt_key(window, cx),
            "escape" => {
                self.cancel_prompt(window, cx);
                return cx.stop_propagation();
            }
            "backspace" if m.platform => p.input.delete_to_start(),
            "backspace" => p.input.backspace(),
            "delete" => p.input.delete(),
            "left" if m.platform => p.input.home(),
            "left" => p.input.left(),
            "right" if m.platform => p.input.end(),
            "right" => p.input.right(),
            "home" => p.input.home(),
            "end" => p.input.end(),
            "v" if m.platform => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    p.input.insert(t.lines().next().unwrap_or(""));
                }
            }
            // Printable text arrives via the input handler (IME aware).
            _ => return,
        }
        p.error = None;
        cx.stop_propagation();
        cx.notify();
    }

    fn commit_prompt_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_prompt(window, cx);
        cx.stop_propagation();
    }

    /// Dimmed backdrop + the open/save prompt or the unsaved-changes dialog.
    fn render_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.modal_active() {
            return None;
        }
        let th = &config::get().theme;
        let towards = surface_towards(th);
        let fg = hsla(th.foreground);
        let fg_dim = hsla(mix(th.foreground, th.background, ui_tokens::TEXT_DIM));
        let panel = hsla(mix(th.background, towards, ui_tokens::SURFACE_2));
        let edge = hsla(mix(th.background, towards, ui_tokens::BORDER));
        let input_bg = hsla(mix(th.background, towards, ui_tokens::SURFACE_1));
        let btn_bg = hsla(mix(th.background, towards, ui_tokens::SURFACE_3));
        let btn_hover = hsla(mix(th.background, towards, ui_tokens::SURFACE_4));
        let accent = hsla(accent_color());
        let this = cx.entity();

        let backdrop = div()
            .id("modal-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .flex_col()
            .items_center();

        if let Some(p) = &self.prompt {
            let (label, hint) = match &p.kind {
                PromptKind::Open(_) => (
                    "Open file".to_string(),
                    "Enter: 開く (存在しないパスは新規ファイル / 空なら無題)  ·  Esc: 中止".to_string(),
                ),
                PromptKind::RenameTab { .. } => (
                    "Tab name (empty: 新しいタブ)".to_string(),
                    "Enter: 決定 (右クリックで 名前 / プログラム / ディレクトリ を切替)  ·  Esc: 中止".to_string(),
                ),
                PromptKind::SaveAs { .. } => (
                    format!("Save as (relative paths: {})", prompt::default_base().display()),
                    "Enter: 保存  ·  Esc: 中止".to_string(),
                ),
            };
            let cancel = this.clone();
            let marked = self.rename_marked.as_ref().map(|(m, _)| m.clone());
            let input = div()
                .flex()
                .flex_row()
                .items_center()
                .h(px(28.))
                .px(px(8.))
                .rounded(px(ui_tokens::radius_md()))
                .bg(input_bg)
                .border_1()
                .border_color(accent)
                .text_size(px(13.))
                .text_color(fg)
                .whitespace_nowrap()
                .overflow_hidden()
                .child(p.input.before())
                .children(marked.clone().map(|m| div().underline().child(m)))
                .child(div().flex_none().w(px(1.5)).h(px(16.)).bg(fg))
                .child(p.input.after());
            let body: Vec<AnyElement> = vec![input.into_any_element()];
            let boxed = div()
                .mt(px(prompt_top()))
                .w(px(PROMPT_WIDTH))
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(12.))
                .rounded(px(ui_tokens::radius_lg()))
                .shadow(float_shadow())
                .bg(panel)
                .border_1()
                .border_color(edge)
                .text_color(fg)
                .child(div().text_size(px(11.)).text_color(fg_dim).child(label))
                .children(body)
                .children(p.error.clone().map(|e| div().text_size(px(11.)).text_color(hsla(ui_tokens::STATE_DANGER)).child(e)))
                .child(div().text_size(px(11.)).text_color(fg_dim).child(hint));
            return Some(
                backdrop
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cancel.update(cx, |this, cx| this.cancel_prompt(window, cx));
                    })
                    .child(boxed.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()))
                    .into_any_element(),
            );
        }

        if let Some(l) = &self.large {
            let button = |id: &'static str, text: &'static str, primary: bool| {
                div()
                    .id(id)
                    .px(px(12.))
                    .py(px(5.))
                    .rounded(px(ui_tokens::radius_md()))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .text_color(fg)
                    .bg(if primary { accent } else { btn_bg })
                    .hover(|h| h.bg(if primary { accent } else { btn_hover }))
                    .child(text)
            };
            let (o, x) = (this.clone(), this.clone());
            let boxed = div()
                .mt(px(120.))
                .w(px(440.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(16.))
                .rounded(px(ui_tokens::radius_lg()))
                .shadow(float_shadow())
                .bg(panel)
                .border_1()
                .border_color(edge)
                .text_color(fg)
                .child(div().text_size(px(14.)).child("大きいファイルです"))
                .child(div().text_size(px(12.)).text_color(fg_dim).child(l.path.display().to_string()))
                .child(div().text_size(px(12.)).text_color(fg_dim).child(largefile::confirm_message(l.size)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap(px(8.))
                        .child(button("large-cancel", "キャンセル (Esc)", false).on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            x.update(cx, |this, cx| this.large_cancel(window, cx));
                        }))
                        .child(button("large-open", "開く (Enter)", true).on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            o.update(cx, |this, cx| this.large_accept(window, cx));
                        })),
                );
            return Some(backdrop.child(boxed).into_any_element());
        }

        let c = self.confirm.as_ref()?;
        let button = |id: &'static str, text: &'static str, primary: bool| {
            div()
                .id(id)
                .px(px(12.))
                .py(px(5.))
                .rounded(px(ui_tokens::radius_md()))
                .text_size(px(12.))
                .cursor_pointer()
                .text_color(fg)
                .bg(if primary { accent } else { btn_bg })
                .hover(|h| h.bg(if primary { accent } else { btn_hover }))
                .child(text)
        };
        let (s, d, x) = (this.clone(), this.clone(), this.clone());
        let more = c.names.len().saturating_sub(5);
        let replacing = c.job.is_some();
        let boxed = div()
            .mt(px(120.))
            .w(px(440.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(16.))
            .rounded(px(ui_tokens::radius_lg()))
            .shadow(float_shadow())
            .bg(panel)
            .border_1()
            .border_color(edge)
            .text_color(fg)
            .child(div().text_size(px(14.)).child("未保存の変更があります"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .text_size(px(12.))
                    .text_color(fg_dim)
                    .children(c.names.iter().take(5).map(|n| div().child(format!("● {n}"))))
                    .children((more > 0).then(|| div().child(format!("… 他 {more} 件")))),
            )
            .child(div().text_size(px(12.)).text_color(fg_dim).child(if replacing {
                "mt-edit が別のファイルをこのエディタに開こうとしています。保存しますか? 保存せず入れ替えるとこの変更は失われます。"
            } else {
                "保存しますか? 閉じるとこの変更は失われます。"
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("confirm-cancel", "キャンセル (Esc)", false).on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        x.update(cx, |this, cx| this.confirm_cancel(window, cx));
                    }))
                    .child(button("confirm-discard", if replacing { "保存せず入れ替え (D)" } else { "保存せず閉じる (D)" }, false).on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        d.update(cx, |this, cx| this.confirm_discard(window, cx));
                    }))
                    .child(button("confirm-save", if replacing { "保存して入れ替え (Enter)" } else { "保存 (Enter)" }, true).on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        s.update(cx, |this, cx| this.confirm_save(window, cx));
                    })),
            );
        Some(backdrop.child(boxed).into_any_element())
    }

    // ---- mt-edit (IPC) ------------------------------------------------

    /// Serve requests from `mt-edit` (validated by the socket server thread).
    fn watch_ipc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rx) = ipc::take_receiver() else { return };
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(inc) = rx.recv().await {
                if this.update_in(cx, |this, window, cx| this.handle_ipc(inc, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Serve an `mt-edit` request. Per file: an editor that already has it is focused;
    /// otherwise the first file reuses the calling tab's last focused editor (its buffer
    /// is swapped; unsaved changes are asked about first) or, with no editor in that
    /// tab, is split in next to the calling pane (`split`: always a new editor split that way); later files split next to the previous
    /// one. `wait` requests are answered again when their files are closed/replaced.
    fn handle_ipc(&mut self, inc: Incoming, window: &mut Window, cx: &mut Context<Self>) {
        let Incoming { req, reply } = inc;
        let files = req.files.iter().map(|f| (PathBuf::from(&f.path), f.line)).collect();
        // The calling pane (it may be gone: then the active one).
        let anchor = req
            .pane
            .and_then(|n| self.all_panes().into_iter().map(|p| p.id()).find(|id| id.as_u64() == n));
        let forced = req.split.as_deref().and_then(|s| match s {
            "right" => Some(openplan::SplitAxis::Right),
            "down" => Some(openplan::SplitAxis::Down),
            "left" => Some(openplan::SplitAxis::Left),
            "up" => Some(openplan::SplitAxis::Up),
            _ => None,
        });
        self.open_files(files, anchor, req.wait, forced, req.here, reply, window, cx);
    }

    /// Called from the config poll tick: agent screens, usage, clock.
    fn poll_state(&mut self, cx: &mut Context<Self>) {
        if self.refresh_attention(cx) {
            cx.notify();
        }
        if self.sync_waiting_order() {
            cx.notify();
        }
        if self.refresh_usage() {
            cx.notify();
        }
        if self.refresh_clock() {
            cx.notify();
        }
    }

    /// Recompute the status bar clock; true when the minute changed (so about once a minute).
    fn refresh_clock(&mut self) -> bool {
        let now = if config::get().ui.show_clock { local_hhmm() } else { String::new() };
        if now == self.clock_shown {
            return false;
        }
        self.clock_shown = now;
        true
    }

    /// Re-read the plan usage file when it changed and recompute what the status bar shows (windows expire by
    /// the clock). True when the shown value changed.
    fn refresh_usage(&mut self) -> bool {
        let shown = if config::get().ui.show_claude_usage {
            if let Some(path) = crate::ui::usage::file() {
                let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                if self.usage.as_ref().map(|(_, t)| *t) != Some(mtime) {
                    self.usage = crate::ui::usage::read(&path).map(|u| (u, mtime));
                }
            }
            self.usage.as_ref().map(|(u, _)| u.visible(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)))
        } else {
            None
        };
        let shown = shown.map(|u| (u.items(), u.is_high())).unwrap_or_default();
        if shown == self.usage_shown {
            return false;
        }
        self.usage_shown = shown;
        true
    }

    /// Find the terminal panes where Claude Code waits for a permission (its prompt is on the
    /// screen). Only panes whose foreground process is claude are read (the probe result is cached), so an idle shell costs nothing.
    /// True when the set changed.
    fn refresh_attention(&mut self, cx: &App) -> bool {
        let mut now = std::collections::HashSet::new();
        let mut claude_ids = std::collections::HashSet::new();
        let visible = self.visible_pane_ids();
        let notify = config::get().ui.notify_on_done;
        let mut done = self.done_panes.clone();
        let mut working = std::collections::HashSet::new();
        if let Some(rule) = crate::ui::agent_icons::builtin_rule("claude") {
            for g in self.groups.iter() {
                for t in &g.tabs {
                    let mut leaves = Vec::new();
                    t.root.leaves(&mut leaves);
                    for l in leaves {
                        let Pane::Term(p) = &l else { continue };
                        let p = p.read(cx);
                        let runs_claude = p.probe.as_ref().is_some_and(|pr| pr.procs().iter().any(|i| rule.matches(i)));
                        let tail = if runs_claude { p.screen_tail(14) } else { Vec::new() };
                        let asks = runs_claude && crate::ui::agent_icons::claude_asks_permission(&tail);
                        if runs_claude {
                            claude_ids.insert(l.id());
                            if !asks && crate::ui::agent_icons::claude_is_working(&tail) {
                                working.insert(l.id());
                            }
                            // working -> stopped, in a pane nobody is looking at: finished, tell the user.
                            let finished = self.done_detector.step(l.id(), crate::ui::agent_icons::claude_is_working(&tail), asks);
                            if finished && notify && !visible.contains(&l.id()) {
                                done.insert(l.id());
                            }
                        } else {
                            self.done_detector.forget(l.id());
                        }
                        if debug_waiting() && runs_claude && (asks != self.attention_panes.contains(&l.id()) || debug_tick()) {
                            let last: Vec<&str> = tail.iter().rev().filter(|x| !x.trim().is_empty()).take(3).map(String::as_str).collect();
                            eprintln!("[waiting] pane {:?} group {:?}: runs claude, prompt detected = {asks}; last lines: {last:?}", l.id(), g.name);
                        }
                        if asks {
                            now.insert(l.id());
                        }
                    }
                }
            }
        }
        // Looking at a pane (its tab is on screen, which includes typing into it) or claude leaving clears it.
        done.retain(|id| notify && claude_ids.contains(id) && !visible.contains(id));
        let done_changed = done != self.done_panes;
        self.done_panes = done;
        let working_changed = working != self.working_panes;
        self.working_panes = working;
        if now == self.attention_panes && !done_changed && !working_changed {
            return false;
        }
        self.attention_panes = now;
        true
    }

    /// The status bar's `5h 23%  ·  週 41%` (empty when there is nothing to show); `theme.attention` from 90%.
    fn usage_element(&self, th: &config::ThemeConfig) -> AnyElement {
        let (items, high) = &self.usage_shown;
        let text = items.iter().map(|(l, p)| format!("{l} {p}%")).collect::<Vec<_>>().join("  ·  ");
        div().flex_none().text_color(hsla(if *high { th.attention } else { th.usage })).child(text).into_any_element()
    }

    /// Ids of the panes on screen now: the leaves of the current group's active tab.
    fn visible_pane_ids(&self) -> std::collections::HashSet<EntityId> {
        let mut leaves = Vec::new();
        if let Some(t) = self.groups.get(self.cur).and_then(|g| g.tabs.get(g.active_tab)) {
            t.root.leaves(&mut leaves);
        }
        leaves.iter().map(|l| l.id()).collect()
    }

    /// Whether a terminal pane of `g` has a finished-and-unseen Claude Code turn.
    fn group_is_done(&self, g: &Group) -> bool {
        g.tabs.iter().any(|t| {
            let mut leaves = Vec::new();
            t.root.leaves(&mut leaves);
            leaves.iter().any(|l| self.done_panes.contains(&l.id()))
        })
    }

    /// Sidebar name colour of a normal group: the permission colour wins over the finished colour.
    fn group_name_color(&self, g: &Group, th: &config::ThemeConfig) -> Option<Hsla> {
        if self.group_needs_attention(g) {
            Some(hsla(th.attention))
        } else if self.group_is_done(g) {
            Some(hsla(th.attention_done))
        } else {
            None
        }
    }

    /// `ui.show_tab_meta`: the badge dot of group `g` (permission prompt wins over an unseen finish) and its
    /// summary line (branch / foreground command). Both None-like when the setting is off.
    fn group_meta(&self, g: &Group) -> (Option<crate::ui::activity::Activity>, Option<String>) {
        if !config::get().ui.show_tab_meta {
            return (None, None);
        }
        let badge = if self.group_needs_attention(g) {
            Some(crate::ui::activity::Activity::Waiting)
        } else if self.group_is_done(g) {
            Some(crate::ui::activity::Activity::Done)
        } else {
            None
        };
        (badge, self.tab_meta.get(&g.uid).and_then(|m| m.line()))
    }

    /// Whether a terminal pane of `g` shows a Claude Code permission prompt.
    fn group_needs_attention(&self, g: &Group) -> bool {
        g.tabs.iter().any(|t| {
            let mut leaves = Vec::new();
            t.root.leaves(&mut leaves);
            leaves.iter().any(|l| self.attention_panes.contains(&l.id()))
        })
    }

    /// Keep `waiting_order` = the panes waiting now, in the order they started waiting (new ones last).
    /// True when the list changed.
    fn sync_waiting_order(&mut self) -> bool {
        let changed = sync_order(&mut self.waiting_order, &self.attention_panes);
        if changed && debug_waiting() {
            eprintln!(
                "[waiting] list changed: {} pane(s): {:?}",
                self.waiting_order.len(),
                self.waiting_order
            );
        }
        changed
    }

    /// Label of a waiting pane for the sidebar list: `group · tab`.
    fn waiting_label(&self, id: EntityId, cx: &App) -> String {
        for g in &self.groups {
            for t in &g.tabs {
                let mut leaves = Vec::new();
                t.root.leaves(&mut leaves);
                let Some(pane) = leaves.into_iter().find(|l| l.id() == id) else { continue };
                let tab = t.title.clone().filter(|x| !x.is_empty()).unwrap_or_else(|| pane.bar_title(cx));
                return format!("{} · {tab}", g.name);
            }
        }
        "Claude Code".into()
    }

    /// The sidebar's fold state as it is now.
    fn live_side(&self) -> session::SideState {
        let mut tree_expanded = self.tree.expanded_paths();
        tree_expanded.sort();
        session::SideState {
            tree_open: self.tree_open,
            tree_expanded,
        }
    }

    fn apply_side(&mut self, s: &session::SideState) {
        self.tree_open = s.tree_open;
        self.tree.set_expanded(s.tree_expanded.clone());
        self.tree_rows = None;
    }

    /// Whose fold state the sidebar should show: the current group's.
    fn side_key(&self) -> SideOwner {
        SideOwner::Group(self.group().uid)
    }

    /// When the current tab changed, store the live fold state in the tab left and load the one entered (a tab
    /// never left before starts from the defaults; the very first one keeps what the session restored).
    /// Runs at the start of every frame, before the sidebar is built, so a switch never shows the old state.
    /// A group that was deleted in between simply loses its state; a renamed one keeps it (the key is `uid`).
    fn sync_side(&mut self) {
        let key = self.side_key();
        if self.side_owner == Some(key) {
            return;
        }
        let prev = self.side_owner.replace(key);
        let live = self.live_side();
        match prev {
            Some(SideOwner::Group(uid)) => {
                if let Some(g) = self.groups.iter_mut().find(|g| g.uid == uid) {
                    g.side = Some(live);
                }
            }
            None => {}
        }
        let incoming = match key {
            SideOwner::Group(uid) => self.groups.iter().find(|g| g.uid == uid).and_then(|g| g.side.clone()),
        };
        if let Some(s) = side_to_apply(prev.is_some(), incoming) {
            self.apply_side(&s);
        }
    }

    fn activate_pane(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_pane(id);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Open `files` (path, line) in editor panes -- the one routine behind `mt-edit` and the
    /// file tree. `anchor` is the pane the request comes from (its tab decides which editor
    /// is reused; `None` = the active tab). Problems are sent to `reply` as errors.
    fn open_files(
        &mut self,
        files: Vec<(PathBuf, Option<u32>)>,
        anchor: Option<EntityId>,
        wait: bool,
        forced: Option<openplan::SplitAxis>,
        here: bool,
        reply: smol::channel::Sender<Reply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Load everything first so a bad file rejects the whole request, opening nothing.
        let mut plans = std::collections::VecDeque::new();
        let mut seen: Vec<PathBuf> = Vec::new();
        for (path, line) in files {
            let key = canon_key(&path);
            if seen.contains(&key) {
                continue;
            }
            seen.push(key.clone());
            match self.editor_with(&key, cx) {
                Some(e) => plans.push_back((Plan::Existing(e, key.clone()), line)),
                // Over the size threshold: read only after the user agreed (see `run_open_job`).
                None => match self.large_size(&path) {
                    Some(size) => plans.push_back((Plan::Large(path, size), line)),
                    None => match editor::load(Some(&path)) {
                        Ok(buf) => plans.push_back((Plan::New(buf, path), line)),
                        Err(e) => {
                            let _ = reply.try_send(Reply::err(e));
                            return;
                        }
                    },
                },
            }
        }
        let job = OpenJob { plans, anchor, ids: Vec::new(), first: true, wait, reply, replacing: None, axis: None, forced, here };
        self.run_open_job(job, window, cx);
    }

    /// An editor pane showing the file `key` (see `canon_key`), in any tab.
    fn editor_with(&self, key: &std::path::Path, cx: &App) -> Option<Entity<EditorPane>> {
        self.all_panes().into_iter().find_map(|p| match p {
            Pane::Edit(e) if e.read(cx).has_path(key) => Some(e),
            _ => None,
        })
    }

    /// The editor pane `mt-edit` would reuse for a request from `anchor`: the one of that
    /// pane's tab (the active tab when `anchor` is unknown) focused last.
    fn reuse_target(&self, anchor: Option<EntityId>) -> Option<Entity<EditorPane>> {
        let g = self.group();
        let tab = match anchor {
            Some(a) => self.groups.iter().flat_map(|g| &g.tabs).find(|t| t.root.contains(a)),
            None => g.tabs.get(g.active_tab),
        }?;
        let mut leaves = Vec::new();
        tab.root.leaves(&mut leaves);
        let editors: Vec<Entity<EditorPane>> = leaves
            .into_iter()
            .filter_map(|p| match p {
                Pane::Edit(e) => Some(e),
                _ => None,
            })
            .collect();
        let ids: Vec<EntityId> = editors.iter().map(|e| e.entity_id()).collect();
        let id = openplan::pick_target(&ids, &self.editor_mru.borrow())?;
        editors.into_iter().find(|e| e.entity_id() == id)
    }

    /// Place the remaining files of `job`; pauses at the unsaved-changes dialog.
    fn run_open_job(&mut self, mut job: OpenJob, window: &mut Window, cx: &mut Context<Self>) {
        while let Some((plan, line)) = job.plans.pop_front() {
            // Size question first (before it touches any editor), then the unsaved-changes one.
            let plan = match plan {
                Plan::Large(path, size) => {
                    if self.modal_active() {
                        let _ = job.reply.try_send(Reply::err(
                            "another dialog is open in minimal-terminal; finish it and try again",
                        ));
                        return;
                    }
                    self.commit_rename();
                    self.rename_marked = None;
                    job.plans.push_front((Plan::Large(path.clone(), size), line));
                    self.large = Some(LargeState { path, size, action: LargeAction::Job(Box::new(job)) });
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                    return;
                }
                p => p,
            };
            let ed = match plan {
                Plan::Existing(e, key) => {
                    e.update(cx, |e, cx| e.show_path(&key, cx));
                    self.reveal_pane(e.entity_id());
                    self.focus_active(window, cx);
                    e
                }
                Plan::Large(..) => unreachable!("handled above"),
                Plan::New(buf, path) if job.here && job.anchor.is_some_and(|a| self.has_term(a)) => {
                    // `--here`: the editor replaces the calling terminal in its tab; the shell lives on.
                    let Pane::Edit(e) = self.new_editor_pane(buf, Some(path), window, cx) else { unreachable!() };
                    self.cover_term(job.anchor.unwrap(), &e, window, cx);
                    e
                }
                Plan::New(buf, path) => {
                    // Only the first file may take over an editor (a decided reuse is kept).
                    let target = match job.replacing.take() {
                        Some(t) => Some(t),
                        None if job.first && job.forced.is_none() => self.reuse_target(job.anchor),
                        None => None,
                    };
                    let dest = openplan::decide(None, target.as_ref().map(|t| t.entity_id()));
                    match (dest, target) {
                        (Dest::Replace(_), Some(t)) => {
                            // The file opens as a new tab of that editor (no buffer is replaced, so nothing
                            // unsaved is at stake and no dialog is needed).
                            t.update(cx, |e, cx| e.open_tab(buf, path, cx));
                            self.reveal_pane(t.entity_id());
                            self.focus_active(window, cx);
                            t
                        }
                        (Dest::Split | Dest::Focus(_), _) | (Dest::Replace(_), None) => {
                            let Pane::Edit(e) = self.new_editor_pane(buf, Some(path), window, cx) else { unreachable!() };
                            if let Some(a) = job.anchor {
                                self.reveal_pane(a);
                            }
                            let at = job.anchor.unwrap_or_else(|| self.group().tabs[self.group().active_tab].active.id());
                            let (axis, before) = match job.axis {
                                Some(a) => a,
                                None => {
                                    let a = match job.forced {
                                        Some(f) => axis_of(f),
                                        None => self.open_axis(at),
                                    };
                                    job.axis = Some(a);
                                    a
                                }
                            };
                            let state = cx.new(|_| ResizableState::default());
                            self.split_in_tab(at, axis, before, Pane::Edit(e.clone()), state, window, cx);
                            e
                        }
                    }
                }
            };
            job.first = false;
            job.here = false;
            job.anchor = Some(ed.entity_id());
            if let Some(l) = line {
                ed.update(cx, |e, cx| e.goto_line(l as usize, cx));
            }
            let key = (ed.entity_id(), ed.read(cx).active_doc_id());
            if !job.ids.contains(&key) {
                job.ids.push(key);
            }
        }
        if self.modal_active() {
            window.focus(&self.focus_handle, cx);
        }
        let _ = job.reply.try_send(Reply::ack());
        if job.wait {
            self.waiters.add(job.ids, job.reply);
        }
        cx.notify();
    }

    /// Axis for a new editor split off pane `at` (`editor.open_split`, `auto` looks at the layout).
    fn open_axis(&self, at: EntityId) -> (Axis, bool) {
        let sbs = self
            .groups
            .iter()
            .flat_map(|g| &g.tabs)
            .find_map(|t| t.root.in_side_by_side(at, false))
            .unwrap_or(false);
        axis_of(openplan::split_axis(config::get().editor.open_split, sbs))
    }

    /// The dialog about the unsaved editor of an `mt-edit` request was answered.
    fn replace_decided(&mut self, mut job: OpenJob, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = job.replacing.clone().filter(|_| save) {
            let res = t.update(cx, |e, cx| {
                let r = e.save();
                cx.notify();
                r
            });
            let fail = match res {
                Ok(true) => None,
                Ok(false) => Some("the editor holds an untitled buffer with unsaved changes; save it first".to_string()),
                Err(e) => Some(format!("save failed: {e}")),
            };
            if let Some(msg) = fail {
                self.set_notice(format!("Not replaced: {msg}"), cx);
                let _ = job.reply.try_send(Reply::err(format!("not opened: {msg}")));
                self.focus_active(window, cx);
                return;
            }
        }
        // The editor may be gone by now; then the file just opens like any other.
        if job.replacing.as_ref().is_some_and(|t| self.find_editor(t.entity_id()).is_none()) {
            job.replacing = None;
            job.first = false;
        }
        self.run_open_job(job, window, cx);
    }

    /// Editor panes `ids` are closing: finish the `--wait` requests that were waiting for them.
    fn release_waiters(&mut self, ids: &[EntityId]) {
        self.waiters.release_where(|(pane, _)| ids.contains(pane));
    }

    // ---- file tree ----------------------------------------------------

    fn tree_opts(hidden: Option<bool>) -> filetree::Opts {
        let c = &config::get().filetree;
        filetree::Opts { show_hidden: hidden.unwrap_or(c.show_hidden), respect_gitignore: c.respect_gitignore, max_entries: c.max_entries }
    }

    /// Launch directory of the Claude Code session running in the active pane (a terminal; None for an editor).
    fn pane_claude_cwd(&self, cx: &App) -> Option<PathBuf> {
        let g = self.group();
        let Pane::Term(t) = &g.tabs.get(g.active_tab)?.active else { return None };
        let probe = t.read(cx).probe.clone()?;
        crate::ui::agent_icons::claude_session(&probe.scan(), &config::home()?).map(|(_, cwd)| cwd)
    }

    /// Working directory of the focused terminal pane (the tab's first terminal when the
    /// active pane is an editor).
    fn pane_cwd(&self, cx: &App) -> Option<PathBuf> {
        let g = self.group();
        let tab = g.tabs.get(g.active_tab)?;
        if let Pane::Term(t) = &tab.active {
            return t.read(cx).cwd();
        }
        let mut leaves = Vec::new();
        tab.root.leaves(&mut leaves);
        leaves.into_iter().find_map(|p| match p {
            Pane::Term(t) => t.read(cx).cwd(),
            _ => None,
        })
    }

    /// Tree root per `filetree.root`: fixed path, else pane cwd, `terminal.working_directory`, HOME;
    fn compute_root(&self, cx: &App) -> PathBuf {
        let cfg = config::get();
        let decided = filetree::resolve_root(
            cfg.filetree.root.as_deref(),
            self.pane_cwd(cx).as_deref(),
            cfg.terminal.working_directory.as_deref(),
            config::home().as_deref(),
            &|p| p.is_dir(),
        );
        decided
    }

    /// Settings were reloaded: new options apply at once; a changed fixed root is adopted.
    fn apply_filetree_config(&mut self) {
        let cfg_hidden = config::get().filetree.show_hidden;
        if cfg_hidden != self.tree_cfg_hidden {
            self.tree_cfg_hidden = cfg_hidden;
            self.tree_hidden = None; // the config was edited: it wins again
        }
        let mut changed = self.tree.set_opts(Self::tree_opts(self.tree_hidden));
        if let Some(r) = config::get().filetree.root.as_ref().filter(|r| r.is_dir()) {
            if self.tree.root() != r.as_path() {
                self.tree.set_root(r.clone());
                changed = true;
            }
        }
        if changed {
            self.tree_rows = None;
        }
    }

    /// `ui.group_tabs`: groups are switched from the title bar row; the sidebar is Files-only.
    fn group_tabs() -> bool {
        config::get().ui.group_tabs
    }

    /// Sidebar mode in effect: always Files while `ui.group_tabs` is on (the saved mode is kept).
    fn side_mode(&self) -> session::SidebarMode {
        if Self::group_tabs() { session::SidebarMode::Files } else { self.sidebar_mode }
    }

    fn tree_showing(&self) -> bool {
        self.sidebar && self.side_mode() == session::SidebarMode::Files
    }

    /// Rows of the tree (loading what the expanded set needs).
    fn tree_rows(&mut self) -> Rc<Vec<Row>> {
        if self.tree_rows.is_none() {
            self.tree.sync();
            let rows = self.tree.rows();
            self.tree_rows = Some(Rc::new(rows));
        }
        self.tree_rows.clone().expect("just filled")
    }

    /// The tree is being shown: with `filetree.root: auto` take the focused pane's
    /// directory as it is now (a fixed root stays). Expanded dirs outside a new root are dropped.
    fn refresh_root_on_show(&mut self, cx: &App) {
        let cfg = config::get();
        let root = filetree::root_on_show(
            self.tree.root(),
            cfg.filetree.root.as_deref(),
            self.pane_cwd(cx).as_deref(),
            cfg.terminal.working_directory.as_deref(),
            config::home().as_deref(),
            &|p| p.is_dir(),
        );
        if self.tree.retarget_root(root) {
            self.tree_rows = None;
        }
    }

    fn set_sidebar_mode(&mut self, mode: session::SidebarMode, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_rename();
        self.sidebar_mode = mode;
        if mode == session::SidebarMode::Files {
            self.refresh_root_on_show(cx);
            if self.tree.poll() {
                self.tree_rows = None;
            }
            window.focus(&self.tree_focus, cx);
        } else {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    /// Cmd+Shift+B: closed -> open the tree; groups -> tree; tree -> groups.
    fn toggle_file_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if Self::group_tabs() {
            // No Groups list to go back to: just open / close the sidebar.
            self.sidebar = !self.sidebar;
            if self.sidebar {
                self.set_sidebar_mode(session::SidebarMode::Files, window, cx);
            } else {
                self.focus_active(window, cx);
                cx.notify();
            }
        } else if self.tree_showing() {
            self.set_sidebar_mode(session::SidebarMode::Groups, window, cx);
        } else {
            self.sidebar = true;
            self.set_sidebar_mode(session::SidebarMode::Files, window, cx);
        }
    }

    /// "Match the current pane": root = the focused pane's directory (or the fixed root).
    fn tree_sync_root(&mut self, cx: &mut Context<Self>) {
        let root = self.compute_root(cx);
        self.tree.set_root(root);
        self.tree_rows = None;
        cx.notify();
    }

    /// Take a finished git status run (if any); `true` when the tree must be redrawn.
    fn git_poll(&mut self) -> bool {
        match self.git_watch.poll() {
            Some(st) if *self.git != st => {
                self.git = Rc::new(st);
                true
            }
            _ => false,
        }
    }

    /// Show / hide dotfiles in the tree for this session.
    fn tree_toggle_hidden(&mut self, cx: &mut Context<Self>) {
        let now = self.tree_hidden.unwrap_or(config::get().filetree.show_hidden);
        self.tree_hidden = Some(!now);
        self.tree.set_opts(Self::tree_opts(self.tree_hidden));
        self.tree_rows = None;
        cx.notify();
    }

    fn tree_refresh(&mut self, cx: &mut Context<Self>) {
        self.git_watch.request(self.tree.root());
        self.tree.refresh();
        self.tree_rows = None;
        cx.notify();
    }

    fn active_editor_path(&self, cx: &App) -> Option<PathBuf> {
        let g = self.group();
        match &g.tabs.get(g.active_tab)?.active {
            Pane::Edit(e) => e.read(cx).path().map(PathBuf::from),
            _ => None,
        }
    }

    /// Expand to the active editor's file and select it.
    fn tree_reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.active_editor_path(cx) else {
            self.set_notice("アクティブなエディタのファイルがありません".into(), cx);
            return;
        };
        let file = if file.is_absolute() { file } else { prompt::default_base().join(file) };
        let ok = self.tree.reveal(&file) || self.tree.reveal(&canon_key(&file));
        if !ok {
            self.set_notice(format!("ファイルはツリーのルート外です: {}", file.display()), cx);
            return;
        }
        self.sidebar = true;
        self.sidebar_mode = session::SidebarMode::Files;
        self.tree_rows = None;
        self.scroll_tree_to_selected(ScrollStrategy::Center);
        window.focus(&self.tree_focus, cx);
        cx.notify();
    }

    fn scroll_tree_to_selected(&mut self, strategy: ScrollStrategy) {
        let rows = self.tree_rows();
        if let Some(i) = self.tree.selected_index(&rows) {
            self.tree_scroll.scroll_to_item(i, strategy);
        }
    }

    /// Row clicked: select; a double click opens a file / toggles a directory.
    fn tree_click(&mut self, path: PathBuf, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_active() {
            return;
        }
        self.commit_rename();
        window.focus(&self.tree_focus, cx);
        self.tree.select(Some(path));
        if clicks >= 2 {
            self.tree_activate(window, cx);
        }
        cx.notify();
    }

    /// The `▸/▾` marker was clicked.
    fn tree_toggle(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_active() {
            return;
        }
        window.focus(&self.tree_focus, cx);
        self.tree.select(Some(path.clone()));
        self.tree.toggle(&path);
        self.tree_rows = None;
        cx.notify();
    }

    /// Right click on a file row: select it and show its menu, kept inside the window.
    fn tree_menu_open(&mut self, path: PathBuf, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_active() {
            return;
        }
        self.commit_rename();
        window.focus(&self.tree_focus, cx);
        self.tree.select(Some(path.clone()));
        // Six rows: copy, heading and four directions.
        let max_y = window.viewport_size().height - px(MENU_ROW_H * 6. + MENU_EXTRA_H);
        self.tree_menu = Some(TreeMenu { path, pos: Point { x: pos.x, y: pos.y.min(max_y) } });
        cx.notify();
    }

    /// A menu entry was chosen: open the file once in that direction.
    fn tree_menu_pick(&mut self, dir: openplan::SplitAxis, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = self.tree_menu.take() {
            self.tree_open_dir(m.path, Some(dir), window, cx);
        }
        cx.notify();
    }

    fn tree_menu_copy_path(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = self.tree_menu.take() {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(m.path.to_string_lossy().into_owned()));
        }
        cx.notify();
    }

    fn render_tree_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.tree_menu.as_ref()?;
        let this = cx.entity();
        let t = this.clone();
        let copy = move |_: &mut Window, cx: &mut App| t.update(cx, |t, cx| t.tree_menu_copy_path(cx));
        let mut rows = vec![MenuRow::Item("フルパスをコピー", Box::new(copy)), MenuRow::Heading("エディタで開く")];
        let open = [
            ("右に開く", openplan::SplitAxis::Right),
            ("下に開く", openplan::SplitAxis::Down),
            ("左に開く", openplan::SplitAxis::Left),
            ("上に開く", openplan::SplitAxis::Up),
        ]
        .into_iter()
        .map(|(label, dir)| {
            let t = this.clone();
            let pick = move |window: &mut Window, cx: &mut App| t.update(cx, |t, cx| t.tree_menu_pick(dir, window, cx));
            MenuRow::SubItem(label, Box::new(pick))
        });
        rows.extend(open);
        Some(context_menu("ft-menu", m.pos, 160., rows, move |cx| this.update(cx, |t, cx| t.tree_menu_close(cx))))
    }

    /// Right click on an AGENTS row: show its menu, kept inside the window.
    fn agent_menu_open(&mut self, name: String, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_active() {
            return;
        }
        self.commit_rename();
        let max_y = window.viewport_size().height - px(MENU_ROW_H + MENU_EXTRA_H);
        self.agent_menu = Some(AgentMenu { name, pos: Point { x: pos.x, y: pos.y.min(max_y) } });
        cx.notify();
    }

    fn agent_menu_copy_name(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = self.agent_menu.take() {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(m.name));
        }
        cx.notify();
    }

    fn agent_menu_close(&mut self, cx: &mut Context<Self>) {
        if self.agent_menu.take().is_some() {
            cx.notify();
        }
    }

    fn render_agent_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.agent_menu.as_ref()?;
        let this = cx.entity();
        let t = this.clone();
        let copy = move |_: &mut Window, cx: &mut App| t.update(cx, |t, cx| t.agent_menu_copy_name(cx));
        let rows = vec![MenuRow::Item("エージェント名をコピー", Box::new(copy))];
        Some(context_menu("agent-menu", m.pos, 180., rows, move |cx| this.update(cx, |t, cx| t.agent_menu_close(cx))))
    }

    fn tree_menu_close(&mut self, cx: &mut Context<Self>) {
        if self.tree_menu.take().is_some() {
            cx.notify();
        }
    }

    /// Enter / double click on the selection.
    fn tree_activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.tree.activate_selected() {
            Some(file) => self.tree_open(file, window, cx),
            None => self.tree_rows = None,
        }
    }

    /// Open a file from the tree like `mt-edit` does, based on the current group's active tab.
    fn tree_open(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.tree_open_dir(file, None, window, cx)
    }

    /// Like `tree_open`; `forced` (context menu) splits a new editor that way for this one open.
    fn tree_open_dir(&mut self, file: PathBuf, forced: Option<openplan::SplitAxis>, window: &mut Window, cx: &mut Context<Self>) {
        let g = self.group();
        let anchor = g.tabs.get(g.active_tab).map(|t| t.active.id());
        let (tx, rx) = smol::channel::bounded(4);
        self.open_files(vec![(file, None)], anchor, false, forced, false, tx, window, cx);
        cx.spawn(async move |this, cx| {
            if let Ok(Reply { error: Some(e), .. }) = rx.recv().await {
                if e.starts_with(CANCELLED_PREFIX) {
                    return; // the user said no; nothing to report
                }
                let _ = this.update(cx, |this, cx| this.set_notice(format!("開けません: {e}"), cx));
            }
        })
        .detach();
    }

    fn on_tree_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if self.tree_menu.is_some() {
            self.tree_menu = None; // any key dismisses the context menu
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.modal_active() {
            return;
        }
        let Some(name) = crate::settings::keymap::lookup(crate::settings::keymap::Ctx::FileTree, ks) else { return };
        let nav = match name {
            "filetree_up" => Nav::Up,
            "filetree_down" => Nav::Down,
            "filetree_left" => Nav::Left,
            "filetree_right" => Nav::Right,
            "filetree_first" => Nav::First,
            "filetree_last" => Nav::Last,
            "filetree_activate" => {
                self.tree_activate(window, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            "filetree_toggle_hidden" => {
                self.tree_toggle_hidden(cx);
                cx.stop_propagation();
                return;
            }
            "filetree_focus_pane" => {
                self.focus_active(window, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            _ => return,
        };
        self.tree.navigate(nav);
        self.tree_rows = None;
        self.scroll_tree_to_selected(ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }

    /// The cat is on screen and may move: option on, group tabs, wide enough, window active, no "Reduce motion".
    fn mascot_may_move(window: &Window, cx: &App) -> bool {
        Self::group_tabs()
            && config::get().ui.mascot
            && f32::from(window.viewport_size().width) >= crate::ui::mascot::MIN_WINDOW_PX
            && window.is_window_active()
            && !cx.reduce_motion()
    }

    /// The `ui.mascot` cat moves now and then: one single-shot timer sleeps 2-5 s, and only when the cat is
    /// on screen (option on, group tabs, wide enough, window active, no "Reduce motion") does it show a
    /// frame for a moment and rest again: two redraws per movement, none otherwise.
    fn watch_mascot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| loop {
            let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as u64 ^ d.as_secs());
            let (wait, frame, hold) = crate::ui::mascot::next_event(seed);
            smol::Timer::after(std::time::Duration::from_secs(wait)).await;
            let moved = this.update_in(cx, |this, window, cx| {
                let on = Self::mascot_may_move(window, cx);
                if on {
                    this.mascot_frame = frame;
                    cx.notify();
                }
                on
            });
            match moved {
                Err(_) => break,
                Ok(false) => continue,
                Ok(true) => {}
            }
            smol::Timer::after(std::time::Duration::from_millis(hold)).await;
            if this
                .update_in(cx, |this, _, cx| {
                    this.mascot_frame = crate::ui::mascot::REST;
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
    }

    /// Re-scan changed directories about every 2 seconds while the tree is visible.
    fn watch_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| loop {
            smol::Timer::after(std::time::Duration::from_secs(2)).await;
            let alive = this.update_in(cx, |this, _, cx| {
                if this.tree_showing() {
                    // `filetree.root: auto`: follow the focused pane's cwd (a `cd` shows up
                    // within one tick; the process cwd needs no shell integration). A fixed
                    // root and an unchanged cwd are no-ops, so nothing reloads needlessly.
                    this.refresh_root_on_show(cx);
                    // Git status runs off the UI thread; picked up here and again shortly after.
                    let git_changed = this.git_poll();
                    this.git_watch.request(this.tree.root());
                    if this.tree.poll() || this.tree_rows.is_none() || git_changed {
                        this.tree_rows = None;
                        cx.notify();
                    }
                }
            });
            if alive.is_err() {
                break;
            }
            smol::Timer::after(std::time::Duration::from_millis(500)).await;
            let _ = this.update_in(cx, |this, _, cx| {
                if this.tree_showing() && this.git_poll() {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ---- groups -------------------------------------------------------

    // --- Issue list screen (#206) ---------------------------------------------------------------

    /// Directories whose GitHub `origin` becomes a repository candidate: every terminal pane's cwd.
    fn issue_scan_dirs(&self, cx: &App) -> Vec<PathBuf> {
        let dirs: Vec<PathBuf> = self
            .all_panes()
            .iter()
            .filter_map(|p| match p {
                Pane::Term(t) => t.read(cx).cwd(),
                _ => None,
            })
            .collect();
        dirs
    }

    /// Candidates = `github.repos` + what was discovered; the origin lookup is (re)started.
    fn refresh_issue_repos(&mut self, cx: &App) {
        self.issues.set_configured(config::get().github.repos.clone());
        let dirs = self.issue_scan_dirs(cx);
        self.origin_scan.request(&dirs);
    }

    fn open_issues(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_rename();
        self.issues_open = true;
        self.issues.menu_open = false;
        self.refresh_issue_repos(cx);
        if !self.issues.is_busy() {
            self.issues.reload();
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn close_issues(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.issues_open = false;
        self.issues.menu_open = false;
        self.focus_active(window, cx);
        cx.notify();
    }

    fn toggle_issues(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.issues_open {
            self.close_issues(window, cx);
        } else {
            self.open_issues(window, cx);
        }
    }

    fn reload_issues(&mut self, cx: &mut Context<Self>) {
        self.refresh_issue_repos(cx);
        self.issues.reload();
        cx.notify();
    }

    fn scroll_issues_to_cursor(&self) {
        self.issues_scroll.scroll_to_item(self.issues.cursor, ScrollStrategy::Nearest);
    }

    /// The row's issue was chosen (Enter / click): open its detail, bound to the repository selected now.
    fn open_issue_detail(&mut self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.issues.repos.selected().cloned() else { return };
        self.detail_body = None;
        self.detail = Some(crate::github::issue_detail::DetailState::open(
            crate::github::issue_detail::Target { repo, number },
            crate::github::gh_issues::GhClient::with_real_gh(),
        ));
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn detail_body_text(&self, cx: &App) -> String {
        self.detail_body.as_ref().map(|e| e.read(cx).contents()).unwrap_or_default()
    }

    /// Unsaved changes in the edit form.
    fn detail_dirty(&self, cx: &App) -> bool {
        let body = self.detail_body_text(cx);
        self.detail.as_ref().is_some_and(|d| d.is_dirty(&body))
    }

    /// Back to the list. With unsaved changes it asks first (`force` skips the question).
    fn leave_detail(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !force && self.detail_dirty(cx) {
            if let Some(d) = self.detail.as_mut() {
                d.leave_ask = true;
                d.leave_to_list = true;
            }
        } else {
            self.detail = None;
            self.detail_body = None;
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    /// Start editing: the body goes into an editor pane (the same editor as the files', in memory only).
    fn begin_issue_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.detail.as_mut() else { return };
        if !d.begin_edit() {
            return;
        }
        let body = d.issue.as_ref().map(|i| i.body.clone()).unwrap_or_default();
        let ed = cx.new(|cx| EditorPane::new(crate::editing::buffer::Buffer::from_text(&body), None, window, cx));
        cx.subscribe_in(&ed, window, |this, _, ev, window, cx| match ev {
            // Cmd+S in the body editor saves the issue (there is no file to save to).
            PaneEvent::NeedSavePath => this.save_issue(window, cx),
            PaneEvent::Notice(t) => this.set_notice(t.clone(), cx),
            PaneEvent::Changed => cx.notify(),
            _ => {}
        })
        .detach();
        self.detail_body = Some(ed);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn cancel_issue_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.detail_dirty(cx) {
            if let Some(d) = self.detail.as_mut() {
                d.leave_ask = true;
                d.leave_to_list = false;
            }
        } else {
            self.discard_issue_edit(window, cx);
        }
        cx.notify();
    }

    fn discard_issue_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            d.discard_edit();
        }
        self.detail_body = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn save_issue(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let body = self.detail_body_text(cx);
        if let Some(d) = self.detail.as_mut() {
            if let Some(draft) = d.draft.as_mut() {
                // A label typed but not yet confirmed counts.
                if let Some(i) = d.issue.clone() {
                    draft.commit_label(&i);
                }
            }
            d.start_save(&body);
        }
        cx.notify();
    }

    /// Keys of the detail / edit screen while the workspace holds the focus.
    fn on_detail_key(&mut self, ks: &gpui_kit::Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        use crate::github::issue_detail::{Field, Save};
        let m = &ks.modifiers;
        let Some(d) = self.detail.as_mut() else { return };
        let (asking, conflict, editing, field) = (d.leave_ask, matches!(d.save, Save::Conflict(_)), d.draft.is_some(), d.draft.as_ref().map(|x| x.field));
        match ks.key.as_str() {
            _ if d.saving() => return cx.stop_propagation(),
            "enter" if asking => {
                let to_list = d.leave_to_list;
                d.leave_ask = false;
                if to_list {
                    self.leave_detail(true, window, cx);
                } else {
                    self.discard_issue_edit(window, cx);
                }
            }
            "escape" if asking => d.leave_ask = false,
            _ if asking => return,
            "enter" if conflict => d.resolve_conflict(true),
            "escape" if conflict => d.resolve_conflict(false),
            _ if conflict => return,
            "s" if m.platform && editing => self.save_issue(window, cx),
            "escape" if editing => self.cancel_issue_edit(window, cx),
            "escape" => self.leave_detail(false, window, cx),
            "enter" if editing && field == Some(Field::Title) => {
                if let Some(x) = d.draft.as_mut() {
                    x.field = Field::Body;
                }
                if let Some(e) = &self.detail_body {
                    window.focus(&e.read(cx).focus_handle(cx), cx);
                }
            }
            "enter" if editing && field == Some(Field::Label) => {
                if let (Some(x), Some(i)) = (d.draft.as_mut(), d.issue.clone()) {
                    x.commit_label(&i);
                }
            }
            "backspace" if editing => {
                if let Some(x) = d.draft.as_mut() {
                    let s = match x.field {
                        Field::Title => &mut x.title,
                        Field::Label => &mut x.label_input,
                        Field::Body => return,
                    };
                    if m.platform { s.clear() } else { s.pop(); }
                }
            }
            "e" if !editing && !m.platform && !m.control => self.begin_issue_edit(window, cx),
            "r" if m.platform && !editing => d.reload(),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Keys while the Issue screen holds the focus. Printable text goes to the title filter via the input handler.
    fn on_issues_key(&mut self, ks: &gpui_kit::Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        if self.detail.is_some() {
            return self.on_detail_key(ks, window, cx);
        }
        let m = &ks.modifiers;
        if self.issues.adding.is_some() {
            // The "add a repository" input holds the keys; the text arrives via the input handler.
            match ks.key.as_str() {
                "enter" => match self.issues.commit_add() {
                    Ok(repo) => self.set_notice(format!("{repo} を追加しました"), cx),
                    Err(_) => {}
                },
                "escape" => self.issues.cancel_add(),
                "backspace" if m.platform => self.issues.adding = Some(String::new()),
                "backspace" => self.issues.pop_add(),
                "v" if m.platform => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        let one_line: String = t.chars().filter(|c| !c.is_control()).collect();
                        self.issues.push_add(one_line.trim());
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match ks.key.as_str() {
            "escape" => {
                if self.issues.menu_open {
                    self.issues.menu_open = false;
                } else if !self.issues.query.is_empty() {
                    self.issues.set_query(String::new());
                } else {
                    self.close_issues(window, cx);
                }
            }
            "up" => {
                self.issues.move_cursor(-1);
                self.scroll_issues_to_cursor();
            }
            "down" => {
                self.issues.move_cursor(1);
                self.scroll_issues_to_cursor();
            }
            "enter" => {
                if let Some(n) = self.issues.open_cursor() {
                    self.open_issue_detail(n, window, cx);
                }
            }
            "backspace" if m.platform => self.issues.set_query(String::new()),
            "backspace" => self.issues.pop_query(),
            "r" if m.platform => self.reload_issues(cx),
            // Printable text arrives via the input handler (IME aware).
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// While the screen is open: pick up the origin lookup and finished `gh` runs (off the UI thread), and
    /// look at the open directories again now and then.
    fn watch_issues(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let mut tick = 0u32;
            loop {
                smol::Timer::after(std::time::Duration::from_millis(250)).await;
                tick = tick.wrapping_add(1);
                let alive = this.update_in(cx, |this, _, cx| {
                    if !this.issues_open {
                        return;
                    }
                    let mut changed = false;
                    if let Some(found) = this.origin_scan.poll() {
                        if found != this.issue_discovered {
                            this.issue_discovered = found.clone();
                            this.issues.set_discovered(found);
                            changed = true;
                        }
                    }
                    if tick % 40 == 0 {
                        let dirs = this.issue_scan_dirs(cx);
                        this.origin_scan.request(&dirs);
                    }
                    if this.issues.poll() {
                        changed = true;
                    }
                    if let Some(d) = this.detail.as_mut() {
                        if d.poll() {
                            changed = true;
                        }
                        // Saved (or discarded): the edit form is gone, so is its editor.
                        if d.draft.is_none() && this.detail_body.is_some() {
                            this.detail_body = None;
                        }
                    }
                    if changed {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar = !self.sidebar;
        if self.tree_showing() {
            self.refresh_root_on_show(cx);
        }
        self.commit_rename();
        self.focus_active(window, cx);
        cx.notify();
    }

    fn new_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.issues_open = false;
        self.commit_rename();
        self.group_seq += 1;
        let pane = Pane::Term(self.new_pane(window, cx, None, None));
        self.groups.push(Group {
            name: format!("Group {}", self.group_seq),
            tabs: vec![TabState {
                title: None,
                name_mode: None,
                root: Node::Leaf(pane.clone()),
                active: pane,
            }],
            active_tab: 0,
            uid: next_group_uid(),
            side: None,
        });
        self.cur = self.groups.len() - 1;
        self.focus_active(window, cx);
        cx.notify();
    }

    fn select_group(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.groups.len() {
            self.issues_open = false;
            if self.renaming.as_ref().is_some_and(|(r, _)| *r != ix) {
                self.commit_rename();
            }
            self.cur = ix;
            if self.renaming.is_none() {
                self.focus_active(window, cx);
            }
            cx.notify();
        }
    }

    fn cycle_group(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.groups.len();
        if n == 0 {
            return;
        }
        let ix = (self.cur as isize + delta).rem_euclid(n as isize) as usize;
        self.commit_rename();
        self.select_group(ix, window, cx);
    }

    /// A group can go only while another one remains.
    fn can_delete_group(&self, ix: usize) -> bool {
        ix < self.groups.len() && self.groups.len() > 1
    }

    /// Delete a group and terminate every PTY in it. The last group cannot be deleted.
    fn delete_group(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_delete_group(ix) {
            return;
        }
        let ids: Vec<EntityId> = self.leaves_of(&Closing::Group(ix)).iter().map(Pane::id).collect();
        self.release_waiters(&ids);
        for t in &self.groups[ix].tabs {
            t.root.shutdown(cx);
        }
        self.remove_group_entry(ix, cx);
        self.drop_orphan_covered(cx);
        self.focus_active(window, cx);
        cx.notify();
    }

    fn start_rename(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.groups.len() {
            return;
        }
        self.cur = ix;
        self.renaming = Some((ix, self.groups[ix].name.clone()));
        // Keystrokes go to the workspace while editing.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn sidebar_px(&self) -> f32 {
        self.sidebar_width.unwrap_or(config::get().ui.sidebar_width)
    }

    fn commit_rename(&mut self) {
        self.rename_marked = None;
        if let Some((ix, text)) = self.renaming.take() {
            let text = text.trim();
            if !text.is_empty() {
                if let Some(g) = self.groups.get_mut(ix) {
                    g.name = text.chars().take(40).collect();
                }
            }
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if self.pane_drag.is_some() && ks.key == "escape" {
            // Esc aborts a pane drag.
            cx.stop_active_drag(window);
            self.pane_drag = None;
            self.pane_drop = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.large.is_some() {
            return self.on_large_key(ks, window, cx);
        }
        if self.confirm.is_some() {
            return self.on_confirm_key(ks, window, cx);
        }
        if self.prompt.is_some() {
            return self.on_prompt_key(ks, window, cx);
        }
        // The right panel takes keys only while it holds the focus (#183): with a pane focused, Space and the
        // other keys belong to the pane (this handler also sees the keys bubbling up from it).
        let panel_focused = self.focus_handle.is_focused(window);
        if self.issues_open && panel_focused && self.renaming.is_none() {
            return self.on_issues_key(ks, window, cx);
        }
        if self.renaming.is_some() {
            match ks.key.as_str() {
                "enter" => {
                    self.commit_rename();
                    self.focus_active(window, cx);
                }
                "escape" => {
                    self.renaming = None;
                    self.rename_marked = None;
                    self.focus_active(window, cx);
                }
                "backspace" => {
                    if let Some((_, t)) = self.renaming.as_mut() {
                        t.pop();
                    }
                }
                // Printable text arrives via the input handler (IME aware).
                _ => return,
            }
            // Enter/Esc/Backspace while not composing (the IME consumes them otherwise).
            cx.stop_propagation();
            cx.notify();
            return;
        }
    }

    /// Left edge of the tab strip in the top row: the sidebar's right edge (so the tabs sit over the panes), but never
    /// under the toggle button.
    fn top_tabs_x(&self) -> f32 {
        let sidebar = if self.sidebar { self.sidebar_px() } else { 0.0 };
        sidebar.max(titlebar_left() + TOPBAR_TOGGLE_W + TAB_BAR_PAD_X)
    }

    /// Top row (under the transparent title bar) and the group sidebar.
    fn render_chrome(&self, tree_rows: Option<Rc<Vec<Row>>>, tab_strip: Option<AnyElement>, window_w: f32, cx: &mut Context<Self>) -> (impl IntoElement + use<>, Option<AnyElement>) {
        let th = &config::get().theme;
        let towards = surface_towards(th);
        let (sel_text, dim_text) = sidebar_text(th);
        let (fg, fg_dim) = (hsla(sel_text), hsla(dim_text));
        let fg_faint = th.sidebar_faint.map(hsla).unwrap_or(fg_dim);
        let btn_bg = if ui_tokens::TOPBAR_BTN_SURFACE > 0.0 {
            hsla(mix(th.background, towards, ui_tokens::TOPBAR_BTN_SURFACE))
        } else {
            gpui_kit::hsla(0., 0., 0., 0.)
        };
        let btn_hover = hsla(mix(th.background, towards, ui_tokens::SURFACE_3));
        let top_bg = bg_alpha(mix(th.background, towards, ui_tokens::TOPBAR_SURFACE));
        let top_edge = hsla(mix(th.background, towards, ui_tokens::TOPBAR_BORDER));
        let this = cx.entity();

        let group_tabs_el = Self::group_tabs().then(|| self.render_group_tabs(cx));
        // The mascot yields to the tabs in a narrow window.
        let mascot_el = (Self::group_tabs() && config::get().ui.mascot && window_w >= crate::ui::mascot::MIN_WINDOW_PX)
            .then(|| mascot_element(self.mascot_frame, hsla(mix(th.foreground, th.background, ui_tokens::TEXT_FAINT)), hsla(th.background)));

        // Sidebar toggle: rounded grey button with a "window with sidebar" icon.
        let toggle = this.clone();
        let icon = div()
            .relative()
            .overflow_hidden()
            .w(px(15.))
            .h(px(11.))
            .rounded(px(3.5))
            .border(px(1.3))
            .border_color(fg_dim)
            .child(div().absolute().top_0().left_0().w(px(5.)).h_full().bg(fg_dim));
        let button = div()
            .id("sidebar-toggle")
            .flex_none()
            .w(px(TOPBAR_TOGGLE_W))
            .h(px(22.))
            .rounded(px(ui_tokens::radius_md()))
            .flex()
            .items_center()
            .justify_center()
            .bg(btn_bg)
            .hover(|h| h.bg(btn_hover))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                toggle.update(cx, |this, cx| this.toggle_sidebar(window, cx));
            })
            .child(icon);
        let top_row = div()
            .id("titlebar-row")
            .flex_none()
            .w_full()
            .h(px(topbar_height()))
            .pl(px(titlebar_left()))
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .bg(top_bg)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .when(ui_tokens::TOPBAR_BORDER > 0.0, |d| d.child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(top_edge)))
            .child(button)
            .children(group_tabs_el)
            .children(tab_strip)
            .children(mascot_el);

        if !self.sidebar {
            return (top_row, None);
        }
        let with_alpha = |c: u32| {
            let mut h = hsla(c);
            h.a = config::get().window.opacity;
            h
        };
        let side_bg = with_alpha(mix(th.background, towards, ui_tokens::SURFACE_1));
        // Fades a little darker toward the bottom (the mock's #0f1022 -> #0b0c1c).
        let side_bg_bottom = with_alpha(mix(th.background, towards, ui_tokens::SURFACE_1 * 0.45));
        let edge = hsla(mix(th.background, towards, ui_tokens::BORDER_SUBTLE));
        let sel_bg = hsla(mix(th.background, towards, ui_tokens::SURFACE_3));
        // Selected GROUPS / AGENTS row: `theme.sidebar_selected`, a thin accent border and a soft accent badge.
        let row_sel_bg = th.sidebar_selected.map(hsla).unwrap_or(sel_bg);
        let (accent_edge, accent_soft) = {
            let (mut e, mut s) = (hsla(accent_color()), hsla(accent_color()));
            e.a = 0.18;
            s.a = 0.14;
            (e, s)
        };
        let hover = hsla(mix(th.background, towards, ui_tokens::SURFACE_2));
        let tabs_on = Self::group_tabs();
        let groups_mode = tree_rows.is_none() && !tabs_on;
        let files_el = tree_rows.map(|rows| self.render_filetree(rows, cx));
        // The unselected label sits on the lifted track (SURFACE_3), so it needs more weight than TEXT_DIM.
        let seg_off = hsla(mix(sel_text, th.background, ui_tokens::TEXT_DIM / 2.0));
        let seg_btn = |label: &'static str, mode: session::SidebarMode| {
            let this = this.clone();
            let on = self.side_mode() == mode;
            div()
                .id(label)
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(ui_tokens::radius_md()))
                .text_size(px(11.))
                .text_color(if on { fg } else { seg_off })
                .when(on, |d| d.bg(sel_bg).font_weight(gpui_kit::FontWeight::MEDIUM))
                .when(!on, |d| d.hover(|h| h.bg(hover).text_color(fg)))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    this.update(cx, |t, cx| t.set_sidebar_mode(mode, window, cx));
                })
                .child(label)
        };
        let seg = div()
            .flex()
            .flex_row()
            .flex_none()
            .w_full()
            .h(px(24.))
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(ui_tokens::radius_lg()))
            .bg(btn_bg)
            .child(seg_btn("Groups", session::SidebarMode::Groups))
            .child(seg_btn("Files", session::SidebarMode::Files));
        let normal_count = self.groups.iter().count();
        let can_delete = normal_count > 1;
        let icons_on = config::get().ui.show_group_icons;
        let agents: Vec<Option<&'static crate::ui::agent_icons::IconRule>> =
            self.groups.iter().map(|g| if icons_on { self.group_agent(g, cx) } else { None }).collect();
        // Reserve the icon slot in every row once any group shows one, so the names line up.
        let any_icon = agents.iter().any(|a| a.is_some());
        let attn = hsla(th.attention);
        let done_c = hsla(th.attention_done);
        let name_color: Vec<Option<Hsla>> = self.groups.iter().map(|g| self.group_name_color(g, th)).collect();
        let meta_on = config::get().ui.show_tab_meta;
        let new_g = this.clone();
        let grab = this.clone();
        let reduce = cx.reduce_motion();
        let agents_on = (groups_mode || tabs_on) && config::get().ui.show_agent_sessions;
        let sessions: Vec<AgentSession> = if agents_on { self.agent_sessions(cx) } else { Vec::new() };
        let mut agent_counts: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
        for a in &sessions {
            *agent_counts.entry(a.uid).or_default() += 1;
        }
        let attn_soft = {
            let mut c = attn;
            c.a = 0.11;
            c
        };
        let attn_edge = {
            let mut c = attn;
            c.a = 0.22;
            c
        };
        let badge_dim = {
            let mut c = fg_dim;
            c.a = 0.12;
            c
        };
        let items = self.groups.iter().enumerate().map(|(i, g)| {
            let selected = i == self.cur;
            let sel = this.clone();
            let ren = this.clone();
            let del = this.clone();
            let drop_to = this.clone();
            let uid = g.uid;
            let editing = self.renaming.as_ref().filter(|(r, _)| *r == i).map(|(_, t)| t.clone());
            let count: usize = g.tabs.len();
            let (badge, meta_line) = self.group_meta(g);
            // `⎇ branch · N agents` (or `shell`) when AGENTS is on; else the branch / command summary.
            let meta_line = if agents_on {
                let n = agent_counts.get(&uid).copied().unwrap_or(0);
                let branch = self.tab_meta.get(&uid).and_then(|m| m.branch.clone()).map(|b| format!("⎇ {b} · "));
                Some(format!("{}{}", branch.unwrap_or_default(), if n == 0 { "shell".to_string() } else { format!("{n} agent{}", if n > 1 { "s" } else { "" }) }))
            } else {
                meta_line
            };
            let waiting = !selected && self.group_needs_attention(g);
            div()
                .id(ElementId::Integer(2000 + i as u64))
                .group("grp")
                .relative()
                .w_full()
                .h(px(if meta_on { 38. } else { 28. }))
                .flex_none()
                .px(px(8.))
                .rounded(px(ui_tokens::radius_md()))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(if selected { fg } else { fg_dim })
                .when(selected, |d| d.bg(row_sel_bg).border_1().border_color(accent_edge).when(ui_tokens::ACCENT_BAR > 0.0, |d| d.child(accent_bar_v())))
                .when(waiting, |d| d.bg(attn_soft).border_1().border_color(attn_edge))
                .when(!selected && !waiting, |d| d.hover(|h| h.bg(hover)))
                // A pane dropped on a group moves into it (its active tab).
                .drag_over::<PaneDrag>(move |s, _, _, _| s.bg(sel_bg))
                .on_drop::<PaneDrag>(move |d, window, cx| {
                    let id = d.id;
                    drop_to.update(cx, |this, cx| this.move_pane_to(id, MoveTo::Group(uid), window, cx));
                })
                .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                    let double = e.click_count >= 2;
                    sel.update(cx, |this, cx| {
                        if double {
                            this.start_rename(i, window, cx)
                        } else {
                            this.select_group(i, window, cx)
                        }
                    });
                })
                .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    ren.update(cx, |this, cx| this.start_rename(i, window, cx));
                })
                .when(any_icon, |d| d.child(group_icon_slot(agents[i], if selected { fg } else { fg_faint })))
                .child(match editing {
                    Some(t) => div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .flex()
                        .flex_row()
                        .whitespace_nowrap()
                        .text_color(fg)
                        .child(t)
                        .children(self.rename_marked.as_ref().map(|(m, _)| div().underline().child(m.clone())))
                        .child("▏"),
                    // With `show_tab_meta` the row has a second, dimmer line (branch / command); both lines
                    // end in `…` when the sidebar is narrow.
                    None if meta_on => div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .child(div().truncate().when_some(name_color[i], |d, c| d.text_color(c)).child(g.name.clone()))
                        .child(div().truncate().text_size(px(10.)).text_color(fg_faint).h(px(13.)).child(meta_line.unwrap_or_default())),
                    None => div().flex_1().min_w(px(0.)).truncate().when_some(name_color[i], |d, c| d.text_color(c)).child(g.name.clone()),
                })
                .when(meta_on, |d| d.child(activity_dot(badge, ElementId::from(("grp-badge", i as u64)), cx.reduce_motion(), th.attention_done)))
                .child(div().flex_none().px(px(4.)).rounded(px(ui_tokens::radius_sm())).bg(if selected { accent_soft } else { badge_dim }).text_size(px(10.)).text_color(if selected { hsla(accent_color()) } else { fg_faint }).child(count.to_string()))
                .when(can_delete, |d| {
                    d.child(
                        div()
                            .id(ElementId::Integer(3000 + i as u64))
                            .flex_none()
                            .size(px(16.))
                            .rounded(px(ui_tokens::radius_lg()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .invisible()
                            .group_hover("grp", |d| d.visible())
                            .hover(|h| h.bg(sel_bg))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                del.update(cx, |this, cx| this.request_close(Closing::Group(i), window, cx));
                            })
                            .child("×"),
                    )
                })
        });
        // AGENTS: Claude Code / agy sessions across all tabs of all normal groups (nothing when none).
        let focused_pane = self.groups.get(self.cur).and_then(|g| g.tabs.get(g.active_tab)).map(|t| t.active.id());
        let agents_el = Some(sessions).filter(|v| !v.is_empty()).map(|sessions| {
            let open = self.agents_open;
            let count = sessions.len();
            let two_line = meta_on;
            // Sessions come ordered by group; the first row of each group gets a group sub-heading.
            let firsts: Vec<bool> = sessions.iter().enumerate().map(|(i, s)| i == 0 || sessions[i - 1].uid != s.uid).collect();
            let rows = sessions.into_iter().enumerate().filter(|_| open).flat_map(|(i, s)| {
                let t = this.clone();
                let group_head = firsts[i].then(|| {
                    div()
                        .flex_none()
                        .h(px(20.))
                        .px(px(ui_tokens::ROW_PAD_X))
                        .flex()
                        .items_center()
                        .text_size(px(10.))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(fg_faint)
                        .child(div().truncate().child(s.group.clone()))
                        .into_any_element()
                });
                let id = s.id;
                let focused = focused_pane == Some(id);
                let label = format!("{} · {}", s.group, s.tab);
                let name_color = match s.activity {
                    Some(crate::ui::activity::Activity::Waiting) => attn,
                    Some(crate::ui::activity::Activity::Done) => done_c,
                    _ => if focused { fg } else { fg_dim },
                };
                let status_color = match s.activity {
                    Some(crate::ui::activity::Activity::Working) => hsla(working_color()),
                    Some(crate::ui::activity::Activity::Waiting) => attn,
                    Some(crate::ui::activity::Activity::Done) => done_c,
                    None => fg_faint,
                };
                let tag = if s.rule.name == "antigravity" { "agy".to_string() } else { s.rule.name.clone() };
                let brand = agent_brand_color(&s.rule.name).map(hsla).unwrap_or(fg_dim);
                let waiting = s.activity == Some(crate::ui::activity::Activity::Waiting);
                let row = div()
                    .id(ElementId::Name(format!("agent-session-{i}").into()))
                    .relative()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .h(px(if two_line { 36. } else { ui_tokens::ROW_H }))
                    .px(px(ui_tokens::ROW_PAD_X))
                    .rounded(px(ui_tokens::radius_md()))
                    .text_size(px(ui_tokens::TEXT_MD))
                    .text_color(name_color)
                    .when(focused, |d| d.bg(row_sel_bg).border_1().border_color(accent_edge).when(ui_tokens::ACCENT_BAR > 0.0, |d| d.child(accent_bar_v())))
                    .when(waiting, |d| d.bg(attn_soft).border_1().border_color(attn_edge))
                    .when(!focused && !waiting, |d| d.hover(|h| h.bg(hover)))
                    .cursor_pointer()
                    .tooltip({
                        let full = format!("{label} — {}", activity_text(s.activity));
                        move |_, cx| cx.new(|_| crate::editing::editor::PathTip(full.clone().into())).into()
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        t.update(cx, |t, cx| t.activate_pane(id, window, cx));
                    })
                    .on_mouse_down(MouseButton::Right, {
                        let (t, name) = (this.clone(), s.tab.clone());
                        move |e: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            t.update(cx, |t, cx| t.agent_menu_open(name.clone(), e.position, window, cx));
                        }
                    })
                    .child(group_icon_slot(Some(s.rule), brand))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(s.tab.clone()))
                            .when(two_line, |d| {
                                d.child(
                                    div()
                                        .h(px(13.))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(px(10.))
                                        .child(div().flex_none().px(px(4.)).rounded(px(ui_tokens::radius_sm())).bg(badge_dim).border_1().border_color({ let mut c = brand; c.a = 0.28; c }).text_color(brand).child(tag))
                                        .child(div().min_w(px(0.)).truncate().text_color(status_color).child(activity_text(s.activity))),
                                )
                            }),
                    )
                    .child(activity_dot(s.activity, ElementId::from(("agent-dot", i as u64)), reduce, th.attention_done))
                    .into_any_element();
                group_head.into_iter().chain(std::iter::once(row))
            });
            let head = section_head("agents-head", "AGENTS", count, true, open, (fg_dim, hover), None, {
                let t = this.clone();
                move |_, cx| {
                    t.update(cx, |t, cx| {
                        t.agents_open = !t.agents_open;
                        cx.notify();
                    });
                }
            });
            // The section grows with its rows and shrinks once the sidebar is full; the overflow scrolls inside it.
            div()
                .flex_shrink(1.)
                .min_h(px(0.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(section_divider(hsla(accent_color())))
                .child(head)
                .when(open, |d| {
                    // Rows scroll inside a capped area; a thin thumb on the right edge shows the position.
                    let max = f32::from(self.agents_scroll.max_offset().y);
                    let off = (-f32::from(self.agents_scroll.offset().y)).clamp(0., max.max(0.));
                    let view = f32::from(self.agents_scroll.bounds().size.height);
                    let thumb = (max > 0. && view > 0.).then(|| {
                        let len = (view * view / (view + max)).max(24.).min(view);
                        let top = (view - len) * if max > 0. { off / max } else { 0. };
                        let mut c = fg_faint;
                        c.a = 0.45;
                        div().absolute().top(px(top)).right(px(1.)).w(px(4.)).h(px(len)).rounded(px(2.)).bg(c)
                    });
                    d.child(
                        div()
                            .relative()
                            .flex_shrink(1.)
                            .min_h(px(0.))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("agents-rows")
                                    .track_scroll(&self.agents_scroll)
                                    .overflow_y_scroll()
                                    .min_h(px(0.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .children(rows),
                            )
                            .children(thumb),
                    )
                })
        });
        // Panes waiting for a permission, oldest first (nothing when none: no room is taken).
        let waiting_rows: Vec<AnyElement> = self
            .waiting_order
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let (id, t) = (*id, this.clone());
                div()
                    .id(ElementId::Name(format!("waiting-{i}").into()))
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .h(px(ui_tokens::ROW_H))
                    .px(px(ui_tokens::ROW_PAD_X))
                    .rounded(px(ui_tokens::radius_md()))
                    .text_size(px(ui_tokens::TEXT_MD))
                    .text_color(fg)
                    .hover(|h| h.bg(hover))
                    .tooltip({
                        let full = self.waiting_label(id, cx);
                        move |_, cx| cx.new(|_| crate::editing::editor::PathTip(full.clone().into())).into()
                    })
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        t.update(cx, |t, cx| t.activate_pane(id, window, cx));
                    })
                    .child(div().flex_none().size(px(6.)).rounded(px(3.)).bg(attn))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(self.waiting_label(id, cx)))
                    .into_any_element()
            })
            .collect();
        // The entry to the Issue screen: the top of the sidebar, with every `ui.tab_layout`.
        let issues_entry = {
            let on = self.issues_open;
            let t = this.clone();
            div()
                .id("issues-entry")
                .flex_none()
                .w_full()
                .h(px(ui_tokens::ROW_H + 4.))
                .px(px(ui_tokens::ROW_PAD_X))
                .mb(px(2.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .rounded(px(ui_tokens::radius_md()))
                .text_size(px(ui_tokens::TEXT_MD))
                .text_color(if on { fg } else { fg_dim })
                .when(on, |d| d.bg(sel_bg).font_weight(gpui_kit::FontWeight::MEDIUM))
                .when(!on, |d| d.hover(|h| h.bg(hover).text_color(fg)))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    t.update(cx, |t, cx| t.toggle_issues(window, cx));
                })
                .child(div().flex_none().w(px(14.)).flex().justify_center().text_size(px(12.)).child("◎"))
                .child("Issues")
        };
        let groups_open = self.groups_open;
        let sidebar = div()
            .id("sidebar")
            .flex_none()
            .relative()
            .w(px(self.sidebar_px()))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(config::get().ui.sidebar_padding))
            .bg(gpui_kit::linear_gradient(180., gpui_kit::linear_color_stop(side_bg, 0.), gpui_kit::linear_color_stop(side_bg_bottom, 1.)))
            .border_r_1()
            .border_color(edge)
            .child(issues_entry)
            .when(!tabs_on, |d| d.child(seg))
            .when(groups_mode, |d| {
                d
                .child(section_head(
                    "groups-head",
                    "GROUPS",
                    normal_count,
                    false,
                    self.groups_open,
                    (fg_dim, hover),
                    Some(
                        div()
                            .id("new-group")
                            .size(px(20.))
                            .rounded(px(ui_tokens::radius_md()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(15.))
                            .text_color(fg_dim)
                            .hover(|h| h.bg(hover).text_color(fg))
                            .tooltip(|_, cx| cx.new(|_| crate::editing::editor::PathTip("新しいグループ".into())).into())
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                new_g.update(cx, |this, cx| this.new_group(window, cx));
                            })
                            .child("+")
                            .into_any_element(),
                    ),
                    {
                        let t = this.clone();
                        move |_, cx| {
                            t.update(cx, |t, cx| {
                                t.groups_open = !t.groups_open;
                                cx.notify();
                            });
                        }
                    },
                ))
                    .children(items.filter(|_| groups_open))
            })
            .children(agents_el)
            .children(files_el)
            .when(!waiting_rows.is_empty(), |d| {
                d.child(
                    div()
                        .mt_auto()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .pt(px(6.))
                        .border_t_1()
                        .border_color(edge)
                        .child(div().h(px(ui_tokens::ROW_H)).px(px(ui_tokens::ROW_PAD_X)).flex().items_center().text_size(px(ui_tokens::TEXT_SM)).font_weight(gpui_kit::FontWeight::SEMIBOLD).text_color(attn).child("承認待ち"))
                        .children(waiting_rows),
                )
            })
            .child(
                // Drag handle on the right edge.
                div()
                    .id("sidebar-resize")
                    .absolute()
                    .top_0()
                    .right_0()
                    .h_full()
                    .w(px(SIDEBAR_GRAB))
                    .cursor_col_resize()
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        grab.update(cx, |this, cx| {
                            this.resizing_sidebar = true;
                            cx.notify();
                        });
                    }),
            )
            .into_any_element();
        (top_row, Some(sidebar))
    }

    /// `ui.group_tabs`: one tab per normal group in the title bar row, with a `+` button. Scrolls
    /// horizontally when the tabs do not fit.
    fn render_group_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = &config::get().theme;
        let towards = surface_towards(th);
        let fg = hsla(th.foreground);
        let fg_dim = hsla(mix(th.foreground, th.background, ui_tokens::TEXT_DIM));
        let sel_bg = hsla(mix(th.background, towards, ui_tokens::SURFACE_3));
        let hover = hsla(mix(th.background, towards, ui_tokens::SURFACE_2));
        let this = cx.entity();
        let icons_on = config::get().ui.show_group_icons;
        let can_delete = self.groups.iter().count() > 1;
        let tabs = self.groups.iter().enumerate().map(|(i, g)| {
            let selected = i == self.cur;
            let agent = if icons_on { self.group_agent(g, cx) } else { None };
            let name_color = self.group_name_color(g, th);
            let (badge, meta_line) = self.group_meta(g);
            let meta_on = config::get().ui.show_tab_meta;
            let editing = self.renaming.as_ref().filter(|(r, _)| *r == i).map(|(_, t)| t.clone());
            let (sel, ren, del, drop_to) = (this.clone(), this.clone(), this.clone(), this.clone());
            let uid = g.uid;
            let rename_cell = editing.is_some().then(|| self.gtab_rename_bounds.clone());
            div()
                .id(ElementId::Integer(2000 + i as u64))
                .group("gtab")
                // A pane dropped on a group's tab moves into that group (same as the sidebar row).
                .drag_over::<PaneDrag>(move |s, _, _, _| s.bg(sel_bg))
                .on_drop::<PaneDrag>(move |d, window, cx| {
                    let id = d.id;
                    drop_to.update(cx, |this, cx| this.move_pane_to(id, MoveTo::Group(uid), window, cx));
                })
                // Remember where the tab being renamed is, for the IME window.
                .when_some(rename_cell, |d, cell| d.on_prepaint(move |b, _, _| cell.set(Some(b))))
                .flex_none()
                .relative()
                .h(px(ui_tokens::ROW_H))
                .px(px(ui_tokens::ROW_PAD_X))
                .rounded(px(ui_tokens::radius_md()))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .when(selected && ui_tokens::ACCENT_BAR > 0.0, |d| d.child(accent_bar_v()))
                .text_size(px(12.))
                .whitespace_nowrap()
                .text_color(if selected { fg } else { fg_dim })
                .when(selected, |d| d.bg(sel_bg))
                .when(!selected, |d| d.hover(|h| h.bg(hover)))
                .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                    cx.stop_propagation();
                    let double = e.click_count >= 2;
                    sel.update(cx, |this, cx| {
                        if double {
                            this.start_rename(i, window, cx)
                        } else {
                            this.select_group(i, window, cx)
                        }
                    });
                })
                .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    cx.stop_propagation();
                    ren.update(cx, |this, cx| this.start_rename(i, window, cx));
                })
                .when_some(agent, |d, a| d.child(group_icon_slot(Some(a), if selected { fg } else { fg_dim })))
                .child(match editing {
                    Some(t) => div()
                        .flex()
                        .flex_row()
                        .text_color(fg)
                        .child(t)
                        .children(self.rename_marked.as_ref().map(|(m, _)| div().underline().child(m.clone())))
                        .child("▏"),
                    None => div().when_some(name_color, |d, c| d.text_color(c)).child(g.name.clone()),
                })
                .when_some(meta_line, |d, t| d.child(div().flex_none().max_w(px(140.)).truncate().text_size(px(10.)).text_color(fg_dim).child(t)))
                .when(meta_on && badge.is_some(), |d| d.child(activity_dot(badge, ElementId::from(("gtab-badge", i as u64)), cx.reduce_motion(), th.attention_done)))
                .when(can_delete, |d| {
                    d.child(
                        div()
                            .id(ElementId::Integer(3000 + i as u64))
                            .flex_none()
                            .size(px(16.))
                            .rounded(px(ui_tokens::radius_lg()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!selected, |d| d.invisible().group_hover("gtab", |d| d.visible()))
                            .hover(|h| h.bg(sel_bg))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                del.update(cx, |this, cx| this.request_close(Closing::Group(i), window, cx));
                            })
                            .child("×"),
                    )
                })
        });
        let new_g = this.clone();
        // Keep the selected group's tab in view: scroll to it once whenever the selection changes. Children of the
        // strip: group tabs..., `+`.
        if self.gtab_seen.get() != Some(self.cur) {
            self.gtab_seen.set(Some(self.cur));
            self.gtab_scroll.scroll_to_item(self.cur);
        }
        div()
            .id("group-tabs")
            .track_scroll(&self.gtab_scroll)
            .flex_1()
            .min_w(px(0.))
            .h_full()
            // Start at the left edge of the tab bar below (after the sidebar), but not under the toggle button.
            .ml(px(((if self.sidebar { self.sidebar_px() } else { 0.0 }) + TAB_BAR_PAD_X).max(titlebar_left() + 30.0 + 8.0) - titlebar_left() - 30.0))
            .pr(px(8.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.))
            .overflow_x_scroll()
            .children(tabs)
            .child(
                div()
                    .id("new-group")
                    .flex_none()
                    .size(px(22.))
                    .rounded(px(ui_tokens::radius_md()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(15.))
                    .text_color(fg)
                    .hover(|h| h.bg(hover))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        new_g.update(cx, |this, cx| this.new_group(window, cx));
                    })
                    .child("+"),
            )
            .into_any_element()
    }

    /// The sidebar's file tree: root bar (path, refresh, match pane, reveal) and the rows.
    /// The Issue list screen (#206): repository switch, state filter, title filter and the rows. It replaces the
    /// tab area while open.
    fn render_issues(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.detail.is_some() {
            return self.render_issue_detail(cx);
        }
        use crate::github::gh_issues::{IssueState, StateFilter};
        use crate::github::issues_screen::{describe_error, short_time, Load};
        let th = &config::get().theme;
        let towards = surface_towards(th);
        let (sel_text, dim_text) = sidebar_text(th);
        let (fg, fg_dim) = (hsla(sel_text), hsla(dim_text));
        let faint = hsla(mix(th.foreground, th.background, ui_tokens::TEXT_FAINT));
        let panel = hsla(mix(th.background, towards, ui_tokens::SURFACE_1));
        let sel_bg = hsla(mix(th.background, towards, ui_tokens::SURFACE_3));
        let hover = hsla(mix(th.background, towards, ui_tokens::SURFACE_2));
        let edge = hsla(mix(th.background, towards, ui_tokens::BORDER_SUBTLE));
        let outline = hsla(mix(th.background, towards, ui_tokens::BORDER));
        let accent = hsla(accent_color());
        let open_c = hsla(th.ansi[2]);
        let closed_c = hsla(th.attention_done);
        let this = cx.entity();
        let st = &self.issues;

        // Repository switch: always names the selected repository, even with a single candidate.
        let selected = st.repos.selected().map(|r| r.to_string());
        let repo_btn = {
            let t = this.clone();
            div()
                .id("issues-repo")
                .flex_none()
                .max_w(px(260.))
                .h(px(24.))
                .px(px(8.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .rounded(px(ui_tokens::radius_md()))
                .border_1()
                .border_color(outline)
                .text_size(px(ui_tokens::TEXT_MD))
                .text_color(if selected.is_some() { fg } else { fg_dim })
                .cursor_pointer()
                .hover(|h| h.bg(hover))
                .tooltip(|_, cx| cx.new(|_| crate::editing::editor::PathTip("リポジトリの切り替え・追加".into())).into())
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    t.update(cx, |t, cx| {
                        t.issues.menu_open = !t.issues.menu_open;
                        t.issues.cancel_add();
                        cx.notify();
                    });
                })
                .child(div().min_w(px(0.)).truncate().child(selected.clone().unwrap_or_else(|| "リポジトリ未設定".into())))
                .child(div().flex_none().text_size(px(10.)).text_color(fg_dim).child("▾"))
        };
        let seg_btn = |label: &'static str, f: StateFilter| {
            let t = this.clone();
            let on = st.filter == f;
            div()
                .id(label)
                .px(px(8.))
                .h_full()
                .flex()
                .items_center()
                .rounded(px(ui_tokens::radius_md()))
                .text_size(px(11.))
                .text_color(if on { fg } else { fg_dim })
                .when(on, |d| d.bg(sel_bg).font_weight(gpui_kit::FontWeight::MEDIUM))
                .when(!on, |d| d.hover(|h| h.bg(hover).text_color(fg)))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    t.update(cx, |t, cx| {
                        t.issues.set_filter(f);
                        cx.notify();
                    });
                })
                .child(label)
        };
        let seg = div()
            .flex_none()
            .h(px(24.))
            .p(px(2.))
            .gap(px(2.))
            .flex()
            .flex_row()
            .rounded(px(ui_tokens::radius_lg()))
            .bg(hover)
            .child(seg_btn("open", StateFilter::Open))
            .child(seg_btn("closed", StateFilter::Closed))
            .child(seg_btn("all", StateFilter::All));
        let query_box = div()
            .id("issues-query")
            .flex_1()
            .min_w(px(80.))
            .h(px(24.))
            .px(px(8.))
            .flex()
            .flex_row()
            .items_center()
            .rounded(px(ui_tokens::radius_md()))
            .border_1()
            .border_color(outline)
            .text_size(px(ui_tokens::TEXT_MD))
            .whitespace_nowrap()
            .overflow_hidden()
            .child(if st.query.is_empty() {
                div().text_color(faint).child("題・ラベル・#番号で絞り込み").into_any_element()
            } else {
                div().text_color(fg).child(format!("{}▏", st.query)).into_any_element()
            });
        let reload = {
            let t = this.clone();
            div()
                .id("issues-reload")
                .flex_none()
                .size(px(24.))
                .rounded(px(ui_tokens::radius_md()))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(fg_dim)
                .hover(|h| h.bg(hover).text_color(fg))
                .tooltip(|_, cx| cx.new(|_| crate::editing::editor::PathTip("再読み込み (⌘R)".into())).into())
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    t.update(cx, |t, cx| t.reload_issues(cx));
                })
                .child("↻")
        };
        let visible = st.visible();
        let count_text = match &st.load {
            Load::Loading => "読み込み中…".to_string(),
            Load::Loaded if st.query.trim().is_empty() => format!("{} 件", st.list.len()),
            Load::Loaded => format!("{} / {} 件", visible.len(), st.list.len()),
            _ => String::new(),
        };
        let header = div()
            .flex_none()
            .w_full()
            .h(px(40.))
            .px(px(12.))
            .gap(px(8.))
            .flex()
            .flex_row()
            .items_center()
            .border_b_1()
            .border_color(edge)
            .child(repo_btn)
            .child(seg)
            .child(query_box)
            .child(div().flex_none().min_w(px(64.)).text_size(px(11.)).text_color(fg_dim).child(count_text))
            .child(reload);

        // The body: the rows, or what stands in their place (one message per kind of failure).
        let message = |head: String, hint: String, detail: Option<String>| {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .px(px(24.))
                .child(div().text_size(px(14.)).text_color(fg).child(head))
                .when(!hint.is_empty(), |d| d.child(div().text_size(px(ui_tokens::TEXT_MD)).text_color(fg_dim).child(hint)))
                .when_some(detail, |d, m| d.child(div().max_w(px(560.)).text_size(px(11.)).text_color(faint).child(m)))
                .into_any_element()
        };
        let body = match &st.load {
            Load::NoRepo => message(
                "対象のリポジトリがありません".into(),
                "左上の「リポジトリ未設定 ▾」から owner/name を追加するか、設定の `github.repos` に書いてください".into(),
                None,
            ),
            Load::Failed(e) => {
                let (head, hint) = describe_error(e);
                let detail = e.to_string();
                message(head.into(), hint.into(), (!detail.trim().is_empty() && !matches!(e, crate::github::gh_issues::GhError::NotInstalled)).then_some(detail))
            }
            Load::Loading if st.list.is_empty() => message("読み込み中…".into(), String::new(), None),
            _ if visible.is_empty() => {
                let head = if st.list.is_empty() { "Issue がありません" } else { "一致する Issue がありません" };
                message(head.into(), String::new(), None)
            }
            _ => {
                #[derive(Clone)]
                struct Row {
                    number: u64,
                    title: String,
                    state: IssueState,
                    labels: Vec<(String, Option<u32>)>,
                    assignees: String,
                    updated: String,
                }
                let rows: Rc<Vec<Row>> = Rc::new(
                    visible
                        .iter()
                        .map(|i| Row {
                            number: i.number,
                            title: i.title.clone(),
                            state: i.state,
                            labels: i.labels.iter().take(3).map(|l| (l.name.clone(), l.color.as_deref().and_then(|c| u32::from_str_radix(c, 16).ok()))).collect(),
                            assignees: i.assignees.iter().map(|a| format!("@{a}")).collect::<Vec<_>>().join(" "),
                            updated: short_time(&i.updated_at),
                        })
                        .collect(),
                );
                let cursor = st.cursor;
                let row_this = this.clone();
                uniform_list("issues-rows", rows.len(), move |range, _, _| {
                    range
                        .map(|ix| {
                            let r = &rows[ix];
                            let t = row_this.clone();
                            let on = ix == cursor;
                            let (state_text, state_c) = match r.state {
                                IssueState::Open => ("● open", open_c),
                                IssueState::Closed => ("✓ closed", closed_c),
                            };
                            div()
                                .id(ElementId::NamedInteger("issue-row".into(), ix as u64))
                                .w_full()
                                .h(px(30.))
                                .px(px(12.))
                                .gap(px(10.))
                                .flex()
                                .flex_row()
                                .items_center()
                                .rounded(px(ui_tokens::radius_sm()))
                                .text_size(px(ui_tokens::TEXT_MD))
                                .when(on, |d| d.bg(sel_bg))
                                .when(!on, |d| d.hover(|h| h.bg(hover)))
                                .when(on && ui_tokens::ACCENT_BAR > 0.0, |d| d.child(div().absolute().left_0().top(px(5.)).bottom(px(5.)).w(px(ui_tokens::ACCENT_BAR)).rounded(px(1.)).bg(accent)))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    t.update(cx, |t, cx| {
                                        if let Some(n) = t.issues.open_row(ix) {
                                            t.open_issue_detail(n, window, cx);
                                        }
                                        cx.notify();
                                    });
                                })
                                .child(div().flex_none().w(px(52.)).text_color(fg_dim).child(format!("#{}", r.number)))
                                .child(div().flex_1().min_w(px(0.)).truncate().text_color(fg).child(r.title.clone()))
                                .child(div().flex_none().flex().flex_row().gap(px(6.)).children(r.labels.iter().map(|(name, color)| {
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_size(px(11.))
                                        .text_color(fg_dim)
                                        .child(div().size(px(7.)).rounded(px(4.)).bg(color.map(hsla).unwrap_or(fg_dim)))
                                        .child(name.clone())
                                })))
                                .child(div().flex_none().w(px(120.)).truncate().text_size(px(11.)).text_color(fg_dim).child(r.assignees.clone()))
                                .child(div().flex_none().w(px(62.)).text_size(px(11.)).text_color(state_c).child(state_text))
                                .child(div().flex_none().w(px(104.)).text_size(px(11.)).text_color(fg_dim).child(r.updated.clone()))
                        })
                        .collect::<Vec<_>>()
                })
                .track_scroll(&self.issues_scroll)
                .size_full()
                .into_any_element()
            }
        };

        // The repository drop-down, drawn over the list.
        let menu = st.menu_open.then(|| {
            div()
                .id("issues-repo-menu")
                .absolute()
                .top(px(38.))
                .left(px(12.))
                .w(px(300.))
                .max_h(px(320.))
                .overflow_y_scroll()
                .p(px(4.))
                .flex()
                .flex_col()
                .gap(px(1.))
                .rounded(px(ui_tokens::radius_lg()))
                .bg(panel)
                .border_1()
                .border_color(outline)
                .shadow_md()
                .children(st.repos.candidates().iter().enumerate().map(|(i, r)| {
                    let t = this.clone();
                    let target = r.clone();
                    let on = selected.as_deref() == Some(r.to_string().as_str());
                    div()
                        .id(ElementId::NamedInteger("issues-repo-item".into(), i as u64))
                        .h(px(26.))
                        .px(px(8.))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(ui_tokens::radius_sm()))
                        .text_size(px(ui_tokens::TEXT_MD))
                        .text_color(if on { fg } else { fg_dim })
                        .when(on, |d| d.bg(sel_bg))
                        .when(!on, |d| d.hover(|h| h.bg(hover).text_color(fg)))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            let target = target.clone();
                            t.update(cx, |t, cx| {
                                t.issues.select_repo(&target);
                                cx.notify();
                            });
                        })
                        .child(div().flex_none().w(px(12.)).child(if on { "✓" } else { "" }))
                        .child(div().flex_1().min_w(px(0.)).truncate().child(r.to_string()))
                        .when(st.is_removable(r), |d| {
                            let (t, repo) = (this.clone(), r.clone());
                            d.child(
                                div()
                                    .id(ElementId::NamedInteger("issues-repo-remove".into(), i as u64))
                                    .flex_none()
                                    .size(px(18.))
                                    .rounded(px(ui_tokens::radius_sm()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(fg_dim)
                                    .hover(|h| h.bg(sel_bg).text_color(fg))
                                    .tooltip(|_, cx| cx.new(|_| crate::editing::editor::PathTip("一覧から外す".into())).into())
                                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                        cx.stop_propagation();
                                        let repo = repo.clone();
                                        t.update(cx, |t, cx| {
                                            t.issues.remove_added(&repo);
                                            cx.notify();
                                        });
                                    })
                                    .child("×"),
                            )
                        })
                }))
                .child(div().h(px(1.)).my(px(3.)).bg(edge))
                .child(match &st.adding {
                    Some(text) => div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .px(px(4.))
                        .pb(px(4.))
                        .child(
                            div()
                                .w_full()
                                .min_h(px(26.))
                                .px(px(8.))
                                .flex()
                                .items_center()
                                .rounded(px(ui_tokens::radius_sm()))
                                .border_1()
                                .border_color(accent)
                                .text_size(px(ui_tokens::TEXT_MD))
                                .child(if text.is_empty() {
                                    div().text_color(faint).child("owner/name または GitHub の URL").into_any_element()
                                } else {
                                    div().text_color(fg).child(format!("{text}▏")).into_any_element()
                                }),
                        )
                        .child(div().text_size(px(11.)).text_color(if st.add_error.is_some() { hsla(th.ansi[1]) } else { faint }).child(st.add_error.clone().unwrap_or_else(|| "Enter で追加、Esc でやめる".into())))
                        .into_any_element(),
                    None => {
                        let t = this.clone();
                        div()
                            .id("issues-repo-add")
                            .h(px(26.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded(px(ui_tokens::radius_sm()))
                            .text_size(px(ui_tokens::TEXT_MD))
                            .text_color(fg_dim)
                            .hover(|h| h.bg(hover).text_color(fg))
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                t.update(cx, |t, cx| {
                                    t.issues.start_add();
                                    // The click must hand the keys (and the IME input handler) to the screen.
                                    window.focus(&t.focus_handle, cx);
                                    cx.notify();
                                });
                            })
                            .child(div().flex_none().w(px(12.)).child("+"))
                            .child("リポジトリを追加…")
                            .into_any_element()
                    }
                })
        });

        div()
            .id("issues-screen")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(bg_alpha(th.background))
            .text_color(fg)
            .child(header)
            .child(div().flex_1().min_h(px(0.)).w_full().p(px(6.)).child(body))
            .children(menu)
            .into_any_element()
    }

    /// The Issue detail screen and, once "edit" is pressed, the edit form (#207).
    fn render_issue_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::github::gh_issues::IssueState;
        use crate::github::issue_detail::{Field, Save, View};
        use crate::github::issues_screen::{describe_error, short_time};
        let Some(d) = self.detail.as_ref() else { return div().into_any_element() };
        let th = &config::get().theme;
        let towards = surface_towards(th);
        let (sel_text, dim_text) = sidebar_text(th);
        let (fg, fg_dim) = (hsla(sel_text), hsla(dim_text));
        let faint = hsla(mix(th.foreground, th.background, ui_tokens::TEXT_FAINT));
        let sel_bg = hsla(mix(th.background, towards, ui_tokens::SURFACE_3));
        let hover = hsla(mix(th.background, towards, ui_tokens::SURFACE_2));
        let edge = hsla(mix(th.background, towards, ui_tokens::BORDER_SUBTLE));
        let outline = hsla(mix(th.background, towards, ui_tokens::BORDER));
        let accent = hsla(accent_color());
        let err_c = hsla(th.ansi[1]);
        let open_c = hsla(th.ansi[2]);
        let closed_c = hsla(th.attention_done);
        let this = cx.entity();
        let editing = d.draft.is_some();
        let busy = d.saving();

        let btn = |id: &'static str, label: &'static str, on: bool, f: fn(&mut Workspace, &mut Window, &mut Context<Workspace>)| {
            let t = this.clone();
            div()
                .id(id)
                .flex_none()
                .h(px(24.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(ui_tokens::radius_md()))
                .border_1()
                .border_color(outline)
                .text_size(px(ui_tokens::TEXT_MD))
                .text_color(if on { fg } else { fg_dim })
                .when(on, |d| d.hover(|h| h.bg(hover)).cursor_pointer())
                .when(!on, |d| d.opacity(ui_tokens::DISABLED_OPACITY))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    if on {
                        t.update(cx, |t, cx| f(t, window, cx));
                    }
                })
                .child(label)
        };

        let loaded = d.view == View::Loaded && d.issue.is_some();
        let url = d.issue.as_ref().map(|i| i.url.clone()).unwrap_or_default();
        let (url_open, url_copy) = (url.clone(), url);
        let header = div()
            .flex_none()
            .w_full()
            .h(px(40.))
            .px(px(12.))
            .gap(px(8.))
            .flex()
            .flex_row()
            .items_center()
            .border_b_1()
            .border_color(edge)
            .child(btn("issue-back", "‹ 一覧", !busy, |t, w, cx| t.leave_detail(false, w, cx)))
            .child(div().flex_1().min_w(px(0.)).truncate().text_size(px(ui_tokens::TEXT_MD)).text_color(fg_dim).child(format!("{} #{}", d.target.repo, d.target.number)))
            .when(!editing, |h| {
                let (t_open, t_copy) = (this.clone(), this.clone());
                h.child(btn("issue-edit", "編集 (E)", loaded, |t, w, cx| t.begin_issue_edit(w, cx)))
                    .child(
                        div()
                            .id("issue-url-open")
                            .flex_none()
                            .h(px(24.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded(px(ui_tokens::radius_md()))
                            .border_1()
                            .border_color(outline)
                            .text_size(px(ui_tokens::TEXT_MD))
                            .text_color(fg_dim)
                            .when(loaded, |d| d.hover(|h| h.bg(hover)).cursor_pointer())
                            .when(!loaded, |d| d.opacity(ui_tokens::DISABLED_OPACITY))
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                cx.stop_propagation();
                                if !url_open.is_empty() {
                                    t_open.update(cx, |_, cx| cx.open_url(&url_open));
                                }
                            })
                            .child("GitHub で開く"),
                    )
                    .child(
                        div()
                            .id("issue-url-copy")
                            .flex_none()
                            .h(px(24.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded(px(ui_tokens::radius_md()))
                            .border_1()
                            .border_color(outline)
                            .text_size(px(ui_tokens::TEXT_MD))
                            .text_color(fg_dim)
                            .when(loaded, |d| d.hover(|h| h.bg(hover)).cursor_pointer())
                            .when(!loaded, |d| d.opacity(ui_tokens::DISABLED_OPACITY))
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                cx.stop_propagation();
                                if !url_copy.is_empty() {
                                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(url_copy.clone()));
                                    t_copy.update(cx, |t, cx| t.set_notice("URL をコピーしました".into(), cx));
                                }
                            })
                            .child("URL をコピー"),
                    )
                    .child(btn("issue-reload", "↻", !busy, |t, _, cx| {
                        if let Some(d) = t.detail.as_mut() {
                            d.reload();
                        }
                        cx.notify();
                    }))
            })
            .when(editing, |h| {
                h.child(btn("issue-save", "保存 (⌘S)", !busy, |t, w, cx| t.save_issue(w, cx)))
                    .child(btn("issue-cancel", "キャンセル", !busy, |t, w, cx| t.cancel_issue_edit(w, cx)))
            });

        // Banners: saving, the failure of a save (the form stays), the conflict and the discard questions.
        let bar = |c: Hsla, text: String, actions: Vec<AnyElement>| {
            div()
                .flex_none()
                .w_full()
                .min_h(px(30.))
                .px(px(12.))
                .py(px(4.))
                .gap(px(8.))
                .flex()
                .flex_row()
                .items_center()
                .border_b_1()
                .border_color(edge)
                .text_size(px(ui_tokens::TEXT_MD))
                .text_color(c)
                .child(div().flex_1().min_w(px(0.)).child(text))
                .children(actions)
                .into_any_element()
        };
        let banner = if d.leave_ask {
            Some(bar(
                err_c,
                "保存していない変更があります。破棄しますか?".into(),
                vec![
                    btn("issue-discard", "破棄 (Enter)", true, |t, w, cx| {
                        let to_list = t.detail.as_ref().is_some_and(|d| d.leave_to_list);
                        if let Some(d) = t.detail.as_mut() {
                            d.leave_ask = false;
                        }
                        if to_list { t.leave_detail(true, w, cx) } else { t.discard_issue_edit(w, cx) }
                    })
                    .into_any_element(),
                    btn("issue-keep", "続ける (Esc)", true, |t, _, cx| {
                        if let Some(d) = t.detail.as_mut() {
                            d.leave_ask = false;
                        }
                        cx.notify();
                    })
                    .into_any_element(),
                ],
            ))
        } else {
            match &d.save {
                Save::Checking | Save::Writing | Save::Refreshing => Some(bar(fg_dim, "保存中…".into(), vec![])),
                Save::Conflict(r) => Some(bar(
                    err_c,
                    format!("保存前に GitHub 側でこの Issue が更新されています ({})。上書きして保存しますか?", short_time(&r.updated_at)),
                    vec![
                        btn("issue-overwrite", "上書きして保存 (Enter)", true, |t, _, cx| {
                            if let Some(d) = t.detail.as_mut() {
                                d.resolve_conflict(true);
                            }
                            cx.notify();
                        })
                        .into_any_element(),
                        btn("issue-no-overwrite", "キャンセル (Esc)", true, |t, _, cx| {
                            if let Some(d) = t.detail.as_mut() {
                                d.resolve_conflict(false);
                            }
                            cx.notify();
                        })
                        .into_any_element(),
                    ],
                )),
                Save::Failed(e) => {
                    let (head, _) = describe_error(e);
                    let msg = e.to_string();
                    let text = if matches!(e, crate::github::gh_issues::GhError::Invalid(_)) { msg } else { format!("保存に失敗しました: {head} — {msg} (入力は残してあります)") };
                    Some(bar(err_c, text, vec![]))
                }
                Save::Idle => None,
            }
        };

        let md = |text: &str| -> AnyElement {
            let blocks = crate::editing::markdown_preview::parse(text);
            let lookup: std::rc::Rc<dyn Fn(u64, &str) -> crate::editing::markdown_view::Diagram> = std::rc::Rc::new(|_, _| crate::editing::markdown_view::Diagram::Pending);
            let st = crate::editing::markdown_view::Style::from_config(config::get(), lookup, Default::default());
            crate::editing::markdown_view::render(&blocks, &st)
        };
        let chip = |name: String, color: Option<u32>, struck: bool| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .px(px(6.))
                .h(px(20.))
                .rounded(px(ui_tokens::radius_sm()))
                .border_1()
                .border_color(outline)
                .text_size(px(11.))
                .text_color(if struck { faint } else { fg })
                .when(struck, |d| d.line_through())
                .child(div().size(px(7.)).rounded(px(4.)).bg(color.map(hsla).unwrap_or(fg_dim)))
                .child(name)
        };
        let state_badge = |s: IssueState| {
            let (txt, c) = match s {
                IssueState::Open => ("● open", open_c),
                IssueState::Closed => ("✓ closed", closed_c),
            };
            div().flex_none().text_size(px(12.)).text_color(c).child(txt)
        };

        let body: AnyElement = match (&d.view, &d.issue) {
            (View::Failed(e), _) => {
                let (head, hint) = describe_error(e);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(div().text_size(px(14.)).text_color(fg).child(head))
                    .when(!hint.is_empty(), |d| d.child(div().text_size(px(ui_tokens::TEXT_MD)).text_color(fg_dim).child(hint)))
                    .child(div().max_w(px(560.)).text_size(px(11.)).text_color(faint).child(e.to_string()))
                    .into_any_element()
            }
            (View::Loading, None) | (_, None) => div().size_full().flex().items_center().justify_center().text_color(fg_dim).child("読み込み中…").into_any_element(),
            (_, Some(issue)) => {
                let mut col = div().id("issue-detail-body").size_full().overflow_y_scroll().px(px(24.)).py(px(16.)).flex().flex_col().gap(px(12.));
                match &d.draft {
                    None => {
                        col = col
                            .child(div().text_size(px(18.)).font_weight(gpui_kit::FontWeight::SEMIBOLD).text_color(fg).child(issue.title.clone()))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(state_badge(issue.state))
                                    .children(issue.labels.iter().map(|l| chip(l.name.clone(), l.color.as_deref().and_then(|c| u32::from_str_radix(c, 16).ok()), false)))
                                    .when(!issue.assignees.is_empty(), |d| {
                                        d.child(div().text_size(px(11.)).text_color(fg_dim).child(issue.assignees.iter().map(|a| format!("@{a}")).collect::<Vec<_>>().join(" ")))
                                    })
                                    .child(div().text_size(px(11.)).text_color(faint).child(format!("更新 {}", short_time(&issue.updated_at)))),
                            )
                            .child(if issue.body.trim().is_empty() {
                                div().text_color(faint).child("(本文なし)").into_any_element()
                            } else {
                                md(&issue.body)
                            })
                            .child(div().pt(px(8.)).border_t_1().border_color(edge).text_size(px(12.)).font_weight(gpui_kit::FontWeight::SEMIBOLD).text_color(fg_dim).child(format!("コメント ({})", issue.comments.len())))
                            .children(issue.comments.iter().map(|c| {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .p(px(10.))
                                    .rounded(px(ui_tokens::radius_md()))
                                    .border_1()
                                    .border_color(edge)
                                    .child(div().text_size(px(11.)).text_color(fg_dim).child(format!("{} · {}", c.author.as_deref().map(|a| format!("@{a}")).unwrap_or_else(|| "(削除されたユーザー)".into()), short_time(&c.created_at))))
                                    .child(md(&c.body))
                            }));
                    }
                    Some(draft) => {
                        let field_box = |id: &'static str, f: Field, text: String, placeholder: &'static str| {
                            let t = this.clone();
                            let on = draft.field == f;
                            div()
                                .id(id)
                                .w_full()
                                .min_h(px(28.))
                                .px(px(8.))
                                .flex()
                                .items_center()
                                .rounded(px(ui_tokens::radius_md()))
                                .border_1()
                                .border_color(if on { accent } else { outline })
                                .text_size(px(ui_tokens::TEXT_LG))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cx.stop_propagation();
                                    t.update(cx, |t, cx| {
                                        if let Some(x) = t.detail.as_mut().and_then(|d| d.draft.as_mut()) {
                                            x.field = f;
                                        }
                                        window.focus(&t.focus_handle, cx);
                                        cx.notify();
                                    });
                                })
                                .child(if text.is_empty() {
                                    div().text_color(faint).child(placeholder).into_any_element()
                                } else {
                                    div().text_color(fg).child(if on { format!("{text}▏") } else { text }).into_any_element()
                                })
                        };
                        let state_btn = |label: &'static str, s: IssueState| {
                            let t = this.clone();
                            let on = draft.state == s;
                            div()
                                .id(label)
                                .px(px(10.))
                                .h_full()
                                .flex()
                                .items_center()
                                .rounded(px(ui_tokens::radius_md()))
                                .text_size(px(11.))
                                .text_color(if on { fg } else { fg_dim })
                                .when(on, |d| d.bg(sel_bg).font_weight(gpui_kit::FontWeight::MEDIUM))
                                .when(!on, |d| d.hover(|h| h.bg(hover).text_color(fg)))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                    cx.stop_propagation();
                                    t.update(cx, |t, cx| {
                                        if let Some(x) = t.detail.as_mut().and_then(|d| d.draft.as_mut()) {
                                            x.state = s;
                                        }
                                        cx.notify();
                                    });
                                })
                                .child(label)
                        };
                        let label_chips = issue.labels.iter().map(|l| {
                            let t = this.clone();
                            let name = l.name.clone();
                            let struck = draft.remove.contains(&l.name);
                            chip(l.name.clone(), l.color.as_deref().and_then(|c| u32::from_str_radix(c, 16).ok()), struck)
                                .id(ElementId::Name(format!("lbl-{}", l.name).into()))
                                .cursor_pointer()
                                .hover(|h| h.bg(hover))
                                .tooltip(move |_, cx| cx.new(|_| crate::editing::editor::PathTip(if struck { "クリックで削除を取り消す" } else { "クリックで削除する" }.into())).into())
                                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                    cx.stop_propagation();
                                    let name = name.clone();
                                    t.update(cx, |t, cx| {
                                        if let Some(x) = t.detail.as_mut().and_then(|d| d.draft.as_mut()) {
                                            x.toggle_remove(&name);
                                        }
                                        cx.notify();
                                    });
                                })
                        });
                        let added_chips = draft.add.iter().map(|a| {
                            let t = this.clone();
                            let name = a.clone();
                            chip(format!("+ {a}"), None, false)
                                .id(ElementId::Name(format!("add-{a}").into()))
                                .cursor_pointer()
                                .hover(|h| h.bg(hover))
                                .tooltip(|_, cx| cx.new(|_| crate::editing::editor::PathTip("クリックで追加を取り消す".into())).into())
                                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                    cx.stop_propagation();
                                    let name = name.clone();
                                    t.update(cx, |t, cx| {
                                        if let Some(x) = t.detail.as_mut().and_then(|d| d.draft.as_mut()) {
                                            x.unadd(&name);
                                        }
                                        cx.notify();
                                    });
                                })
                        });
                        col = col
                            .child(div().text_size(px(11.)).text_color(fg_dim).child("題"))
                            .child(field_box("issue-title-input", Field::Title, draft.title.clone(), "題"))
                            .child(div().text_size(px(11.)).text_color(fg_dim).child("状態"))
                            .child(div().flex_none().h(px(24.)).p(px(2.)).gap(px(2.)).flex().flex_row().self_start().rounded(px(ui_tokens::radius_lg())).bg(hover).child(state_btn("open", IssueState::Open)).child(state_btn("closed", IssueState::Closed)))
                            .child(div().text_size(px(11.)).text_color(fg_dim).child("ラベル(クリックで削除 / 追加は下の欄に名前を入れて Enter。カンマで複数)"))
                            .child(div().flex().flex_row().flex_wrap().gap(px(6.)).children(label_chips).children(added_chips))
                            .child(field_box("issue-label-input", Field::Label, draft.label_input.clone(), "追加するラベル名"))
                            .child(div().text_size(px(11.)).text_color(fg_dim).child("本文 (Markdown)"))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(360.))
                                    .flex_none()
                                    .rounded(px(ui_tokens::radius_md()))
                                    .border_1()
                                    .border_color(if draft.field == Field::Body { accent } else { outline })
                                    .overflow_hidden()
                                    .children(self.detail_body.clone()),
                            );
                    }
                }
                col.into_any_element()
            }
        };

        div()
            .id("issue-detail")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(bg_alpha(th.background))
            .text_color(fg)
            .child(header)
            .children(banner)
            .child(div().flex_1().min_h(px(0.)).w_full().child(body))
            .into_any_element()
    }

    fn render_filetree(&self, rows: Rc<Vec<Row>>, cx: &mut Context<Self>) -> AnyElement {
        let th = &config::get().theme;
        let ft = th.filetree;
        let towards = surface_towards(th);
        let hover = hsla(mix(th.background, towards, ui_tokens::SURFACE_2));
        let colors = TreeColors {
            fg: hsla(ft.foreground),
            dir: hsla(ft.directory),
            sel: hsla(ft.selection),
            active: hsla(ft.active_file),
            muted: hsla(ft.muted),
            hover,
            git_modified: hsla(ft.git_modified),
            git_added: hsla(ft.git_added),
        };
        let this = cx.entity();
        let sel_ix = self.tree.selected_index(&rows);
        let git = self.git.clone();
        let active = self.active_editor_path(cx).map(|p| {
            let c = canon_key(&p);
            (p, c)
        });

        // Root path, shortened from the left to fit the width.
        let label = filetree::tilde(self.tree.root(), config::home().as_deref());
        let max = (((self.sidebar_px() - 16.0 - 3.0 * 22.0 - 12.0) / 6.4) as usize).max(8);
        let label = shorten_root(&label, max);

        let has_active_file = self.active_editor_path(cx).is_some();
        let fg_dim_t = hsla(sidebar_text(th).1);
        let btn = |id: &'static str, glyph: &'static str, tip: &'static str, f: fn(&mut Workspace, &mut Window, &mut Context<Workspace>)| {
            let this = this.clone();
            div()
                .id(id)
                .flex_none()
                .size(px(22.))
                .rounded(px(ui_tokens::radius_md()))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(fg_dim_t)
                .hover(|h| h.bg(hover).text_color(colors.fg))
                .tooltip(move |_, cx| cx.new(|_| crate::editing::editor::PathTip(tip.into())).into())
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    this.update(cx, |t, cx| f(t, window, cx));
                })
                .child(glyph)
        };
        let root_full = self.tree.root().display().to_string();
        let head_edge = hsla(mix(th.background, towards, ui_tokens::TREE_HEAD_BORDER));
        let header = div()
            .relative()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .h(px(ui_tokens::ROW_H))
            .pl(px(ui_tokens::ROW_PAD_X))
            .pr(px(4.))
            .gap(px(2.))
            .when(ui_tokens::TREE_HEAD_BORDER > 0.0, |d| d.child(div().absolute().left(px(ui_tokens::ROW_PAD_X)).right(px(ui_tokens::ROW_PAD_X)).bottom_0().h(px(1.)).bg(head_edge)))
            .child(
                div()
                    .id("ft-root-label")
                    .flex_1()
                    .min_w(px(0.))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_size(px(11.))
                    .text_color(colors.muted)
                    .tooltip(move |_, cx| cx.new(|_| crate::editing::editor::PathTip(root_full.clone().into())).into())
                    .child(label),
            )
            .child(btn("ft-hidden", ".*", "ドットファイルの表示を切り替え", |t, _, cx| t.tree_toggle_hidden(cx)).when(
                self.tree_hidden.unwrap_or(config::get().filetree.show_hidden),
                |d| d.text_color(colors.fg),
            ))
            .child(btn("ft-refresh", "↻", "再読み込み", |t, _, cx| t.tree_refresh(cx)))
            .child(btn("ft-sync", "⌖", "ルートをフォーカス中の場所に合わせる", |t, _, cx| t.tree_sync_root(cx)))
            .child(btn("ft-reveal", "◎", "開いているファイルをツリーで表示", |t, w, cx| t.tree_reveal(w, cx)).when(!has_active_file, |d| d.opacity(ui_tokens::DISABLED_OPACITY)));

        // Section heading, same look as GROUPS / AGENTS: click folds / unfolds the root bar and the rows.
        let open = self.tree_open;
        let fold = this.clone();
        let head = div()
            .id("filetree-head")
            .flex_none()
            .h(px(ui_tokens::ROW_H))
            .px(px(ui_tokens::ROW_PAD_X))
            .mt(px(6.))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .text_size(px(11.))
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .text_color(hsla(sidebar_text(th).1))
            .rounded(px(ui_tokens::radius_md()))
            .hover(|h| h.bg(hover))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                fold.update(cx, |t, cx| {
                    t.tree_open = !t.tree_open;
                    cx.notify();
                });
            })
            .child("FILE TREE")
            .child(div().size(px(20.)).flex().items_center().justify_center().child(if open { "▾" } else { "▸" }));

        let row_this = this.clone();
        let list = uniform_list("filetree-rows", rows.len(), {
            let rows = rows.clone();
            let tree_focus = self.tree_focus.clone();
            move |range, window, _| {
                let focused = tree_focus.is_focused(window);
                range
                    .map(|i| tree_row(i, &rows[i], Some(i) == sel_ix, focused, active.as_ref(), git.get(&rows[i].path).filter(|_| rows[i].kind == RowKind::File), &colors, &row_this))
                    .collect::<Vec<_>>()
            }
        })
        .track_scroll(&self.tree_scroll)
        .size_full();

        div()
            .id("filetree")
            .key_context("FileTree")
            .track_focus(&self.tree_focus)
            .on_key_down(cx.listener(Self::on_tree_key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, window, cx| window.focus(&this.tree_focus, cx)))
            .when(open, |d| d.flex_1())
            .when(!open, |d| d.flex_none())
            .min_h(px(0.))
            .w_full()
            .flex()
            .flex_col()
            .text_color(colors.fg)
            .child(head)
            .when(open, |d| d.child(header).child(div().flex_1().min_h(px(0.)).w_full().child(list)))
            .into_any_element()
    }

    /// `parent`: axis of the split this node sits in (decides the bar's orientation).
    fn render_node(&self, node: &Node, active: EntityId, multi: bool, parent: Option<Axis>, cx: &mut Context<Self>) -> AnyElement {
        match node {
            Node::Leaf(pane) if parent.is_some() && self.minimized.contains(&pane.id()) => {
                self.render_bar(pane, parent.unwrap_or(Axis::Vertical), cx)
            }
            Node::Leaf(pane) => {
                let id = pane.id();
                let grp = format!("pane-{}", id.as_u64());
                div()
                    .group(grp.clone())
                    .relative()
                    .size_full()
                    .border(px(pane_padding()))
                    // Invisible: it only keeps the content inset the same as before.
                    .border_color(bg_alpha(config::get().theme.background))
                    .child(pane.element())
                    .children(multi.then(|| self.render_pane_buttons(id, grp.clone(), cx)))
                    // Handle to drag the pane by (needs another shown pane to land next to).
                    .children(self.pane_draggable(id).then(|| self.render_pane_handle(pane, grp, cx)))
                    .children(self.pane_drag.filter(|src| *src != id && cx.has_active_drag()).map(|src| self.render_drop_overlay(id, src, cx)))
                    .into_any_element()
            }
            Node::Split {
                axis,
                state,
                children,
                init,
            } => {
                let id = format!("split-{}", state.entity_id().as_u64());
                let highlight = config::get().ui.pane_border == PaneBorder::Highlight;
                let group = match axis {
                    Axis::Horizontal => h_resizable(id),
                    Axis::Vertical => v_resizable(id),
                };
                let group = group.with_handle_appearance(pane_divider(highlight));
                let group = group.with_state(state).children(children.iter().enumerate().map(|(i, c)| {
                    let child = self.render_node(c, active, multi, Some(*axis), cx);
                    let panel = resizable_panel().child(child);
                    // A fully folded child is a fixed-size bar region; the others share the freed space.
                    if let Some(ext) = c.bar_extent(*axis, &self.minimized) {
                        return panel.size(px(ext)).size_range(px(ext)..px(ext)).fixed();
                    }
                    match init.get(i) {
                        Some(px_size) => panel.size(px(*px_size)),
                        None => panel,
                    }
                }));
                div().size_full().child(group).into_any_element()
            }
        }
    }

    /// The pane `id` of the shown tab can be dragged: not maximized, and somewhere to go (another
    /// shown pane to land next to, another tab, or another group).
    fn pane_draggable(&self, id: EntityId) -> bool {
        let g = self.group();
        if self.is_maximized(id) {
            return false;
        }
        let shown = self.tab_leaves_of(id).iter().filter(|p| !self.minimized.contains(&p.id())).count();
        shown > 1 || g.tabs.len() > 1 || self.groups.iter().count() > 1
    }

    /// A thin handle at the top centre of a pane, visible while the pointer is over the pane. Dragging it
    /// moves the pane; it occludes the pane below, so a press on it never starts a selection.
    fn render_pane_handle(&self, pane: &Pane, grp: String, cx: &mut Context<Self>) -> AnyElement {
        let th = &config::get().theme;
        let id = pane.id();
        let (this, pane) = (cx.entity(), pane.clone());
        // Hit area 48x10; the visible pill is slimmer (36x4) and brightens while the pointer is on the handle.
        let pill = hsla(mix(th.background, th.foreground, 0.3));
        let pill_hover = hsla(mix(th.background, th.foreground, 0.55));
        div()
            .id(("pane-handle", id.as_u64()))
            .absolute()
            .top(px(1.))
            .left_1_2()
            .ml(px(-24.))
            .w(px(48.))
            .h(px(10.))
            .flex()
            .items_center()
            .justify_center()
            .opacity(0.)
            .group_hover(grp, |s| s.opacity(1.))
            .child(div().w(px(36.)).h(px(4.)).rounded(px(2.)).bg(pill).hover(move |h| h.bg(pill_hover)))
            .cursor_grab()
            .occlude()
            .on_drag(PaneDrag { id }, move |_, _, _, cx| {
                this.update(cx, |t, cx| {
                    t.pane_drag = Some(id);
                    t.pane_drop = None;
                    cx.notify();
                });
                let title = pane.bar_title(cx);
                cx.new(|_| PaneDragView(title))
            })
            .into_any_element()
    }

    /// Covers a pane while another pane is dragged: tracks the zone under the pointer, shows where the
    /// dragged pane would land, and takes the drop.
    fn render_drop_overlay(&self, target: EntityId, src: EntityId, cx: &mut Context<Self>) -> AnyElement {
        let th = &config::get().theme;
        let zone = self.pane_drop.filter(|(t, _)| *t == target).map(|(_, z)| z);
        let shade = div().absolute().bg(hsla(mix(th.background, th.foreground, 0.5)).opacity(0.3)).border_1().border_color(hsla(th.foreground).opacity(0.6));
        let shade = match zone {
            None => None,
            Some(DropZone::Center) => Some(shade.size_full().top_0().left_0()),
            Some(DropZone::Left) => Some(shade.top_0().left_0().h_full().w_1_2()),
            Some(DropZone::Right) => Some(shade.top_0().right_0().h_full().w_1_2()),
            Some(DropZone::Top) => Some(shade.top_0().left_0().w_full().h_1_2()),
            Some(DropZone::Bottom) => Some(shade.bottom_0().left_0().w_full().h_1_2()),
        };
        div()
            .id(("pane-drop", target.as_u64()))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_drag_move::<PaneDrag>(cx.listener(move |this, e: &DragMoveEvent<PaneDrag>, _, cx| {
                let (b, p) = (e.bounds, e.event.position);
                let now = b.contains(&p).then(|| {
                    (target, drop_zone(f32::from(b.size.width), f32::from(b.size.height), f32::from(p.x - b.origin.x), f32::from(p.y - b.origin.y)))
                });
                if now.is_some() {
                    if this.pane_drop != now {
                        this.pane_drop = now;
                        cx.notify();
                    }
                } else if this.pane_drop.is_some_and(|(t, _)| t == target) {
                    this.pane_drop = None;
                    cx.notify();
                }
            }))
            .on_drop::<PaneDrag>(cx.listener(move |this, d: &PaneDrag, w, cx| {
                debug_assert!(d.id == src);
                this.drop_pane(d.id, target, w, cx)
            }))
            .children(shade)
            .into_any_element()
    }

    /// Small buttons in a pane's top-right corner, visible while the pointer is over the pane:
    /// fold it, and maximize it (or, while it is maximized, put the folded set back).
    fn render_pane_buttons(&self, id: EntityId, grp: String, cx: &mut Context<Self>) -> AnyElement {
        let th = &config::get().theme.minimized;
        let (bg, fg) = (hsla(th.background), hsla(th.foreground));
        let leaves = self.tab_leaves_of(id);
        let can_fold = leaves.iter().filter(|p| !self.minimized.contains(&p.id())).count() > 1;
        let maxed = self.is_maximized(id);
        let button = |name: &'static str, glyph: &'static str, cx: &mut Context<Self>, f: fn(&mut Self, EntityId, &mut Window, &mut Context<Self>)| {
            div()
                .id((name, id.as_u64()))
                .w(px(20.))
                .h(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(ui_tokens::radius_sm() * 0.6))
                .bg(bg)
                .text_color(fg)
                .text_size(px(12.))
                .cursor_pointer()
                .child(glyph)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    f(this, id, w, cx)
                }))
        };
        let fold = can_fold.then(|| button("pane-fold", "–", cx, Self::minimize_pane));
        let max = button("pane-max", if maxed { "❐" } else { "□" }, cx, Self::toggle_maximize_pane);
        div()
            .absolute()
            .top(px(4.))
            .right(px(8.))
            .flex()
            .gap(px(4.))
            .opacity(0.)
            .group_hover(grp, |s| s.opacity(1.))
            .children(fold)
            .child(max)
            .into_any_element()
    }

    /// The bar a minimized pane is folded into: a one-line bar (title + expand mark) in a stacked split, a
    /// narrow strip (icon only) in a side-by-side split. Clicking it restores the pane.
    fn render_bar(&self, pane: &Pane, parent: Axis, cx: &mut Context<Self>) -> AnyElement {
        let th = &config::get().theme.minimized;
        let (bg, fg) = (hsla(th.background), hsla(th.foreground));
        let id = pane.id();
        let bar = div()
            .id(("pane-bar", id.as_u64()))
            .size_full()
            .bg(bg)
            .text_color(fg)
            .text_size(px(12.))
            .cursor_pointer()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, w, cx| this.restore_pane(id, w, cx)));
        match parent {
            Axis::Vertical => {
                let title = pane.bar_title(cx);
                bar.flex().flex_row().items_center().gap(px(6.)).px(px(8.))
                    .child("▸")
                    .child(div().flex_1().min_w(px(0.)).overflow_hidden().whitespace_nowrap().child(title))
                    .into_any_element()
            }
            Axis::Horizontal => bar.flex().items_center().justify_center().child(pane.bar_icon()).into_any_element(),
        }
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_w = f32::from(window.viewport_size().width);
        if !cx.has_active_drag() {
            self.pane_drag = None;
            self.pane_drop = None;
        }
        self.sync_side();
        let tree_rows = self.tree_showing().then(|| self.tree_rows());
        let group = &self.groups[self.cur];
        let tab = &group.tabs[group.active_tab];
        let mut leaves = Vec::new();
        tab.root.leaves(&mut leaves);
        let multi = leaves.len() > 1;

        // Room (half-em units) for a directory name: the tab's width less dot, padding and close button.
        // The strip sits in the top row (right of the sidebar toggle) unless `ui.group_tabs` uses that row for groups.
        let in_top = !Self::group_tabs();
        let strip_w = if in_top {
            window_w - self.top_tabs_x() - TAB_BAR_PAD_X - TAB_PLUS_SIZE - TAB_PLUS_GAP
        } else {
            window_w - if self.sidebar { self.sidebar_px() } else { 0.0 } - 2.0 * TAB_BAR_PAD_X - TAB_PLUS_SIZE - TAB_PLUS_GAP
        };
        let tab_w = (strip_w / group.tabs.len().max(1) as f32).clamp(TAB_MIN_WIDTH, TAB_MAX_WIDTH);
        let name_units = (((tab_w - 62.0) / 6.5).floor().max(4.0)) as usize;
        let tab_labels: Vec<String> = group
            .tabs
            .iter()
            .enumerate()
            .map(|(_, t)| {
                let mut label = tab_name(t, cx, name_units);
                // An unsaved editor anywhere in the tab marks the tab (the active one already shows it).
                let mut leaves = Vec::new();
                t.root.leaves(&mut leaves);
                if !label.starts_with('●') && leaves.iter().any(|p| p.is_dirty(cx)) {
                    label = format!("● {label}");
                }
                label
            })
            .collect();

        // A tab whose pane has Claude Code working shows a green dot.
        let tab_running: Vec<bool> = group
            .tabs
            .iter()
            .map(|t| {
                let mut leaves = Vec::new();
                t.root.leaves(&mut leaves);
                leaves.iter().any(|p| self.working_panes.contains(&p.id()))
            })
            .collect();

        // Pill tab strip: rounded pills centred on a slightly shifted bar; the selected pill has a faint
        // fill, an accent dot and an accent underline; the close button shows on hover / selected.
        // Only shown with two or more tabs.
        // While a pane of a split tab is dragged the bar shows even for one tab: its free space / "+" take the drop.
        let dragging_pane = self.pane_drag.is_some() && cx.has_active_drag() && multi;
        let tab_bar = (in_top || group.tabs.len() > 1 || dragging_pane).then(|| {
            let th = &config::get().theme;
            let towards = surface_towards(th);
            // In the top row the row's own background shows through.
            let bar_bg = bg_alpha(mix(th.background, towards, ui_tokens::SURFACE_1));
            let hover_bg = bg_alpha(mix(th.background, towards, ui_tokens::SURFACE_2));
            // Pill fills are translucent overlays of the foreground (hover 6%, selected 7.5%).
            let overlay = |a: f32| {
                let mut c = hsla(th.foreground);
                c.a = a;
                c
            };
            let pill_hover = overlay(0.06);
            let sel_bg = overlay(0.075);
            let dim_dot = {
                let mut c = hsla(th.foreground);
                c.a = 0.35;
                c
            };
            let accent = hsla(accent_color());
            let running = hsla(ui_tokens::STATE_OK);
            let fg = hsla(th.foreground);
            let fg_dim = hsla(mix(th.foreground, th.background, ui_tokens::TEXT_DIM));
            let close_hover = hsla(mix(th.background, towards, ui_tokens::SURFACE_4));
            let this = cx.entity();
            let new_tab = this.clone();
            let bar_drop = this.clone();
            let bar_drop_tab = this.clone();
            let ntabs = group.tabs.len();
            let active = group.active_tab;
            div()
                .flex()
                .flex_row()
                .items_center()
                .h(px(tab_bar_height()))
                .pr(px(TAB_BAR_PAD_X))
                .when(in_top, |d| d.flex_1().min_w(px(0.)).ml(px(self.top_tabs_x() - titlebar_left() - TOPBAR_TOGGLE_W)))
                .when(!in_top, |d| d.pl(px(TAB_BAR_PAD_X)).w_full().flex_none().bg(bar_bg))
                // A pane dropped on the bar outside any tab becomes a new tab.
                .drag_over::<PaneDrag>(move |s, _, _, _| s.bg(hover_bg))
                .on_drop::<PaneDrag>(move |d, window, cx| {
                    let id = d.id;
                    bar_drop.update(cx, |this, cx| this.move_pane_to(id, MoveTo::NewTab, window, cx));
                })
                // A tab dropped on the bar outside any tab goes to the end.
                .drag_over::<TabDrag>(move |s, _, _, _| s.bg(hover_bg))
                .on_drop::<TabDrag>(move |d, window, cx| {
                    let from = d.from;
                    bar_drop_tab.update(cx, |this, cx| this.move_tab(from, ntabs.saturating_sub(1), window, cx));
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_shrink(1.)
                        .min_w(px(0.))
                        .gap(px(TAB_GAP))
                        .h(px(tab_height()))
                        .children(tab_labels.into_iter().enumerate().map(|(i, label)| {
                            let selected = i == active;
                            let select = this.clone();
                            let close = this.clone();
                            let tab_drop = this.clone();
                            let tab_move = this.clone();
                            let rotate = this.clone();
                            let drag_title = label.clone();
                            let pane_id = group.tabs[i].active.id();
                            let dot = if tab_running[i] { running } else if selected { accent } else { dim_dot };
                            let glow = tab_running[i] || selected;
                            div()
                                .id(ElementId::Integer(i as u64))
                                .group("tab")
                                .relative()
                                .w(px(TAB_MAX_WIDTH))
                                .min_w(px(TAB_MIN_WIDTH))
                                .h_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.))
                                .pl(px(TAB_PAD_X))
                                .pr(px(8.))
                                .rounded(px(tab_radius()))
                                .text_size(px(TAB_FONT_SIZE))
                                .text_color(if selected { fg } else { fg_dim })
                                .when(selected, |d| d.bg(sel_bg))
                                .when(!selected, |d| d.hover(|h| h.bg(pill_hover).text_color(fg)))
                                // A pane dropped on a tab moves into that tab.
                                .drag_over::<PaneDrag>(move |s, _, _, _| s.bg(sel_bg))
                                .on_drop::<PaneDrag>(move |d, window, cx| {
                                    let id = d.id;
                                    tab_drop.update(cx, |this, cx| this.move_pane_to(id, MoveTo::Tab(pane_id), window, cx));
                                })
                                // Dragging a tab along the bar reorders it; the line shows where it lands.
                                .on_drag(TabDrag { from: i }, move |_, _, _, cx| {
                                    let t = drag_title.clone();
                                    cx.new(|_| PaneDragView(t))
                                })
                                .drag_over::<TabDrag>(move |s, d, _, _| {
                                    let s = s.border_color(hsla(accent_color()));
                                    if d.from < i { s.border_r_2() } else { s.border_l_2() }
                                })
                                .on_drop::<TabDrag>(move |d, window, cx| {
                                    let from = d.from;
                                    tab_move.update(cx, |this, cx| this.move_tab(from, i, window, cx));
                                })
                                .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, window, cx| {
                                    // The top row drags the window on mouse down: a tab must not.
                                    cx.stop_propagation();
                                    select.update(cx, |this, cx| {
                                        this.select_tab(i, window, cx);
                                        // Double click: type the tab's own name.
                                        if e.click_count == 2 {
                                            this.open_prompt(PromptKind::RenameTab { pane: pane_id }, window, cx);
                                        }
                                    });
                                })
                                // Right click: rotate what the name shows (typed name / program / directory).
                                .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                                    rotate.update(cx, |this, cx| this.rotate_tab_name(pane_id, cx));
                                })
                                .when(selected && ui_tokens::ACCENT_BAR > 0.0, |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .bottom_0()
                                            .left(px(TAB_UNDERLINE_INSET))
                                            .right(px(TAB_UNDERLINE_INSET))
                                            .h(px(1.5))
                                            .rounded(px(1.))
                                            .bg(accent),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(TAB_DOT_SIZE))
                                        .rounded(px(TAB_DOT_SIZE / 2.))
                                        .bg(dot)
                                        .when(glow, |d| d.shadow(vec![gpui_kit::BoxShadow {
                                            color: { let mut c = dot; c.a = 0.6; c },
                                            offset: gpui_kit::point(px(0.), px(0.)),
                                            blur_radius: px(8.),
                                            spread_radius: px(0.),
                                            inset: false,
                                        }])),
                                )
                                .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                                .child(
                                    div()
                                        .id(ElementId::Integer(1000 + i as u64))
                                        .flex_none()
                                        .size(px(TAB_CLOSE_SIZE))
                                        .rounded(px(TAB_CLOSE_SIZE / 2.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(fg_dim)
                                        .when(!selected, |d| d.invisible())
                                        .group_hover("tab", |h| h.visible())
                                        .hover(|h| h.bg(close_hover).text_color(fg))
                                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                            cx.stop_propagation();
                                            close.update(cx, |this, cx| this.request_close(Closing::Tab(pane_id), window, cx));
                                        })
                                        .child("×"),
                                )
                        })),
                )
                .child(
                    div()
                        .id("new-tab")
                        .flex_none()
                        .ml(px(TAB_PLUS_GAP))
                        .size(px(TAB_PLUS_SIZE))
                        .rounded(px(TAB_PLUS_SIZE / 2.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(fg_dim)
                        .text_size(px(TAB_PLUS_FONT_SIZE))
                        .hover(|h| h.bg(hover_bg).text_color(fg))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            new_tab.update(cx, |this, cx| this.new_tab(window, cx));
                        })
                        .child("+"),
                )
        });

        let th = &config::get().theme;
        let status = StatusBar::new()
            .h(px(STATUS_BAR_HEIGHT))
            .bg(bg_alpha(th.background))
            // No top border: it painted a second translucent layer (a lighter band).
            .border_t_0()
            .text_color(hsla(mix(th.foreground, th.background, ui_tokens::TEXT_FAINT)))
            // Only transient notices on the left; the permanent items are the Claude usage and the clock.
            .left(self.notice.as_ref().map(|(_, n)| n.clone()).unwrap_or_default())
            .when(!self.usage_shown.0.is_empty(), |b| b.right(self.usage_element(th)))
            .when(!self.clock_shown.is_empty(), |b| b.right(self.clock_shown.clone()));

        let (tab_strip, tab_bar) = if in_top { (tab_bar.map(|t| t.into_any_element()), None) } else { (None, tab_bar) };
        let (top_row, sidebar) = self.render_chrome(tree_rows, tab_strip, window_w, cx);
        let modal = self.modal_active();
        let modal_el = self.render_modal(cx);

        // Registers the IME input handler while a group name is being edited.
        let renaming = self.renaming.is_some() || self.issues_open || self.prompt.is_some();
        let (ime_entity, ime_focus) = (cx.entity(), self.focus_handle.clone());
        let ime_canvas = gpui_kit::canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                if renaming {
                    window.handle_input(&ime_focus, ElementInputHandler::new(bounds, ime_entity), cx);
                }
            },
        )
        .absolute()
        .size_full();

        let bg_img = config::get().window.background_image.as_ref().map(|b| {
            use gpui_kit::{img, ObjectFit, StyledImage as _};
            img(b.path.clone())
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .object_fit(match b.fit {
                    config::ImageFit::Cover => ObjectFit::Cover,
                    config::ImageFit::Contain => ObjectFit::Contain,
                    config::ImageFit::Stretch => ObjectFit::Fill,
                    config::ImageFit::Center => ObjectFit::None,
                })
                .opacity(b.opacity)
        });

        div()
            .id("workspace")
            // "Prompt" lets a fixed `tab` binding (keymap.rs) beat gpui-base Root's focus-move
            // binding, which would otherwise swallow Tab before `on_key_down` sees it.
            .key_context(if self.prompt.is_some() { "Workspace Prompt" } else { "Workspace" })
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            // Any key dismisses the AGENTS menu; captured here so it does not also reach the focused pane.
            .capture_key_down(cx.listener(|this, _: &KeyDownEvent, _, cx| {
                if this.agent_menu.is_some() {
                    this.agent_menu_close(cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|_, _: &PromptTab, _, cx| cx.propagate()))
            .when(!modal, |d| d
                .on_action(cx.listener(|this, _: &Quit, w, cx| this.request_close(Closing::Quit, w, cx)))
                .on_action(cx.listener(|this, _: &NewEditorTab, w, cx| this.open_editor(OpenTarget::Tab, w, cx)))
                .on_action(cx.listener(|this, _: &SplitEditorRight, w, cx| this.open_editor(OpenTarget::Right, w, cx)))
                .on_action(cx.listener(|this, _: &SplitEditorDown, w, cx| this.open_editor(OpenTarget::Down, w, cx)))
                .on_action(cx.listener(|this, _: &SplitEditorLeft, w, cx| this.open_editor(OpenTarget::Left, w, cx)))
                .on_action(cx.listener(|this, _: &SplitEditorUp, w, cx| this.open_editor(OpenTarget::Up, w, cx)))
                .on_action(cx.listener(|this, _: &ToggleSidebar, w, cx| this.toggle_sidebar(w, cx)))
                .on_action(cx.listener(|this, _: &ToggleFileTree, w, cx| this.toggle_file_tree(w, cx)))
                .on_action(cx.listener(|this, _: &RevealInTree, w, cx| this.tree_reveal(w, cx)))
                .on_action(cx.listener(|this, _: &NewGroup, w, cx| this.new_group(w, cx)))
                .on_action(cx.listener(|this, _: &NextGroup, w, cx| this.cycle_group(1, w, cx)))
                .on_action(cx.listener(|this, _: &PrevGroup, w, cx| this.cycle_group(-1, w, cx)))
                .on_action(cx.listener(|this, _: &NewTab, w, cx| this.new_tab(w, cx)))
                .on_action(cx.listener(|this, _: &OpenConfig, w, cx| this.open_config(w, cx)))
                .on_action(cx.listener(|this, _: &InstallClaudeSkill, w, cx| this.run_skill_installer(crate::skills::claude_skill::SKILL_NAME, true, w, cx)))
                .on_action(cx.listener(|this, _: &ManageBuiltinSkills, w, cx| this.manage_builtin_skills(w, cx)))
                .on_action(cx.listener(|this, _: &ReloadConfig, w, cx| this.reload_config(w, cx)))
                .on_action(cx.listener(|this, _: &ClosePane, w, cx| {
                if let Some(tab) = this.groups[this.cur].tabs.get(this.groups[this.cur].active_tab) {
                    let id = tab.active.id();
                    // An editor with several file tabs closes just the active one.
                    let closing = match this.find_editor(id) {
                        Some(ed) if ed.read(cx).doc_count() > 1 => Closing::FileTab(id, ed.read(cx).active_doc_id()),
                        _ => Closing::Pane(id),
                    };
                    this.request_close(closing, w, cx);
                }
            }))
                .on_action(cx.listener(|this, _: &SplitRight, w, cx| {
                this.split(Axis::Horizontal, w, cx)
            }))
                .on_action(cx.listener(|this, _: &SplitDown, w, cx| {
                this.split(Axis::Vertical, w, cx)
            }))
                .on_action(cx.listener(|this, _: &NextTab, w, cx| this.cycle_tab(1, w, cx)))
                .on_action(cx.listener(|this, _: &PrevTab, w, cx| this.cycle_tab(-1, w, cx)))
                .on_action(cx.listener(|this, _: &NextPane, w, cx| this.next_pane(w, cx)))
                .on_action(cx.listener(|this, _: &ToggleMinimizePane, w, cx| this.toggle_minimize(w, cx)))
                .on_action(cx.listener(|this, _: &ToggleMaximizePane, w, cx| {
                    let g = &this.groups[this.cur];
                    if let Some(id) = g.tabs.get(g.active_tab).map(|t| t.active.id()) {
                        this.toggle_maximize_pane(id, w, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &PrevPane, w, cx| this.step_pane(-1, w, cx)))
                .on_action(cx.listener(|this, _: &FocusPaneLeft, w, cx| this.focus_pane_dir(Axis::Horizontal, -1, w, cx)))
                .on_action(cx.listener(|this, _: &FocusPaneRight, w, cx| this.focus_pane_dir(Axis::Horizontal, 1, w, cx)))
                .on_action(cx.listener(|this, _: &FocusPaneUp, w, cx| this.focus_pane_dir(Axis::Vertical, -1, w, cx)))
                .on_action(cx.listener(|this, _: &FocusPaneDown, w, cx| this.focus_pane_dir(Axis::Vertical, 1, w, cx)))
                .on_action(cx.listener(|this, _: &SelectGroup1, w, cx| this.select_group(0, w, cx)))
                .on_action(cx.listener(|this, _: &SelectGroup2, w, cx| this.select_group(1, w, cx)))
                .on_action(cx.listener(|this, _: &SelectGroup3, w, cx| this.select_group(2, w, cx)))
                .on_action(cx.listener(|this, _: &SelectGroup4, w, cx| this.select_group(3, w, cx)))
                .on_action(cx.listener(|this, _: &SelectGroup5, w, cx| this.select_group(4, w, cx)))
                .on_action(cx.listener(|this, _: &SelectGroup6, w, cx| this.select_group(5, w, cx)))
                .on_action(cx.listener(|this, _: &SelectGroup7, w, cx| this.select_group(6, w, cx)))
                .on_action(cx.listener(|this, _: &SelectGroup8, w, cx| this.select_group(7, w, cx)))
                .on_action(cx.listener(|this, _: &SelectGroup9, w, cx| this.select_group(8, w, cx)))
                .on_action(cx.listener(|this, _: &ShowShortcuts, w, cx| this.show_shortcuts(w, cx)))
                .on_action(cx.listener(|_, _: &HideApp, _, cx| cx.hide()))
                .on_action(cx.listener(|_, _: &MinimizeWindow, w, _| w.minimize_window()))
                .on_action(cx.listener(|_, _: &ToggleFullscreen, w, _| w.toggle_fullscreen()))
                .on_action(cx.listener(|this, _: &SelectTab1, w, cx| this.select_tab(0, w, cx)))
                .on_action(cx.listener(|this, _: &SelectTab2, w, cx| this.select_tab(1, w, cx)))
                .on_action(cx.listener(|this, _: &SelectTab3, w, cx| this.select_tab(2, w, cx)))
                .on_action(cx.listener(|this, _: &SelectTab4, w, cx| this.select_tab(3, w, cx)))
                .on_action(cx.listener(|this, _: &SelectTab5, w, cx| this.select_tab(4, w, cx)))
                .on_action(cx.listener(|this, _: &SelectTab6, w, cx| this.select_tab(5, w, cx)))
                .on_action(cx.listener(|this, _: &SelectTab7, w, cx| this.select_tab(6, w, cx)))
                .on_action(cx.listener(|this, _: &SelectTab8, w, cx| this.select_tab(7, w, cx)))
                .on_action(cx.listener(|this, _: &SelectTab9, w, cx| this.select_tab(8, w, cx)))
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.resizing_sidebar {
                    // The sidebar starts at the window's left edge, so x is the width.
                    let w = f32::from(e.position.x)
                        .clamp(config::SIDEBAR_WIDTH_MIN, config::SIDEBAR_WIDTH_MAX);
                    this.sidebar_width = Some(w);
                    cx.notify(); // panes re-fit grid + PTY on the next layout
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, _| {
                this.resizing_sidebar = false;
            }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, _| {
                this.resizing_sidebar = false;
            }))
            .when(self.resizing_sidebar, |d| d.cursor_col_resize())
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .children(bg_img)
            .child(ime_canvas)
            .child(top_row)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .flex()
                    .flex_row()
                    .children(sidebar)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .flex()
                            .flex_col()
                            .children(tab_bar.filter(|_| !self.issues_open))
                            .child(div().flex_1().min_h(px(0.)).child(if self.issues_open {
                                self.render_issues(cx)
                            } else {
                                self.render_node(&tab.root, tab.active.id(), multi, None, cx)
                            }))
                            .child(status),
                    )
                    ,
            )
            .children(modal_el)
            .children(self.render_tree_menu(cx))
            .children(self.render_agent_menu(cx))
    }
}

/// gpui axis of an open direction, and whether the new editor goes before (left / above) its anchor.
fn axis_of(d: openplan::SplitAxis) -> (Axis, bool) {
    match d {
        openplan::SplitAxis::Right => (Axis::Horizontal, false),
        openplan::SplitAxis::Down => (Axis::Vertical, false),
        openplan::SplitAxis::Left => (Axis::Horizontal, true),
        openplan::SplitAxis::Up => (Axis::Vertical, true),
    }
}

/// Colors of the file tree rows (`theme.filetree`).
#[derive(Clone, Copy)]
struct TreeColors {
    fg: Hsla,
    dir: Hsla,
    sel: Hsla,
    active: Hsla,
    muted: Hsla,
    hover: Hsla,
    git_modified: Hsla,
    git_added: Hsla,
}

fn git_color(st: crate::ui::gitstatus::GitState, c: &TreeColors) -> Hsla {
    match st {
        crate::ui::gitstatus::GitState::Modified => c.git_modified,
        crate::ui::gitstatus::GitState::Added => c.git_added,
    }
}

/// One row of the tree. `active` = (path, canonical path) of the active editor's file.
fn tree_row(
    ix: usize,
    row: &Row,
    selected: bool,
    focused: bool,
    active: Option<&(PathBuf, PathBuf)>,
    git: Option<(crate::ui::gitstatus::GitState, bool)>,
    c: &TreeColors,
    this: &Entity<Workspace>,
) -> AnyElement {
    let indent = 6.0 + row.depth as f32 * ui_tokens::TREE_INDENT;
    let base = div()
        .id(ElementId::NamedInteger("ft-row".into(), ix as u64))
        .w_full()
        .relative()
        .h(px(ui_tokens::ROW_H))
        .flex_none()
        .pl(px(indent))
        .pr(px(6.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.))
        .rounded(px(ui_tokens::radius_sm()))
        .text_size(px(12.))
        .whitespace_nowrap()
        .overflow_hidden();
    let name = |color: Hsla, text: String| div().flex_1().min_w(px(0.)).truncate().text_color(color).child(text);
    let glyph = |color: Hsla, text: &'static str| {
        div().flex_none().w(px(12.)).flex().justify_center().text_size(px(10.)).text_color(color).child(text)
    };
    match &row.kind {
        RowKind::More(n) => base.pl(px(indent + 15.)).text_color(c.muted).child(format!("…他 {n} 件")).into_any_element(),
        RowKind::Error(e) => base.pl(px(indent + 15.)).text_color(c.muted).child(format!("⚠ {e}")).into_any_element(),
        RowKind::Dir { .. } | RowKind::File => {
            let is_dir = matches!(row.kind, RowKind::Dir { .. });
            let is_active = !is_dir
                && active.is_some_and(|(raw, canon)| {
                    row.path == *raw || (raw.file_name().is_some_and(|n| n == row.name.as_str()) && canon_key(&row.path) == *canon)
                });
            let path = row.path.clone();
            let click = this.clone();
            let (menu, menu_path) = (this.clone(), row.path.clone());
            let lead = match row.kind {
                RowKind::Dir { expanded } => {
                    let (p, t) = (row.path.clone(), this.clone());
                    glyph(c.dir, if expanded { "▾" } else { "▸" })
                        .id(ElementId::NamedInteger("ft-arrow".into(), ix as u64))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            t.update(cx, |t, cx| t.tree_toggle(p.clone(), window, cx));
                        })
                        .into_any_element()
                }
                _ => glyph(c.muted, filetree::file_glyph(&row.name)).into_any_element(),
            };
            let color = if is_dir {
                c.dir
            } else if is_active {
                c.active
            } else if let Some((st, _)) = git {
                git_color(st, c)
            } else {
                c.fg
            };
            let badge = git.map(|(st, untracked)| {
                div().flex_none().text_size(px(10.)).text_color(git_color(st, c)).child(st.badge(untracked))
            });
            base.when(selected, |d| d.bg(c.sel).when(ui_tokens::ACCENT_BAR > 0.0, |d| d.child(accent_bar_v())).when(focused && ui_tokens::FOCUS_RING_W > 0.0, |d| d.child(focus_ring())))
                .when(!selected, |d| d.hover(|h| h.bg(c.hover)))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, window, cx| {
                    let clicks = e.click_count;
                    click.update(cx, |t, cx| t.tree_click(path.clone(), clicks, window, cx));
                })
                .when(!is_dir, |d| {
                    d.on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        menu.update(cx, |t, cx| t.tree_menu_open(menu_path.clone(), e.position, window, cx));
                    })
                })
                .child(lead)
                .child(name(color, row.name.clone()))
                .children(badge)
                .into_any_element()
        }
    }
}

/// IME support for the sidebar's group-name field. The "document" is the marked
/// (composing) text only; committed text is appended to the rename buffer.
impl EntityInputHandler for Workspace {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (m, _) = self.rename_marked.as_ref()?;
        let u: Vec<u16> = m.encode_utf16().collect();
        let (a, b) = (range.start.min(u.len()), range.end.min(u.len()));
        *adjusted = Some(a..b);
        Some(String::from_utf16_lossy(&u[a..b.max(a)]))
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let range = self.rename_marked.as_ref().map(|(_, r)| r.clone()).unwrap_or(0..0);
        Some(UTF16Selection { range, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.rename_marked.as_ref().map(|(m, _)| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.rename_marked = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.rename_marked = None;
        if let Some(p) = self.prompt.as_mut() {
            p.input.insert(text);
            p.error = None;
        } else if let Some((_, t)) = self.renaming.as_mut() {
            t.extend(text.chars().filter(|c| !c.is_control()));
        } else if self.issues_open {
            if let Some(d) = self.detail.as_mut() {
                use crate::github::issue_detail::Field;
                let saving = d.saving();
                if let Some(x) = d.draft.as_mut().filter(|_| !saving) {
                    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
                    match x.field {
                        Field::Title => x.title.push_str(&clean),
                        Field::Label => x.label_input.push_str(&clean),
                        Field::Body => {}
                    }
                }
            } else if self.issues.adding.is_some() {
                self.issues.push_add(text);
            } else {
                self.issues.push_query(text);
            }
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        new_text: &str,
        new_selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rename_marked = if new_text.is_empty() {
            None
        } else {
            let len = new_text.encode_utf16().count();
            let sel = new_selected.map(|r| r.start.min(len)..r.end.min(len)).unwrap_or(len..len);
            Some((new_text.to_string(), sel))
        };
        cx.notify();
    }

    /// Approximate caret position (inside the edited sidebar row) for the candidate window.
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(p) = &self.prompt {
            let cols: usize = p.input.before().chars().map(crate::pane::terminal::char_cols).sum::<usize>()
                + self.rename_marked.as_ref().map_or(0, |(m, _)| m.chars().map(crate::pane::terminal::char_cols).sum());
            let left = (f32::from(element_bounds.size.width) - PROMPT_WIDTH) / 2.0;
            let x = left + 12.0 + 8.0 + cols as f32 * PROMPT_COL_PX;
            let y = prompt_top() + 12.0 + 14.0 + 6.0;
            return Some(Bounds::new(
                gpui_kit::point(element_bounds.origin.x + px(x), element_bounds.origin.y + px(y)),
                gpui_kit::size(px(PROMPT_COL_PX), px(28.0)),
            ));
        }
        if self.renaming.is_none() && self.issues_open {
            // The title filter of the Issue screen: right of the repository drop-down and the state buttons.
            let x = (if self.sidebar { self.sidebar_px() } else { 0.0 }) + 12.0 + 520.0;
            return Some(Bounds::new(
                gpui_kit::point(element_bounds.origin.x + px(x), element_bounds.origin.y + px(topbar_height() + 6.0)),
                gpui_kit::size(px(7.0), px(22.0)),
            ));
        }
        let (ix, text) = self.renaming.as_ref()?;
        let cols: usize = text.chars().map(crate::pane::terminal::char_cols).sum();
        let (x, y) = if Self::group_tabs() {
            // Tab strip in the title bar row: at the tab as painted (scroll and its index included) when known.
            if let Some(b) = self.gtab_rename_bounds.get() {
                return Some(Bounds::new(
                    gpui_kit::point(b.origin.x + px(ui_tokens::ROW_PAD_X + cols as f32 * 7.0), b.origin.y),
                    gpui_kit::size(px(7.0), b.size.height),
                ));
            }
            (((if self.sidebar { self.sidebar_px() } else { 0.0 }) + TAB_BAR_PAD_X).max(titlebar_left() + 38.0) + 8.0 + cols as f32 * 7.0, 3.0)
        } else {
            ((16.0 + cols as f32 * 7.0).min(self.sidebar_px() - 24.0), topbar_height() + 8.0 + 24.0 + 2.0 + *ix as f32 * 30.0)
        };
        Some(Bounds::new(
            gpui_kit::point(element_bounds.origin.x + px(x), element_bounds.origin.y + px(y)),
            gpui_kit::size(px(7.0), px(28.0)),
        ))
    }

    fn character_index_for_point(&mut self, _: gpui_kit::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(0)
    }
}

/// Local time as `HH:MM`.
fn local_hhmm() -> String {
    let t = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm
    };
    format!("{:02}:{:02}", t.tm_hour, t.tm_min)
}

#[cfg(test)]
mod waiting_tests {
    use super::sync_order;
    use std::collections::HashSet;

    #[test]
    fn waiting_list_is_oldest_first_and_drops_resolved() {
        let mut order: Vec<u32> = Vec::new();
        let set = |v: &[u32]| v.iter().copied().collect::<HashSet<u32>>();
        assert!(!sync_order(&mut order, &set(&[])), "nothing waiting: no change");
        assert!(sync_order(&mut order, &set(&[7])));
        assert!(sync_order(&mut order, &set(&[7, 3])));
        assert_eq!(order, [7, 3], "7 waited first even though 3 sorts lower");
        assert!(!sync_order(&mut order, &set(&[3, 7])));
        assert!(sync_order(&mut order, &set(&[3])), "answered: removed");
        assert_eq!(order, [3]);
        assert!(sync_order(&mut order, &set(&[])));
        assert!(order.is_empty());
    }
}

#[cfg(test)]
mod side_tests {
    use super::side_to_apply;
    use crate::pane::session::SideState;

    #[test]
    fn a_tab_loads_its_saved_state_else_defaults_but_the_first_frame_keeps_the_restored_one() {
        let saved = SideState { tree_open: false, tree_expanded: vec!["/a".into()], ..Default::default() };
        assert_eq!(side_to_apply(true, Some(saved.clone())), Some(saved.clone()));
        assert_eq!(side_to_apply(false, Some(saved.clone())), Some(saved));
        assert_eq!(side_to_apply(true, None), Some(SideState::default()), "a tab never visited starts from the defaults");
        assert_eq!(side_to_apply(false, None), None, "first frame: nothing to load, the restored state stays");
    }
}

#[cfg(test)]
mod tests {
    use super::{fit_tail, text_units};

    #[test]
    fn fit_tail_keeps_the_end_of_a_long_path_and_cuts_at_a_slash() {
        assert_eq!(fit_tail("~/a/b", 10), "~/a/b");
        assert_eq!(fit_tail("~/projects/minimal-terminal/src", 16), "…/src");
        assert_eq!(fit_tail("~/projects/minimal-terminal", 16), "…inimal-terminal");
        assert!(text_units(&fit_tail("~/プロジェクト/テスト/作業ディレクトリ", 14)) <= 14);
        assert_eq!(fit_tail("abcdefghij", 6), "…fghij");
    }

    #[test]
    fn agent_activity_priority_is_waiting_then_done_then_working() {
        use crate::ui::activity::Activity::*;
        assert_eq!(super::agent_activity(true, true, true), Some(Waiting));
        assert_eq!(super::agent_activity(false, true, true), Some(Done));
        assert_eq!(super::agent_activity(false, false, true), Some(Working));
        assert_eq!(super::agent_activity(false, false, false), None);
    }

    #[test]
    fn activity_text_names_every_state() {
        use crate::ui::activity::Activity::*;
        assert_eq!(super::activity_text(None), "idle");
        assert_eq!(super::activity_text(Some(Working)), "working");
        assert!(super::activity_text(Some(Waiting)).contains("permission"));
        assert!(super::activity_text(Some(Done)).starts_with("done"));
    }

    #[test]
    fn root_label_keeps_the_folder_name() {
        assert_eq!(super::shorten_root("~/a", 10), "~/a");
        assert_eq!(super::shorten_root("~/development/minimal-terminal", 22), "…/minimal-terminal");
        assert_eq!(super::shorten_root("~/x/a_very_long_folder_name", 12), "…folder_name");
    }

    use super::shrink_sizes;

    fn close(old: &[f32], fixed: &[bool], gone: usize) -> Vec<f32> {
        let keep: Vec<bool> = (0..old.len()).map(|i| i != gone).collect();
        shrink_sizes(old, fixed, &keep)
    }

    #[test]
    fn closing_shares_the_space_in_proportion() {
        // 200 / 300 / 500: close the middle one -> the others keep 2:5 and fill 1000.
        let r = close(&[200.0, 300.0, 500.0], &[false; 3], 1);
        assert!((r[0] - 285.714).abs() < 0.01 && (r[1] - 714.286).abs() < 0.01);
        assert!((r.iter().sum::<f32>() - 1000.0).abs() < 0.01);
    }

    #[test]
    fn folded_bars_keep_their_size() {
        let r = close(&[600.0, 20.0, 380.0], &[false, true, false], 2);
        assert_eq!(r, vec![980.0, 20.0]);
        // Closing a folded bar frees nothing for the rest.
        let r = close(&[600.0, 20.0, 380.0], &[false, true, false], 1);
        assert_eq!(r, vec![600.0, 380.0]);
    }

    #[test]
    fn all_fixed_is_unchanged() {
        assert_eq!(close(&[20.0, 20.0, 20.0], &[true; 3], 0), vec![20.0, 20.0]);
    }
}

#[cfg(test)]
mod drop_zone_tests {
    use super::{drop_zone, DropZone};

    #[test]
    fn edges_and_centre() {
        assert_eq!(drop_zone(400.0, 200.0, 10.0, 100.0), DropZone::Left);
        assert_eq!(drop_zone(400.0, 200.0, 390.0, 100.0), DropZone::Right);
        assert_eq!(drop_zone(400.0, 200.0, 200.0, 10.0), DropZone::Top);
        assert_eq!(drop_zone(400.0, 200.0, 200.0, 195.0), DropZone::Bottom);
        assert_eq!(drop_zone(400.0, 200.0, 200.0, 100.0), DropZone::Center);
    }

    #[test]
    fn corner_goes_to_the_nearer_edge() {
        // 5px from the top, 40px from the left of a 400x200 pane.
        assert_eq!(drop_zone(400.0, 200.0, 40.0, 5.0), DropZone::Top);
        assert_eq!(drop_zone(0.0, 0.0, 1.0, 1.0), DropZone::Center);
    }
}

#[cfg(test)]
mod reorder_tests {
    use super::reorder_index;

    #[test]
    fn selected_tab_follows_a_move() {
        // [a b c d]: move a (0) to 2 -> [b c a d]
        assert_eq!([0, 1, 2, 3].map(|i| reorder_index(i, 0, 2)), [2, 0, 1, 3]);
        // move d (3) to 1 -> [a d b c]
        assert_eq!([0, 1, 2, 3].map(|i| reorder_index(i, 3, 1)), [0, 2, 3, 1]);
    }
}
