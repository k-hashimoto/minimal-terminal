mod buffer;
mod config;
mod docs;
mod editor;
mod ipc;
// Shared with the `mt-edit` binary; its client half is unused here.
#[allow(dead_code)]
mod ipc_proto;
mod prompt;
mod search;
mod syntax;
mod startup;
mod terminal;
mod workspace;

use std::borrow::Cow;

use gpui_kit::{
    px, size, App, AppContext as _, Bounds, WindowBackgroundAppearance, WindowBounds, WindowOptions,
};

use workspace::Workspace;

/// Height of the status bar around the terminal grid (estimate). The tab bar is
/// hidden with a single tab, so it is not counted; it shrinks the grid when shown.
const CHROME_HEIGHT: f32 = workspace::STATUS_BAR_HEIGHT + workspace::PANE_BORDER * 2.0;

/// JetBrains Mono (what Ghostty ships) + Nerd Font symbols, embedded in the binary.
const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/SymbolsNerdFontMono-Regular.ttf"),
];

fn main() {
    config::init();
    let cfg = config::get();
    // Socket for `mt-edit`; must exist before the first terminal pane starts.
    ipc::start();
    // Write the user docs in the background; never delays the window.
    docs::spawn_write();
    gpui_kit::application().run(|cx: &mut App| {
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
        let top = workspace::TITLEBAR_INSET;
        let window_size = size(
            px((cfg.window.columns as f32 * cell_w).ceil() + workspace::PANE_BORDER * 2.0),
            px(cfg.window.rows as f32 * line_h + CHROME_HEIGHT + top),
        );
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None, window_size, cx,
            ))),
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
        // gpui-component's Root plugin paints the whole window with the opaque
        // `theme.tokens.background`, which hides the transparent/blurred window
        // behind it. Root's own style is refined after the plugin's, so clear it.
        if cfg.window.opacity < 1.0 {
            use gpui_kit::{base::Root, hsla, Styled as _};
            handle
                .update(cx, |_, window, cx| {
                    Root::update(window, cx, |root, _, cx| {
                        root.style().background = Some(hsla(0., 0., 0., 0.).into());
                        cx.notify();
                    })
                })
                .expect("update root");
        }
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
