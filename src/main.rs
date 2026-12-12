mod agent_icons;
mod bot;
mod botedit;
mod botpanel;
mod bot_cleanup;
mod bot_cli;
mod builtin_skills;
mod team;
mod ui_tokens;
mod unit;
mod unit_ops;
mod unit_settings;
mod usage;
mod bot_sessions;
mod buffer;
mod claude_skill;
mod cli;
mod config;
mod delivery;
mod diskwatch;
mod docs;
mod editor;
mod filetabs;
mod filetree;
mod gh_issues;
mod gh_repos;
mod issue_detail;
mod issues_screen;
mod gitstatus;
mod ipc;
mod keymap;
mod markdown_preview;
mod markdown_view;
mod mascot;
// Shared with the `mt-edit` binary; its client half is unused here.
#[allow(dead_code)]
mod ipc_proto;
mod largefile;
mod openplan;
mod profiles;
mod repo_clone;
mod shared;
mod prompt;
mod search;
mod schema;
mod session;
mod sqllex;
mod syntax;
mod tab_meta;
mod startup;
mod terminal;
mod themes;
mod workspace;

use std::borrow::Cow;

use gpui_kit::{
    px, size, App, AppContext as _, Bounds, WindowBackgroundAppearance, WindowBounds, WindowOptions,
};

use workspace::Workspace;

/// Height of the status bar around the terminal grid (estimate). The tab bar is
/// hidden with a single tab, so it is not counted; it shrinks the grid when shown.
fn chrome_height() -> f32 {
    workspace::STATUS_BAR_HEIGHT + workspace::pane_padding() * 2.0
}

/// JetBrains Mono (what Ghostty ships) + Nerd Font symbols, embedded in the binary.
const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/SymbolsNerdFontMono-Regular.ttf"),
];

fn main() {
    // `minimal-terminal config ...`: inspect / validate settings; never opens a window.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("config") {
        std::process::exit(cli::run(&args[1..]));
    }
    // `minimal-terminal skills ...`: built-in Claude Code skills to install on request (src/builtin_skills.rs); never opens a window.
    if args.first().map(String::as_str) == Some("skills") {
        std::process::exit(builtin_skills::run(&args[1..]));
    }
    // `minimal-terminal bot ...`: experimental bots (docs/bot-spec.md); never opens a window.
    if args.first().map(String::as_str) == Some("bot") {
        std::process::exit(bot_cli::run(&args[1..]));
    }
    // `minimal-terminal team ...`: bot teams (docs/bot-spec.md); never opens a window.
    if args.first().map(String::as_str) == Some("team") {
        std::process::exit(team::run(&args[1..]));
    }
    // `minimal-terminal usage tee`: Claude Code statusLine command (src/usage.rs); never opens a window.
    if args.first().map(String::as_str) == Some("usage") {
        std::process::exit(usage::run(&args[1..]));
    }
    config::init();
    let cfg = config::get();
    // Socket for `mt-edit`; must exist before the first terminal pane starts.
    ipc::start();
    // Write the user docs in the background; never delays the window.
    docs::spawn_write();
    // First-run sample bots (mt-pdm / mt-dev); once only (docs/bot-spec.md).
    bot::spawn_seed_samples();
    // config.schema.json next to config.yaml (editor completion / AI tooling); background too.
    let _ = std::thread::Builder::new().name("write-schema".into()).spawn(config::write_schema_file);
    gpui_kit::application().with_assets(agent_icons::IconAssets).run(|cx: &mut App| {
        gpui_kit::init(cx);
        workspace::apply_theme_mode(cx);
        cx.text_system()
            .add_fonts(FONTS.iter().map(|f| Cow::Borrowed(*f)).collect())
            .expect("failed to load embedded fonts");
        workspace::bind_keys(cx);

        // Size the window so the grid is columns x rows cells.
        let cell_w = f32::from(terminal::cell_width_for(cx));
        let line_h = f32::from(terminal::line_height());
        // ceil so float error never loses a column; the pane border eats 2px per axis.
        let top = workspace::topbar_height();
        let window_size = size(
            px((cfg.window.columns as f32 * cell_w).ceil() + workspace::pane_padding() * 2.0),
            px(cfg.window.rows as f32 * line_h + chrome_height() + top),
        );
        let window_bounds = match session::saved_window() {
            Some(saved) => {
                session::WINDOW_RESTORED.store(true, std::sync::atomic::Ordering::Relaxed);
                restored_bounds(&saved, cx)
            }
            None => WindowBounds::Windowed(Bounds::centered(None, window_size, cx)),
        };
        let options = WindowOptions {
            window_bounds: Some(window_bounds),
            window_background: if cfg.window.opacity < 1.0 {
                if cfg.window.blur {
                    WindowBackgroundAppearance::Blurred
                } else {
                    WindowBackgroundAppearance::Transparent
                }
            } else {
                WindowBackgroundAppearance::Opaque
            },
            // Always draw content under a transparent title bar; Workspace reserves
            // TITLEBAR_INSET at the top (traffic lights + sidebar toggle).
            titlebar: Some(gpui_kit::TitlebarOptions {
                title: None,
                appears_transparent: true,
                traffic_light_position: None,
            }),
            ..Default::default()
        };
        let (handle, _) = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| Workspace::new(window, cx))
        })
        .expect("open window");
        handle
            .update(cx, |_, window, cx| workspace::apply_window_background(window, cx))
            .expect("apply window background");
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                ipc::cleanup();
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}

/// Bounds for a saved window state, fitted to the screens that exist now (see
/// `session::fit_window`). Maximized / fullscreen keep the fitted size as their restore size.
fn restored_bounds(saved: &session::WindowState, cx: &mut App) -> WindowBounds {
    use gpui_kit::{point, Pixels};
    let rect = |b: Bounds<Pixels>| {
        (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height))
    };
    // main display first
    let mut displays: Vec<session::Rect> = Vec::new();
    if let Some(d) = cx.primary_display() {
        displays.push(rect(d.visible_bounds()));
    }
    for d in cx.displays() {
        let r = rect(d.visible_bounds());
        if !displays.contains(&r) {
            displays.push(r);
        }
    }
    let p = session::fit_window(saved, &displays);
    let sz = size(px(p.width), px(p.height));
    let bounds = match p.origin {
        Some((x, y)) => Bounds::new(point(px(x), px(y)), sz),
        None => Bounds::centered(None, sz, cx),
    };
    match saved.mode {
        session::WindowMode::Windowed => WindowBounds::Windowed(bounds),
        session::WindowMode::Maximized => WindowBounds::Maximized(bounds),
        session::WindowMode::Fullscreen => WindowBounds::Fullscreen(bounds),
    }
}
