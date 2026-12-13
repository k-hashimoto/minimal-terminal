//! Editor pane: a text editor view on top of `buffer::Buffer`. One kind of pane
//! next to `TerminalPane`; tabs, splits, focus and close are the workspace's.

use std::{
    ops::Range,
    path::{Path, PathBuf},
};

use gpui_kit::{
    actions, canvas, div, font, point, prelude::*, px, size, App, Bounds, ClipboardItem, Context,
    ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, Focusable, FontFallbacks,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    ScrollEvent, SharedString, Size, UTF16Selection, Window,
};

use crate::editing::buffer::{self, char_at_col, col_of, segments_keyed, wrap_chunks, Buffer};
use crate::settings::config;
use crate::editing::diskwatch::{self, Action, Change, DiskRecord};
use crate::editing::largefile;
use crate::editing::search::{Field, SearchModel};
use crate::pane::session::{EditorTab, EditorView};
use crate::editing::syntax::{Highlights, Lang, Syntax, CATS};
use crate::pane::terminal::{bg_alpha, hsla, PaneEvent};

actions!(
    editor_pane,
    [
        EditCopy,
        EditCut,
        EditPaste,
        EditSelectAll,
        EditUndo,
        EditRedo,
        Save,
        SaveAs,
        EditTab,
        EditBackTab,
        ToggleComment,
        Find,
        FindReplace,
        FindNext,
        FindPrev,
        ToggleCase,
        ToggleRegex,
        ToggleWord,
        ReplaceAll,
        TogglePreview,
        ToggleSplit
    ]
);

/// Read a file into a buffer. A missing file is a new, empty buffer; a directory
/// or non-UTF-8 content is an error (nothing is opened).
pub fn load(path: Option<&Path>) -> Result<Buffer, String> {
    let Some(p) = path else { return Ok(Buffer::from_text("")) };
    match std::fs::metadata(p) {
        Ok(m) if m.is_dir() => Err(format!("{} is a directory", p.display())),
        Ok(_) => {
            let bytes = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
            buffer::decode(&bytes).map_err(|e| format!("{}: {e}", p.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Buffer::from_text("")),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

/// Write the buffer (original line endings / BOM) and mark it saved. Returns what the
/// disk now holds, so our own write is not mistaken for an external change.
fn write_buffer(path: &Path, buf: &mut Buffer) -> Result<DiskRecord, String> {
    let data = buf.to_file_string();
    std::fs::write(path, &data).map_err(|e| format!("{}: {e}", path.display()))?;
    buf.mark_saved();
    Ok(DiskRecord::after_io(path, data.as_bytes()))
}

/// The bar across the top of a pane about the file on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Banner {
    /// Changed on disk while the buffer has unsaved edits (a conflict).
    Changed,
    /// Asking whether to throw the unsaved edits away for the disk version.
    ConfirmReload,
    /// Deleted or moved away (saving recreates it).
    Deleted,
    /// Saving would overwrite a disk version this pane has not seen.
    ConfirmOverwrite,
    /// Changed on disk and now over `editor.large_file_warn_bytes`: not reloaded by itself.
    TooLarge,
}

/// (cell width, line height) of the editor font.
fn metrics(ts: &gpui_kit::TextSystem) -> (Pixels, Pixels) {
    let c = config::get();
    let (family, size, lh) = c.editor.resolved_font(&c.font);
    let id = ts.resolve_font(&font(family));
    let cw = ts.advance(id, px(size), 'm').map(|s| s.width).unwrap_or(px(size * 0.602));
    (cw, (px(size) * lh).round())
}

/// One drawn row: a whole line (no wrap) or a chunk of it (wrap). Char indices are within the line.
struct VRow {
    line: usize,
    start: usize,
    end: usize,
    first: bool,
    last: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Char,
    Word,
    Line,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    V,
    H,
}

/// Scrollbar thickness (px) and the shortest thumb.
const SB_W: f32 = 8.0;
/// Height of the toolbar strip at the top of the pane: the Preview / Edit button (left) and the workspace's pane
/// buttons (fold / maximize, right, drawn over the pane) live here, so the text starts below them (issue #57).
/// Everything that positions the text (rows, scrollbar tracks, mouse hit-testing, IME) goes through `banner_h`.
const TOOLBAR_H: f32 = 28.0;
/// Left edge (px) of the Split button, right of the Preview / Edit button.
const SPLIT_BTN_X: f32 = 76.0;
const SB_MIN: f32 = 24.0;
/// Narrowest pane (px) that still shows the editor and the preview side by side; narrower falls back to the editor alone.
const SPLIT_MIN_W: f32 = 640.0;
/// Split view of a document longer than this many lines re-parses at most every `REPARSE_MS` ms while typing.
const DEBOUNCE_LINES: usize = 2000;
const REPARSE_MS: u64 = 120;
/// Columns of empty space allowed after the longest line.
const H_MARGIN: usize = 2;

/// Largest first-visible line. Without wrapping the last line may sit at the bottom
/// edge but not scroll past it; with wrapping rows != lines, so any line may be first.
/// Shorten `name` to at most `max` chars by dropping the middle, so the start and the extension stay
/// visible (`very_long…name.rs`). Short names are returned as is.
fn middle_ellipsis(name: &str, max: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max.max(5) {
        return name.to_string();
    }
    let max = max.max(5);
    let keep = max - 1;
    // Keep the extension (and a little before it) in the tail; the head gets the rest.
    let ext = chars.iter().rposition(|c| *c == '.').map(|i| chars.len() - i).unwrap_or(0);
    let tail = (keep / 2).max(ext.min(keep.saturating_sub(2))).min(keep - 1);
    let head = keep - tail;
    format!("{}…{}", chars[..head].iter().collect::<String>(), chars[chars.len() - tail..].iter().collect::<String>())
}

/// Tooltip view showing the full path of the file.
pub(crate) struct PathTip(pub SharedString);

impl Render for PathTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let th = &config::get().theme;
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(5.))
            .border_1()
            .border_color(hsla(crate::settings::config::mix_rgb(th.background, th.foreground, 0.25)))
            .bg(hsla(crate::settings::config::mix_rgb(th.background, th.foreground, 0.08)))
            .text_color(hsla(th.foreground))
            .text_size(px(11.))
            .child(self.0.clone())
    }
}

fn max_top(lines: usize, rows: usize, wrap: bool) -> usize {
    if wrap { lines.saturating_sub(1) } else { lines.saturating_sub(rows) }
}

/// Largest first-visible column: the longest line plus a small margin ends at the right edge.
fn max_left(widest: usize, cols: usize) -> usize {
    (widest + H_MARGIN).saturating_sub(cols)
}

/// Scrollbar thumb `(offset, length)` inside a track of `track` px, or `None` when
/// nothing scrolls. `max` = largest scroll position, `visible` = size of the window.
fn thumb(max: usize, visible: usize, pos: usize, track: f32, min: f32) -> Option<(f32, f32)> {
    if max == 0 || track <= 0.0 {
        return None;
    }
    let total = (max + visible) as f32;
    let len = (track * visible as f32 / total).clamp(min.min(track), track);
    let off = (track - len) * pos.min(max) as f32 / max as f32;
    Some((off, len))
}

/// Inverse of `thumb`: scroll position for a thumb whose top edge is at `off` px.
fn pos_from_thumb(max: usize, track: f32, len: f32, off: f32) -> usize {
    let room = track - len;
    if room <= 0.0 {
        return 0;
    }
    ((off / room).clamp(0.0, 1.0) * max as f32).round() as usize
}

struct Drag {
    unit: Unit,
    base: Range<usize>,
}

/// Everything that belongs to one open file of an editor pane (a file tab). The pane's own fields of the same
/// names hold the *active* file; switching tabs swaps them with the `DocState` of the other tab (`swap_doc`),
/// so the editing, drawing and search code never has to know about tabs.
struct DocState {
    buf: Buffer,
    path: Option<PathBuf>,
    top: usize,
    left: usize,
    search: SearchModel,
    syntax: Option<Syntax>,
    rec: DiskRecord,
    banner: Option<Banner>,
    large_size: u64,
    preview: bool,
    split: bool,
    preview_blocks: Option<(u64, std::rc::Rc<Vec<crate::editing::markdown_preview::Block>>)>,
    sync_key: Option<(usize, usize, u64, i32)>,
    parsed_at: Option<std::time::Instant>,
}

impl DocState {
    fn new(buf: Buffer, path: Option<PathBuf>) -> Self {
        let rec = path.as_deref().map(DiskRecord::current).unwrap_or_else(DiskRecord::absent);
        Self {
            buf,
            path,
            top: 0,
            left: 0,
            search: SearchModel::default(),
            syntax: None,
            rec,
            banner: None,
            large_size: 0,
            preview: false,
            split: false,
            preview_blocks: None,
            sync_key: None,
            parsed_at: None,
        }
    }
}

/// One file tab. The active tab's state lives in the pane's own fields (`state` is `None` then).
struct Slot {
    id: u64,
    state: Option<DocState>,
}

fn next_doc_id() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Payload of a file tab being dragged along the strip (`pane` keeps a tab from moving into another editor).
#[derive(Clone)]
struct FileTabDrag {
    pane: gpui_kit::EntityId,
    id: u64,
    name: String,
}

/// What follows the pointer while a file tab is dragged.
struct FileTabDragView(String);

impl Render for FileTabDragView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let th = &config::get().theme;
        div()
            .px(px(8.0))
            .h(px(22.0))
            .flex()
            .items_center()
            .rounded(px(5.0))
            .text_size(px(11.0))
            .text_color(hsla(th.foreground))
            .bg(hsla(crate::settings::config::mix_rgb(th.background, th.foreground, 0.25)))
            .child(self.0.clone())
    }
}

/// Result of closing a file tab.
pub enum TabClosed {
    /// It was the only file: nothing was changed, the caller closes the pane.
    LastOne,
    /// The tab is gone; the pane lives on.
    Closed,
}

pub struct EditorPane {
    /// File tabs, in display order; `active` indexes the one whose state is in the fields below.
    docs: Vec<Slot>,
    active: usize,
    buf: Buffer,
    path: Option<PathBuf>,
    focus_handle: FocusHandle,
    cw: Pixels,
    lh: Pixels,
    origin: gpui_kit::Point<Pixels>,
    view: Size<Pixels>,
    /// First visible line, and (no-wrap mode) first visible display column.
    top: usize,
    left: usize,
    wheel: (f32, f32),
    drag: Option<Drag>,
    /// Scrollbar thumb being dragged: axis and the grab offset inside the thumb (px).
    sb_drag: Option<(Axis, f32)>,
    /// Widest line (display columns) of the buffer, cached per buffer revision.
    widest: std::cell::Cell<(u64, usize)>,
    /// IME composition text, drawn at the cursor.
    marked: Option<String>,
    marked_sel: Range<usize>,
    /// Inline find/replace bar.
    search: SearchModel,
    /// Tree-sitter state (None = plain text: unknown extension, disabled, or too large).
    syntax: Option<Syntax>,
    /// What the file on disk looked like when this pane last read or wrote it.
    rec: DiskRecord,
    banner: Option<Banner>,
    /// Size of the file that raised `Banner::TooLarge`.
    large_size: u64,
    /// Markdown preview shown in place of the text (the buffer, cursor and scroll state are left as they are).
    preview: bool,
    /// Side-by-side mode (issue #46): editor on the left, live preview on the right. Exclusive with `preview`.
    split: bool,
    preview_scroll: gpui_kit::ScrollHandle,
    /// Last state the split preview was scroll-synced for: (editor top line, editor max top, revision, preview max offset px).
    sync_key: Option<(usize, usize, u64, i32)>,
    /// When the preview blocks were last parsed (large documents are re-parsed at most every `REPARSE_MS` while typing in split view).
    parsed_at: Option<std::time::Instant>,
    /// Selectable text of the preview and the selection over it (copy only: the preview is read-only).
    preview_runs: std::rc::Rc<std::cell::RefCell<crate::editing::markdown_view::Runs>>,
    /// The mouse button is down over the preview (a selection is being dragged).
    preview_drag: bool,
    /// Parsed document, per buffer revision.
    preview_blocks: Option<(u64, std::rc::Rc<Vec<crate::editing::markdown_preview::Block>>)>,
    /// Mermaid diagrams by source key; rendered on a background thread, kept while the pane lives.
    diagrams: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<u64, crate::editing::markdown_view::Diagram>>>,
}

impl EventEmitter<PaneEvent> for EditorPane {}

impl Focusable for EditorPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EditorPane {
    pub fn new(buf: Buffer, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (cw, lh) = metrics(window.text_system());
        let rec = path.as_deref().map(DiskRecord::current).unwrap_or_else(DiskRecord::absent);
        Self {
            docs: vec![Slot { id: next_doc_id(), state: None }],
            active: 0,
            rec,
            banner: None,
            large_size: 0,
            buf,
            path,
            focus_handle: cx.focus_handle(),
            cw,
            lh,
            origin: Default::default(),
            view: Size::default(),
            top: 0,
            left: 0,
            wheel: (0.0, 0.0),
            drag: None,
            sb_drag: None,
            widest: std::cell::Cell::new((u64::MAX, 0)),
            marked: None,
            marked_sel: 0..0,
            search: SearchModel::default(),
            syntax: None,
            preview: false,
            split: false,
            sync_key: None,
            parsed_at: None,
            preview_scroll: gpui_kit::ScrollHandle::new(),
            preview_runs: Default::default(),
            preview_drag: false,
            preview_blocks: None,
            diagrams: Default::default(),
        }
    }

    /// The file is Markdown (same rule as the highlighter: `md` / `markdown` / `mdx`).
    fn is_markdown(&self) -> bool {
        self.path.as_deref().and_then(Lang::from_path) == Some(Lang::Markdown)
    }

    /// Edit <-> preview. Only the view changes: buffer, cursor, selection, scroll and undo are untouched.
    fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if !self.is_markdown() {
            cx.emit(PaneEvent::Notice("Preview: only Markdown files (.md / .markdown / .mdx)".into()));
            return;
        }
        self.preview = !self.preview;
        self.split = false;
        self.preview_runs.borrow_mut().sel = None;
        self.preview_drag = false;
        self.marked = None;
        self.drag = None;
        self.sb_drag = None;
        cx.notify();
    }

    /// Side-by-side on/off. Only the view changes (buffer, cursor, scroll, undo untouched). Too narrow a pane
    /// shows the editor alone (the choice is kept, so widening the pane brings the preview back).
    fn toggle_split(&mut self, cx: &mut Context<Self>) {
        if !self.is_markdown() {
            cx.emit(PaneEvent::Notice("Split preview: only Markdown files (.md / .markdown / .mdx)".into()));
            return;
        }
        self.split = !self.split;
        self.preview = false;
        self.preview_runs.borrow_mut().sel = None;
        self.preview_drag = false;
        self.marked = None;
        self.drag = None;
        self.sb_drag = None;
        self.reveal_cursor();
        cx.notify();
    }

    /// Split view is on and the pane is wide enough for it.
    fn split_active(&self) -> bool {
        self.split && !self.preview && f32::from(self.view.width) >= SPLIT_MIN_W && self.is_markdown()
    }

    /// Width of the editing half (the whole pane unless split).
    fn edit_w(&self) -> Pixels {
        if self.split_active() { self.view.width * 0.5 } else { self.view.width }
    }

    /// The point is over the preview half of a split pane.
    fn in_split_preview(&self, p: gpui_kit::Point<Pixels>) -> bool {
        self.split_active() && p.x >= self.origin.x + self.edit_w() && p.y >= self.origin.y + px(TOOLBAR_H)
    }

    /// The preview: the current buffer (saved or not) as formatted blocks in a scroll container of its own.
    fn render_preview(&mut self, split: bool, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let rev = self.buf.revision();
        let stale = self.preview_blocks.as_ref().is_none_or(|(r, _)| *r != rev);
        let wait = split
            && stale
            && self.preview_blocks.is_some()
            && self.buf.line_count() > DEBOUNCE_LINES
            && self.parsed_at.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(REPARSE_MS));
        if wait {
            // Typing in a big document: keep the previous blocks for a moment and repaint once it has settled.
            let this = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(REPARSE_MS + 20)).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        } else if stale {
            self.parsed_at = Some(std::time::Instant::now());
            self.preview_blocks = Some((rev, std::rc::Rc::new(crate::editing::markdown_preview::parse(&self.buf.contents()))));
            // Run indices belong to the old document.
            self.preview_runs.borrow_mut().sel = None;
        }
        let blocks = self.preview_blocks.as_ref().map(|(_, b)| b.clone()).unwrap_or_default();
        let diagrams = self.diagrams.clone();
        let wanted: std::rc::Rc<std::cell::RefCell<Vec<(u64, String)>>> = Default::default();
        let lookup = {
            let (diagrams, wanted) = (diagrams.clone(), wanted.clone());
            std::rc::Rc::new(move |key: u64, src: &str| {
                use crate::editing::markdown_view::Diagram;
                if let Some(d) = diagrams.borrow().get(&key) {
                    return d.clone();
                }
                diagrams.borrow_mut().insert(key, Diagram::Pending);
                wanted.borrow_mut().push((key, src.to_string()));
                Diagram::Pending
            })
        };
        let st = crate::editing::markdown_view::Style::from_config(&config::get(), lookup, self.preview_runs.clone());
        let body = crate::editing::markdown_view::render(&blocks, &st);
        // Diagrams seen for the first time: render them off the UI thread, then repaint.
        for (key, src) in wanted.take() {
            let (this, diagrams) = (cx.entity().downgrade(), diagrams.clone());
            cx.spawn(async move |_, cx| {
                use crate::editing::markdown_view::Diagram;
                let res = cx.background_executor().spawn(async move { crate::editing::markdown_preview::render_mermaid(&src) }).await;
                let d = match res {
                    Ok(svg) => Diagram::Ready(std::sync::Arc::new(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Svg, svg.into_bytes()))),
                    Err(e) => Diagram::Failed(e),
                };
                diagrams.borrow_mut().insert(key, d);
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        let (top, left, bottom) = if split { (self.banner_h(), self.edit_w(), self.bar_h()) } else { (px(TOOLBAR_H), px(0.0), px(0.0)) };
        let th = config::get().theme.clone();
        div()
            .id("md-preview")
            .absolute()
            .top(top)
            .left(left)
            .right_0()
            .bottom(bottom)
            .when(split, |d| {
                d.bg(crate::pane::terminal::bg_alpha(th.background))
                    .border_l_1()
                    .border_color(hsla(crate::settings::config::mix_rgb(th.background, th.foreground, 0.2)))
            })
            .overflow_y_scroll()
            .track_scroll(&self.preview_scroll)
            .child(div().w_full().max_w(px(860.0)).mx_auto().px(px(28.0)).py(px(20.0)).child(body))
            .into_any_element()
    }

    /// Scroll sync (editor -> preview): the preview shows the same fraction of the document as the editor's
    /// first visible line. Applied only when the editor scroll, the text or the preview's height changed, so
    /// scrolling the preview by hand sticks until the editor moves again.
    fn sync_preview_scroll(&mut self) {
        let (top, max_top) = (self.top, self.max_top());
        let max = self.preview_scroll.max_offset().y;
        let key = (top, max_top, self.buf.revision(), f32::from(max) as i32);
        if self.sync_key == Some(key) {
            return;
        }
        self.sync_key = Some(key);
        let frac = if max_top == 0 { 0.0 } else { top as f32 / max_top as f32 };
        self.preview_scroll.set_offset(point(px(0.0), px(-frac * f32::from(max))));
    }

    /// Keys while previewing: scrolling only (nothing edits the hidden text).
    fn preview_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let page = f32::from(self.view.height) * 0.9;
        let step = f32::from(self.lh) * 3.0;
        let off = self.preview_scroll.offset();
        let max = self.preview_scroll.max_offset().y;
        let y = f32::from(off.y);
        let ny = match key {
            "up" => y + step,
            "down" => y - step,
            "pageup" => y + page,
            "pagedown" | "space" => y - page,
            "home" => 0.0,
            "end" => -f32::from(max),
            _ => return,
        };
        self.preview_scroll.set_offset(point(off.x, px(ny.clamp(-f32::from(max), 0.0))));
        cx.notify();
        cx.stop_propagation();
    }

    /// Mouse down in the preview: place the selection (double click = word, triple = the whole paragraph / line).
    fn preview_press(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let mut runs = self.preview_runs.borrow_mut();
        let Some(p) = runs.hit(e.position) else { return };
        runs.sel = match e.click_count {
            1 if e.modifiers.shift => Some((runs.sel.map_or(p, |(a, _)| a), p)),
            1 => Some((p, p)),
            n => runs.unit_at(p, n > 2),
        };
        drop(runs);
        self.preview_drag = true;
        cx.notify();
    }

    /// Dragging in the preview extends the selection; near the top or bottom edge it also scrolls.
    fn preview_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.preview_drag {
            return;
        }
        // The button was released outside the pane (no mouse-up reaches us there): the drag is over.
        if e.pressed_button.is_none() {
            self.preview_drag = false;
            return;
        }
        // Moves stop arriving once the pointer leaves the pane, so scroll when it is near the edge, not past it.
        let (top, bottom, edge) = (self.origin.y + px(TOOLBAR_H), self.origin.y + self.view.height, px(24.0));
        let dy = if e.position.y < top + edge { 24.0 } else if e.position.y > bottom - edge { -24.0 } else { 0.0 };
        if dy != 0.0 {
            let (off, max) = (self.preview_scroll.offset(), f32::from(self.preview_scroll.max_offset().y));
            self.preview_scroll.set_offset(point(off.x, px((f32::from(off.y) + dy).clamp(-max, 0.0))));
        }
        let mut runs = self.preview_runs.borrow_mut();
        if let (Some(p), Some((a, _))) = (runs.hit(e.position), runs.sel) {
            runs.sel = Some((a, p));
        }
        drop(runs);
        cx.notify();
    }

    pub fn refresh_metrics(&mut self, window: &Window, cx: &mut Context<Self>) {
        (self.cw, self.lh) = metrics(window.text_system());
        self.reveal_cursor();
        cx.notify();
    }

    // --- file tabs -------------------------------------------------------------

    /// Exchange the live per-file fields with `d`.
    fn swap_doc(&mut self, d: &mut DocState) {
        std::mem::swap(&mut self.buf, &mut d.buf);
        std::mem::swap(&mut self.path, &mut d.path);
        std::mem::swap(&mut self.top, &mut d.top);
        std::mem::swap(&mut self.left, &mut d.left);
        std::mem::swap(&mut self.search, &mut d.search);
        std::mem::swap(&mut self.syntax, &mut d.syntax);
        std::mem::swap(&mut self.rec, &mut d.rec);
        std::mem::swap(&mut self.banner, &mut d.banner);
        std::mem::swap(&mut self.large_size, &mut d.large_size);
        std::mem::swap(&mut self.preview, &mut d.preview);
        std::mem::swap(&mut self.split, &mut d.split);
        std::mem::swap(&mut self.preview_blocks, &mut d.preview_blocks);
        std::mem::swap(&mut self.sync_key, &mut d.sync_key);
        std::mem::swap(&mut self.parsed_at, &mut d.parsed_at);
        // View state that is not the file's own: cached per buffer revision, or a gesture in progress.
        self.widest.set((u64::MAX, 0));
        self.marked = None;
        self.marked_sel = 0..0;
        self.drag = None;
        self.sb_drag = None;
    }

    pub fn doc_count(&self) -> usize {
        self.docs.len()
    }

    /// Id of the active file tab (stable while the tab lives; used by the workspace to name a tab to close).
    pub fn active_doc_id(&self) -> u64 {
        self.docs[self.active].id
    }

    /// Make the tab at `ix` the active one.
    fn activate_ix(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix == self.active || ix >= self.docs.len() {
            return;
        }
        let Some(mut d) = self.docs[ix].state.take() else { return };
        self.swap_doc(&mut d);
        self.docs[self.active].state = Some(d);
        self.active = ix;
        self.reset_preview();
        self.reveal_cursor();
        self.changed(cx);
    }

    /// Make the tab with this id the active one.
    pub fn activate_doc(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(ix) = self.docs.iter().position(|s| s.id == id) {
            self.activate_ix(ix, cx);
        }
    }

    /// Some file tab holds the file `key` (see `canon_key`).
    pub fn has_path(&self, key: &Path) -> bool {
        self.doc_with(key).is_some()
    }

    /// Activate the tab holding the file `key`, if any.
    pub fn show_path(&mut self, key: &Path, cx: &mut Context<Self>) {
        if let Some(ix) = self.doc_with(key) {
            self.activate_ix(ix, cx);
        }
    }

    /// Index of the tab holding the file `key` (see `canon_key`).
    fn doc_with(&self, key: &Path) -> Option<usize> {
        (0..self.docs.len()).find(|&i| {
            let path = if i == self.active { self.path.as_deref() } else { self.docs[i].state.as_ref().and_then(|d| d.path.as_deref()) };
            path.is_some_and(|p| crate::pane::ipc_proto::canon_key(p) == key)
        })
    }

    /// Show `path` in a file tab: the tab that already holds it is activated, otherwise `buf` opens as a new tab
    /// next to the active one. Returns whether a new tab was added.
    pub fn open_tab(&mut self, buf: Buffer, path: PathBuf, cx: &mut Context<Self>) -> bool {
        if let Some(ix) = self.doc_with(&crate::pane::ipc_proto::canon_key(&path)) {
            self.activate_ix(ix, cx);
            return false;
        }
        let at = self.active + 1;
        self.docs.insert(at, Slot { id: next_doc_id(), state: Some(DocState::new(buf, Some(path))) });
        self.activate_ix(at, cx);
        true
    }

    /// Drag and drop: move tab `from` to the place of tab `to` (both ids). The active file stays active.
    fn move_doc(&mut self, from: u64, to: u64, cx: &mut Context<Self>) {
        let (Some(f), Some(t)) = (self.docs.iter().position(|s| s.id == from), self.docs.iter().position(|s| s.id == to)) else { return };
        if f == t {
            return;
        }
        let slot = self.docs.remove(f);
        self.docs.insert(t, slot);
        self.active = crate::editing::filetabs::active_after_move(self.active, f, t);
        self.changed(cx);
    }

    /// Close the file tab `id` (unsaved changes are the caller's business: it asked first).
    pub fn close_doc(&mut self, id: u64, cx: &mut Context<Self>) -> TabClosed {
        let Some(ix) = self.docs.iter().position(|s| s.id == id) else { return TabClosed::Closed };
        if self.docs.len() == 1 {
            return TabClosed::LastOne;
        }
        let was_active = ix == self.active;
        self.docs.remove(ix);
        let new_active = crate::editing::filetabs::active_after_close(self.active, ix, self.docs.len());
        if was_active {
            let mut d = self.docs[new_active].state.take().expect("inactive tab has its state");
            self.swap_doc(&mut d); // the closed file's state ends up in `d` and is dropped
            self.active = new_active;
            self.reset_preview();
            self.reveal_cursor();
        } else {
            self.active = new_active;
        }
        self.changed(cx);
        TabClosed::Closed
    }

    /// Titles of the file tabs with unsaved changes (only tab `only` when given).
    pub fn dirty_titles(&self, only: Option<u64>) -> Vec<String> {
        let name = |p: &Option<PathBuf>| p.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Untitled".into());
        (0..self.docs.len())
            .filter(|&i| only.is_none_or(|o| o == self.docs[i].id))
            .filter_map(|i| {
                if i == self.active {
                    self.buf.is_dirty().then(|| name(&self.path))
                } else {
                    self.docs[i].state.as_ref().filter(|d| d.buf.is_dirty()).map(|d| name(&d.path))
                }
            })
            .collect()
    }

    /// Save the unsaved file tabs (only tab `only` when given), each activated in turn. `Ok(false)` = that
    /// tab has no path yet and is now the active one (the caller asks for a save destination).
    pub fn save_dirty_docs(&mut self, only: Option<u64>, cx: &mut Context<Self>) -> Result<bool, String> {
        let ids: Vec<u64> = self.docs.iter().map(|s| s.id).filter(|id| only.is_none_or(|o| o == *id)).collect();
        for id in ids {
            let Some(ix) = self.docs.iter().position(|s| s.id == id) else { continue };
            let dirty = if ix == self.active { self.buf.is_dirty() } else { self.docs[ix].state.as_ref().is_some_and(|d| d.buf.is_dirty()) };
            if !dirty {
                continue;
            }
            self.activate_ix(ix, cx);
            if !self.save()? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // --- file state ---------------------------------------------------------

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The text of the active document (what an embedded editor, e.g. the Issue body, hands back).
    pub fn contents(&self) -> String {
        self.buf.contents()
    }

    /// Cursor to the start of the 1-based `line` and scroll to it.
    pub fn goto_line(&mut self, line: usize, cx: &mut Context<Self>) {
        self.buf.goto_line(line);
        self.reveal_cursor();
        self.changed(cx);
    }

    /// Any file tab has unsaved changes.
    pub fn is_dirty(&self) -> bool {
        self.buf.is_dirty() || self.docs.iter().any(|s| s.state.as_ref().is_some_and(|d| d.buf.is_dirty()))
    }

    /// The active file has unsaved changes (the ● of the file name / its tab).
    fn active_dirty(&self) -> bool {
        self.buf.is_dirty()
    }

    /// File name, or "Untitled" without a path.
    pub fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into())
    }

    /// Tab/pane title with the unsaved mark.
    pub fn display_title(&self) -> String {
        if self.active_dirty() { format!("● {}", self.title()) } else { self.title() }
    }

    /// Write to the path. `Ok(false)` = there is no path yet (caller asks for one).
    /// Refuses (`Err`, and the pane asks about overwriting) when the disk holds a
    /// version this pane has not seen.
    pub fn save(&mut self) -> Result<bool, String> {
        if self.path.is_some() && self.save_blocked() {
            self.banner = Some(Banner::ConfirmOverwrite);
            return Err("the file changed on disk; confirm the overwrite in its editor first".into());
        }
        self.save_unchecked()
    }

    fn save_unchecked(&mut self) -> Result<bool, String> {
        let Some(p) = self.path.clone() else { return Ok(false) };
        self.rec = write_buffer(&p, &mut self.buf)?;
        self.banner = None;
        Ok(true)
    }

    /// Save under a new path; the path is adopted only on success. Language, title and
    /// the file being watched follow the new path.
    pub fn save_to(&mut self, path: PathBuf) -> Result<(), String> {
        self.rec = write_buffer(&path, &mut self.buf)?;
        self.path = Some(path);
        self.banner = None;
        self.marked = None;
        Ok(())
    }

    /// The pane now holds another document: the cached preview blocks (keyed on the buffer revision, which
    /// restarts at 0 for a fresh buffer and so can equal the old key) and their selection / scroll belong to
    /// the old one. Preview mode only stays on for a Markdown file.
    fn reset_preview(&mut self) {
        self.preview_blocks = None;
        self.preview_runs.borrow_mut().sel = None;
        self.preview_drag = false;
        self.preview_scroll.set_offset(point(px(0.0), px(0.0)));
        if !self.is_markdown() {
            self.preview = false;
            self.split = false;
        }
    }

    /// Save as the Save action does (with the external-change check).
    pub fn request_save(&mut self, cx: &mut Context<Self>) {
        self.do_save(cx);
    }

    /// The disk has a version newer than what this pane last read or wrote.
    fn save_blocked(&self) -> bool {
        matches!(self.banner, Some(Banner::Changed | Banner::ConfirmReload))
            || self.path.as_deref().is_some_and(|p| self.rec.check(p).0 == Change::Modified)
    }

    // --- cursor / scroll state for session restore ---------------------------------

    pub fn view_state(&self) -> EditorView {
        let (line, col) = self.buf.line_col(self.buf.cursor());
        EditorView { line, col, top: self.top, left: self.left }
    }

    /// The file tabs for the session file: those with a path, in order, and the index of the active one among
    /// them (an untitled active tab counts as the first).
    pub fn tab_states(&self) -> (Vec<EditorTab>, usize) {
        let mut tabs = Vec::new();
        let mut active = 0;
        for (i, s) in self.docs.iter().enumerate() {
            let (path, buf, top, left) = if i == self.active {
                (&self.path, &self.buf, self.top, self.left)
            } else {
                let Some(d) = s.state.as_ref() else { continue };
                (&d.path, &d.buf, d.top, d.left)
            };
            let Some(p) = path else { continue };
            if i == self.active {
                active = tabs.len();
            }
            let (line, col) = buf.line_col(buf.cursor());
            tabs.push(EditorTab { path: p.clone(), view: EditorView { line, col, top, left } });
        }
        (tabs, active)
    }

    pub fn restore_view(&mut self, v: &EditorView) {
        let l = v.line.min(self.buf.line_count() - 1);
        let pos = self.buf.line_start(l) + v.col.min(self.buf.line_len(l));
        self.buf.set_cursor(pos, false);
        self.top = v.top.min(self.buf.line_count() - 1);
        self.left = v.left;
    }

    // --- external changes ------------------------------------------------------------

    /// Look at the file on disk (called about once a second and when the window is
    /// activated). A clean buffer follows the file; unsaved edits make a conflict bar.
    pub fn poll_external(&mut self, cx: &mut Context<Self>) {
        self.poll_active(cx);
        // The other file tabs are watched too: each one is swapped in for its check and back out.
        for i in 0..self.docs.len() {
            if i == self.active {
                continue;
            }
            if let Some(mut d) = self.docs[i].state.take() {
                self.swap_doc(&mut d);
                self.poll_active(cx);
                self.swap_doc(&mut d);
                self.docs[i].state = Some(d);
            }
        }
    }

    fn poll_active(&mut self, cx: &mut Context<Self>) {
        if matches!(self.banner, Some(Banner::Changed | Banner::ConfirmReload | Banner::ConfirmOverwrite | Banner::TooLarge)) {
            return; // waiting for the user
        }
        let Some(path) = self.path.clone() else { return };
        let (change, now) = self.rec.check(&path);
        match diskwatch::decide(change, self.active_dirty()) {
            Action::Nothing => self.rec = now, // e.g. touched, same content
            Action::Reload => {
                // A file that grew past the threshold is not read behind the user's back.
                match largefile::warn_size(&path, config::get().editor.large_file_warn_bytes) {
                    Some(size) => {
                        self.large_size = size;
                        self.banner = Some(Banner::TooLarge);
                        cx.emit(PaneEvent::Notice(format!("外部で変更されましたが大きいため再読み込みしません ({}): {}", largefile::format_mb(size), self.title())));
                        self.changed(cx);
                    }
                    None => {
                        self.reload_from_disk(cx);
                    }
                }
            }
            Action::Warn(c) => {
                self.banner = Some(if c == Change::Deleted { Banner::Deleted } else { Banner::Changed });
                if c == Change::Deleted {
                    self.rec = now; // saving recreates it without a second question
                }
                self.changed(cx);
            }
        }
    }

    /// Replace the buffer with the file's content (cursor line/column and scroll kept
    /// where they still exist). On failure the buffer stays and a bar tells the user.
    fn reload_from_disk(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(path) = self.path.clone() else { return false };
        let loaded = std::fs::read(&path)
            .map_err(|e| format!("{}: {e}", path.display()))
            .and_then(|bytes| buffer::decode(&bytes).map(|b| (b, bytes)).map_err(|e| format!("{}: {e}", path.display())));
        match loaded {
            Ok((new, bytes)) => {
                self.buf.reload_from(new);
                self.rec = DiskRecord::after_io(&path, &bytes);
                self.syntax = None; // the old tree belongs to the old text
                self.marked = None;
                self.banner = None;
                self.top = self.top.min(self.buf.line_count() - 1);
                cx.emit(PaneEvent::Notice(format!("外部の変更を再読み込みしました: {}", self.title())));
                self.changed(cx);
                true
            }
            Err(e) => {
                cx.emit(PaneEvent::Notice(format!("外部の変更を再読み込みできません: {e}")));
                self.banner = Some(Banner::Changed);
                self.changed(cx);
                false
            }
        }
    }

    /// Bar button "再読み込み": with unsaved edits, ask before discarding them.
    fn banner_reload(&mut self, cx: &mut Context<Self>) {
        if self.active_dirty() {
            self.banner = Some(Banner::ConfirmReload);
            cx.notify();
        } else {
            self.reload_from_disk(cx);
        }
    }

    fn banner_discard_reload(&mut self, cx: &mut Context<Self>) {
        self.reload_from_disk(cx);
    }

    /// Bar button "自分の変更を保持": ignore the external change; the next save overwrites it.
    fn banner_keep(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.path.as_deref() {
            self.rec = DiskRecord::current(p);
        }
        self.banner = None;
        cx.emit(PaneEvent::Notice("自分の変更を保持しました。保存すると外部の変更を上書きします".into()));
        self.changed(cx);
    }

    fn banner_cancel(&mut self, cx: &mut Context<Self>) {
        self.banner = match self.banner {
            Some(Banner::ConfirmReload) => Some(Banner::Changed),
            Some(Banner::ConfirmOverwrite) => None,
            b => b,
        };
        cx.notify();
    }

    fn banner_dismiss(&mut self, cx: &mut Context<Self>) {
        self.banner = None;
        cx.notify();
    }

    /// Overwrite the disk version (confirmed, or nothing to confirm).
    fn write_now(&mut self, cx: &mut Context<Self>) {
        match self.save_unchecked() {
            Ok(true) => {
                let p = self.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                cx.emit(PaneEvent::Notice(format!("Saved {p}")));
                self.changed(cx);
            }
            Ok(false) => cx.emit(PaneEvent::NeedSavePath),
            Err(e) => cx.emit(PaneEvent::Notice(format!("Save failed: {e}"))),
        }
    }

    /// Status bar text: position, encoding, line ending, path.
    pub fn status(&self) -> String {
        let (l, c) = self.buf.line_col(self.buf.cursor());
        format!(
            "Ln {}, Col {}  ·  UTF-8  ·  {}{}  ·  {}{}",
            l + 1,
            c + 1,
            self.buf.eol.label(),
            self.syntax_note(),
            self.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "Untitled".into()),
            if self.active_dirty() { " ●" } else { "" }
        )
    }

    /// Status text about highlighting: the language, or why it is off for a known one.
    fn syntax_note(&self) -> String {
        let c = &config::get().editor;
        let Some(lang) = self.path.as_deref().and_then(Lang::from_path).filter(|_| c.syntax_highlight) else {
            return String::new();
        };
        if self.buf.len_bytes() > c.syntax_max_bytes {
            format!("  ·  {} (highlight off: over {})", lang.name(), human_bytes(c.syntax_max_bytes))
        } else {
            format!("  ·  {}", lang.name())
        }
    }

    /// Keep the syntax tree in step with the buffer (incremental), or drop it.
    fn sync_syntax(&mut self) {
        let c = &config::get().editor;
        let lang = self
            .path
            .as_deref()
            .and_then(Lang::from_path)
            .filter(|_| c.syntax_highlight && self.buf.len_bytes() <= c.syntax_max_bytes);
        match (lang, self.syntax.as_mut()) {
            (None, _) => {
                self.syntax = None;
                self.buf.take_edits();
            }
            (Some(l), Some(s)) if s.lang == l => s.update(&mut self.buf),
            (Some(l), _) => {
                self.syntax = Syntax::new(l);
                match self.syntax.as_mut() {
                    Some(s) => s.update(&mut self.buf),
                    None => {
                        self.buf.take_edits();
                    }
                }
            }
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        cx.emit(PaneEvent::Changed);
    }

    fn do_save(&mut self, cx: &mut Context<Self>) {
        if self.path.is_some() && self.save_blocked() {
            self.banner = Some(Banner::ConfirmOverwrite);
            self.changed(cx);
            return;
        }
        self.write_now(cx);
    }

    // --- layout --------------------------------------------------------------

    fn tab(&self) -> usize {
        config::get().editor.tab_width
    }

    fn wrap(&self) -> bool {
        config::get().editor.wrap
    }

    /// Height of one row of the search bar.
    fn bar_row_h(&self) -> Pixels {
        self.lh + px(8.0)
    }

    /// Height taken by the search bar at the bottom (0 when closed).
    fn bar_h(&self) -> Pixels {
        if self.search.open { self.bar_row_h() * if self.search.show_replace { 2.0 } else { 1.0 } } else { px(0.0) }
    }

    /// Height above the first text row: the toolbar strip plus the file-on-disk bar (when shown).
    fn banner_h(&self) -> Pixels {
        px(TOOLBAR_H) + if self.banner.is_some() { self.bar_row_h() } else { px(0.0) }
    }

    /// Height available to the text rows.
    fn text_h(&self) -> Pixels {
        (self.view.height - self.bar_h() - self.banner_h()).max(self.lh)
    }

    fn rows(&self) -> usize {
        ((f32::from(self.text_h()) / f32::from(self.lh) + 1e-3).floor() as usize).max(1)
    }

    fn gutter_cols(&self) -> usize {
        if config::get().editor.line_numbers {
            self.buf.line_count().to_string().len().max(3) + 2
        } else {
            0
        }
    }

    fn text_x0(&self) -> Pixels {
        self.cw * (self.gutter_cols() as f32 + 0.5)
    }

    fn text_cols(&self) -> usize {
        let w = f32::from(self.edit_w() - self.text_x0()) / f32::from(self.cw);
        (w.floor() as usize).max(2)
    }

    fn vrows(&self) -> Vec<VRow> {
        let (tab, wrap, n_rows, cols) = (self.tab(), self.wrap(), self.rows(), self.text_cols());
        let mut out = Vec::new();
        let mut line = self.top;
        while out.len() < n_rows && line < self.buf.line_count() {
            if wrap {
                let chunks = wrap_chunks(&self.buf.line_text(line), cols, tab);
                let n = chunks.len();
                for (i, r) in chunks.into_iter().enumerate() {
                    out.push(VRow { line, start: r.start, end: r.end, first: i == 0, last: i + 1 == n });
                    if out.len() >= n_rows {
                        break;
                    }
                }
            } else {
                out.push(VRow { line, start: 0, end: self.buf.line_len(line), first: true, last: true });
            }
            line += 1;
        }
        out
    }

    fn row_str(&self, r: &VRow) -> String {
        let s = self.buf.line_text(r.line);
        if r.start == 0 && r.end >= s.chars().count() {
            s
        } else {
            s.chars().skip(r.start).take(r.end - r.start).collect()
        }
    }

    /// (index into `rows`, display column inside that row) of the cursor.
    fn cursor_in_rows(&self, rows: &[VRow]) -> Option<(usize, usize)> {
        let (l, ch) = self.buf.line_col(self.buf.cursor());
        let i = rows.iter().position(|r| r.line == l && r.start <= ch && (ch < r.end || (ch == r.end && r.last)))?;
        let s = self.row_str(&rows[i]);
        Some((i, col_of(&s, ch - rows[i].start, self.tab())))
    }

    /// Scroll so the cursor is visible.
    fn reveal_cursor(&mut self) {
        let rows = self.rows();
        let tab = self.tab();
        let (l, ch) = self.buf.line_col(self.buf.cursor());
        if self.wrap() {
            self.left = 0;
            let cols = self.text_cols();
            let chunks_of = |this: &Self, ln: usize| wrap_chunks(&this.buf.line_text(ln), cols, tab);
            let cc = chunks_of(self, l);
            let sub = cc.iter().position(|r| ch < r.end).unwrap_or(cc.len() - 1);
            if l < self.top {
                self.top = l;
                return;
            }
            let mut acc = 0;
            let mut ln = self.top;
            let fits = loop {
                if ln == l {
                    break acc + sub + 1 <= rows;
                }
                acc += chunks_of(self, ln).len();
                if acc > rows {
                    break false;
                }
                ln += 1;
            };
            if !fits {
                let mut acc = sub + 1;
                let mut t = l;
                while t > 0 {
                    let r = chunks_of(self, t - 1).len();
                    if acc + r > rows {
                        break;
                    }
                    acc += r;
                    t -= 1;
                }
                self.top = t;
            }
            return;
        }
        if l < self.top {
            self.top = l;
        } else if l >= self.top + rows {
            self.top = l + 1 - rows;
        }
        let cols = self.text_cols();
        let col = col_of(&self.buf.line_text(l), ch, tab);
        if col < self.left {
            self.left = col;
        } else if col + 2 > self.left + cols {
            self.left = col + 2 - cols;
        }
    }

    fn widest_cols(&self) -> usize {
        let rev = self.buf.revision();
        let (r, w) = self.widest.get();
        if r == rev {
            return w;
        }
        let tab = self.tab();
        let w = (0..self.buf.line_count()).map(|l| col_of(&self.buf.line_text(l), usize::MAX, tab)).max().unwrap_or(0);
        self.widest.set((rev, w));
        w
    }

    fn max_top(&self) -> usize {
        max_top(self.buf.line_count(), self.rows(), self.wrap())
    }

    fn max_left(&self) -> usize {
        if self.wrap() { 0 } else { max_left(self.widest_cols(), self.text_cols()) }
    }

    fn clamp_scroll(&mut self) {
        self.top = self.top.min(self.max_top());
        self.left = self.left.min(self.max_left());
    }

    /// Track rectangles `(x, y, w, h)` in pane coordinates for the vertical / horizontal bars.
    fn tracks(&self) -> ((f32, f32, f32, f32), (f32, f32, f32, f32)) {
        let (w, th, by) = (f32::from(self.edit_w()), f32::from(self.text_h()), f32::from(self.banner_h()));
        let x0 = f32::from(self.text_x0());
        let v_on = self.max_top() > 0;
        let v = (w - SB_W, by, SB_W, th);
        let h = (x0, by + th - SB_W, w - x0 - if v_on { SB_W } else { 0.0 }, SB_W);
        (v, h)
    }

    /// Thumb `(offset, length)` of an axis, in px along its track.
    fn thumb_of(&self, axis: Axis) -> Option<(f32, f32)> {
        let (v, h) = self.tracks();
        match axis {
            Axis::V => thumb(self.max_top(), self.rows(), self.top, v.3, SB_MIN),
            Axis::H => thumb(self.max_left(), self.text_cols(), self.left, h.2, SB_MIN),
        }
    }

    fn set_scroll_from_thumb(&mut self, axis: Axis, thumb_off: f32) {
        let (v, h) = self.tracks();
        match (axis, self.thumb_of(axis)) {
            (Axis::V, Some((_, len))) => self.top = pos_from_thumb(self.max_top(), v.3, len, thumb_off),
            (Axis::H, Some((_, len))) => self.left = pos_from_thumb(self.max_left(), h.2, len, thumb_off),
            _ => {}
        }
    }

    /// A press on a scrollbar: start dragging (jumping the thumb there if the press was on the track).
    fn scrollbar_press(&mut self, pos: gpui_kit::Point<Pixels>) -> bool {
        let (px_, py) = (f32::from(pos.x - self.origin.x), f32::from(pos.y - self.origin.y));
        let (v, h) = self.tracks();
        let inside = |r: (f32, f32, f32, f32)| px_ >= r.0 && px_ < r.0 + r.2 && py >= r.1 && py < r.1 + r.3;
        let axis = if self.thumb_of(Axis::V).is_some() && inside(v) {
            Axis::V
        } else if self.thumb_of(Axis::H).is_some() && !self.wrap() && inside(h) {
            Axis::H
        } else {
            return false;
        };
        let (along, origin) = if axis == Axis::V { (py, v.1) } else { (px_, h.0) };
        let (off, len) = self.thumb_of(axis).unwrap();
        let rel = along - origin;
        let grab = if rel >= off && rel <= off + len { rel - off } else { len / 2.0 };
        self.sb_drag = Some((axis, grab));
        self.set_scroll_from_thumb(axis, rel - grab);
        true
    }

    // --- mouse ---------------------------------------------------------------

    /// Document position under a window point (clamped to the text).
    fn hit(&self, pos: gpui_kit::Point<Pixels>) -> usize {
        let rows = self.vrows();
        let Some(last) = rows.len().checked_sub(1) else { return self.buf.len_chars() };
        let fy = f32::from((pos.y - self.origin.y - self.banner_h()) / self.lh).floor().max(0.0) as usize;
        let row = &rows[fy.min(last)];
        let x = f32::from((pos.x - self.origin.x - self.text_x0()) / self.cw);
        let x = x + if self.wrap() { 0.0 } else { self.left as f32 };
        let s = self.row_str(row);
        let mut idx = char_at_col(&s, x.max(0.0), self.tab());
        if !row.last && idx >= row.end - row.start {
            idx = (row.end - row.start).saturating_sub(1); // never land on the next row's start
        }
        self.buf.line_start(row.line) + row.start + idx
    }

    fn unit_range(&self, unit: Unit, p: usize) -> Range<usize> {
        match unit {
            Unit::Char => p..p,
            Unit::Word => self.buf.word_range_at(p),
            Unit::Line => self.buf.line_range_at(p),
        }
    }

    fn on_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        cx.emit(PaneEvent::Focused);
        if self.preview || self.in_split_preview(e.position) {
            self.preview_press(e, cx);
            return;
        }
        if self.split_active() {
            self.preview_runs.borrow_mut().sel = None;
        }
        if self.scrollbar_press(e.position) {
            self.changed(cx);
            return;
        }
        self.search.field = None;
        self.marked = None;
        let p = self.hit(e.position);
        let unit = match e.click_count {
            1 => Unit::Char,
            2 => Unit::Word,
            _ => Unit::Line,
        };
        let r = self.unit_range(unit, p);
        if unit == Unit::Char {
            self.buf.set_cursor(p, e.modifiers.shift);
        } else {
            self.buf.select(r.start, r.end);
        }
        self.drag = Some(Drag { unit, base: r });
        self.changed(cx);
    }

    fn on_mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.preview || self.preview_drag {
            self.preview_move(e, cx);
            return;
        }
        if let Some((axis, grab)) = self.sb_drag {
            let (v, h) = self.tracks();
            let rel = match axis {
                Axis::V => f32::from(e.position.y - self.origin.y) - v.1,
                Axis::H => f32::from(e.position.x - self.origin.x) - h.0,
            };
            self.set_scroll_from_thumb(axis, rel - grab);
            cx.notify();
            return;
        }
        let Some(d) = &self.drag else { return };
        let (unit, base) = (d.unit, d.base.clone());
        // Dragging past the top/bottom edge scrolls.
        let text_top = self.origin.y + self.banner_h();
        if e.position.y < text_top {
            self.top = self.top.saturating_sub(1);
        } else if e.position.y > text_top + self.text_h() {
            self.top = (self.top + 1).min(self.max_top());
        }
        let p = self.hit(e.position);
        let r = self.unit_range(unit, p);
        if unit == Unit::Char {
            self.buf.set_cursor(p, true);
        } else if r.start < base.start {
            self.buf.select(base.end, r.start);
        } else {
            self.buf.select(base.start, r.end);
        }
        self.changed(cx);
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.preview_drag = false;
        if self.preview {
            return;
        }
        self.drag = None;
        if self.sb_drag.take().is_some() {
            cx.notify();
        }
    }

    fn on_wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        // The preview scrolls itself (natively).
        if self.preview || self.in_split_preview(e.position) {
            return;
        }
        let d = e.delta.pixel_delta(self.lh);
        self.wheel.1 += f32::from(d.y) / f32::from(self.lh);
        self.wheel.0 += f32::from(d.x) / f32::from(self.cw);
        let (dy, dx) = (self.wheel.1.trunc(), self.wheel.0.trunc());
        self.wheel.1 -= dy;
        self.wheel.0 -= dx;
        let max_top = self.max_top() as isize;
        self.top = (self.top as isize - dy as isize).clamp(0, max_top) as usize;
        if !self.wrap() && dx != 0.0 {
            let max_left = self.max_left() as isize;
            self.left = (self.left as isize - dx as isize).clamp(0, max_left) as usize;
        }
        cx.notify();
        cx.stop_propagation();
    }

    // --- keyboard --------------------------------------------------------------

    /// Keys the IME does not take. Plain printable keys are left to the input
    /// handler (`replace_text_in_range`), exactly like the terminal pane.
    fn on_key_down(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        let m = &ks.modifiers;
        if m.control {
            return;
        }
        if self.preview {
            if !m.platform {
                self.preview_key(ks.key.as_str(), cx);
            }
            return;
        }
        if !self.in_bar() {
            match (self.banner, ks.key.as_str()) {
                (Some(Banner::ConfirmReload), "enter") => self.banner_discard_reload(cx),
                (Some(Banner::ConfirmOverwrite), "enter") => self.write_now(cx),
                (Some(Banner::ConfirmReload | Banner::ConfirmOverwrite), "escape") => self.banner_cancel(cx),
                _ => {
                    return self.on_key_down_text(e, cx);
                }
            }
            cx.stop_propagation();
            return;
        }
        self.on_key_down_text(e, cx)
    }

    fn on_key_down_text(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        let m = &ks.modifiers;
        if self.search.open {
            if ks.key == "escape" {
                self.close_search(cx);
                cx.stop_propagation();
                return;
            }
            if self.search.field.is_some() {
                // The bar owns the keyboard: nothing reaches the buffer.
                if self.search_key(ks.key.as_str(), m.shift, m.platform, m.alt, cx) {
                    cx.stop_propagation();
                }
                return;
            }
        }
        let Some(name) = crate::settings::keymap::lookup(crate::settings::keymap::Ctx::Editor, ks) else { return };
        let (ext, tab) = (m.shift, self.tab());
        let page = self.rows().saturating_sub(1).max(1) as isize;
        let b = &mut self.buf;
        match name {
            "editor_move_left" => b.move_left(ext),
            "editor_move_right" => b.move_right(ext),
            "editor_move_up" => b.move_vertical(-1, tab, ext),
            "editor_move_down" => b.move_vertical(1, tab, ext),
            "editor_move_word_left" => b.move_word_left(ext),
            "editor_move_word_right" => b.move_word_right(ext),
            "editor_move_line_start" => b.move_line_start(ext),
            "editor_move_line_end" => b.move_line_end(ext),
            "editor_move_doc_start" => b.move_doc_start(ext),
            "editor_move_doc_end" => b.move_doc_end(ext),
            "editor_move_paragraph_up" => b.move_paragraph_up(ext),
            "editor_move_paragraph_down" => b.move_paragraph_down(ext),
            "editor_page_up" => b.move_vertical(-page, tab, ext),
            "editor_page_down" => b.move_vertical(page, tab, ext),
            "editor_newline" => b.insert_text("\n"),
            "editor_backspace" => b.backspace(),
            "editor_delete" => b.delete_forward(),
            "editor_delete_word_back" => b.delete_word_back(),
            "editor_delete_word_forward" => b.delete_word_forward(),
            "editor_delete_to_line_start" => b.delete_to_line_start(),
            _ => return,
        }
        cx.stop_propagation();
        self.reveal_cursor();
        self.changed(cx);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(f) = self.search.field.filter(|_| self.search.open) {
            let t = self.field_input(f).text();
            if !t.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(t));
            }
        } else if let Some(t) = self.buf.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(t));
        }
    }

    // --- search bar --------------------------------------------------------------

    fn field_input(&mut self, f: Field) -> &mut crate::pane::prompt::LineInput {
        match f {
            Field::Find => &mut self.search.find,
            Field::Replace => &mut self.search.replace,
        }
    }

    /// The bar has the keyboard (typing goes to one of its inputs).
    fn in_bar(&self) -> bool {
        self.search.open && self.search.field.is_some()
    }

    /// Cmd+F / Cmd+Opt+F.
    fn open_search(&mut self, replace: bool, cx: &mut Context<Self>) {
        if !self.search.open {
            self.search.open = true;
            self.search.origin = self.buf.sel_range().start;
        }
        let sel = self.buf.selected_text().filter(|t| !t.contains('\n') && t.chars().count() <= 200);
        if let Some(t) = &sel {
            let q = if self.search.opts.regex { regex::escape(t) } else { t.clone() };
            self.search.find.set(&q);
            self.search.origin = self.buf.sel_range().start;
        }
        self.search.field = Some(Field::Find);
        if replace {
            let had = self.search.show_replace;
            self.search.show_replace = true;
            if had && !self.search.find.text().is_empty() {
                self.search.field = Some(Field::Replace);
            }
        }
        self.search_refresh(true);
        self.reveal_cursor();
        self.changed(cx);
    }

    fn close_search(&mut self, cx: &mut Context<Self>) {
        self.search.open = false;
        self.search.field = None;
        self.marked = None;
        self.reveal_cursor();
        self.changed(cx);
    }

    /// Re-run the search; `jump` selects the first match at/after the origin.
    fn search_refresh(&mut self, jump: bool) {
        self.search.refresh(&self.buf);
        if jump && self.search.has_query() {
            let from = self.search.origin;
            self.search.select_from(&mut self.buf, from);
        }
    }

    fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if !self.search.open {
            self.search.open = true;
            if self.search.find.text().is_empty() {
                self.search.field = Some(Field::Find);
            }
        }
        if self.search.has_query() || !self.search.find.text().is_empty() {
            self.search.refresh(&self.buf);
            let ok = if forward { self.search.next(&mut self.buf) } else { self.search.prev(&mut self.buf) };
            if !ok && self.search.error.is_none() {
                cx.emit(PaneEvent::Notice("No results".into()));
            }
        }
        self.reveal_cursor();
        self.changed(cx);
    }

    fn do_replace(&mut self, cx: &mut Context<Self>) {
        self.search.replace_current(&mut self.buf);
        self.edited(cx);
    }

    fn do_replace_all(&mut self, cx: &mut Context<Self>) {
        if !self.search.open {
            return;
        }
        let n = self.search.replace_all(&mut self.buf);
        cx.emit(PaneEvent::Notice(if n == 0 { "No results".into() } else { format!("Replaced {n} occurrence(s)") }));
        self.edited(cx);
    }

    fn toggle_opt(&mut self, f: impl FnOnce(&mut crate::editing::search::Opts), cx: &mut Context<Self>) {
        if !self.search.open {
            return;
        }
        f(&mut self.search.opts);
        self.search_refresh(true);
        self.reveal_cursor();
        self.changed(cx);
    }

    /// Typing in the find field: update matches and jump from the search origin.
    fn find_text_changed(&mut self, cx: &mut Context<Self>) {
        self.search_refresh(true);
        self.reveal_cursor();
        self.changed(cx);
    }

    /// A key pressed while an input of the bar has focus. Returns whether it was used.
    fn search_key(&mut self, key: &str, shift: bool, cmd: bool, alt: bool, cx: &mut Context<Self>) -> bool {
        let Some(f) = self.search.field else { return false };
        match key {
            "enter" if cmd => return false,
            "enter" => match (f, shift) {
                (Field::Find, false) => self.find_step(true, cx),
                (Field::Find, true) => self.find_step(false, cx),
                (Field::Replace, false) => self.do_replace(cx),
                (Field::Replace, true) => self.find_step(false, cx),
            },
            "left" => self.field_input(f).left(),
            "right" => self.field_input(f).right(),
            "home" => self.field_input(f).home(),
            "end" => self.field_input(f).end(),
            "backspace" if cmd || alt => self.field_input(f).delete_to_start(),
            "backspace" => self.field_input(f).backspace(),
            "delete" => self.field_input(f).delete(),
            _ => return false,
        }
        if matches!(key, "backspace" | "delete") && f == Field::Find {
            self.find_text_changed(cx);
        } else {
            cx.notify();
        }
        true
    }

    /// Text from the IME / typing goes to the focused input of the bar.
    fn bar_insert(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(f) = self.search.field else { return };
        self.field_input(f).insert(text);
        if f == Field::Find {
            self.find_text_changed(cx);
        } else {
            cx.notify();
        }
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.reveal_cursor();
        self.changed(cx);
    }
}

impl EditorPane {
    fn switch_bar_field(&mut self, cx: &mut Context<Self>) {
        if self.search.show_replace {
            self.search.field = match self.search.field {
                Some(Field::Find) => Some(Field::Replace),
                _ => Some(Field::Find),
            };
            cx.notify();
        }
    }

    /// Mouse-down listener of a bar button: runs `f` and keeps the click from the text area.
    fn click(
        cx: &mut Context<Self>,
        f: fn(&mut Self, &mut Context<Self>),
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            f(this, cx);
        })
    }

    /// The file tab strip (shown in the toolbar row from two files on): click to switch, × to close.
    fn render_file_tabs(&self, left: f32, cx: &mut Context<Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        let cfg = config::get();
        let (th, fg) = (&cfg.theme, hsla(cfg.theme.foreground));
        let n = self.docs.len();
        // About 6.6px per character; every tab gets an equal share of the strip, at most 24 characters.
        let max_chars = (((f32::from(self.view.width) - left - 12.0) / n as f32 - 44.0) / 6.6).floor().clamp(6.0, 24.0) as usize;
        let mut strip = div()
            .id("editor-file-tabs")
            .absolute()
            .top_0()
            .left(px(left))
            .right(px(8.0))
            .h(px(TOOLBAR_H))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .overflow_hidden()
            .text_size(px(11.0))
            .text_color(fg);
        for (i, slot) in self.docs.iter().enumerate() {
            let (path, dirty) = if i == self.active {
                (&self.path, self.buf.is_dirty())
            } else {
                let d = slot.state.as_ref();
                (d.map(|d| &d.path).unwrap_or(&None), d.is_some_and(|d| d.buf.is_dirty()))
            };
            let name = path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Untitled".into());
            let (id, active) = (slot.id, i == self.active);
            let full: SharedString = path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "Untitled".into()).into();
            let this = cx.entity();
            let closer = cx.entity();
            let (dropper, pane) = (cx.entity(), cx.entity_id());
            let (drag_name, drag_pane) = (name.clone(), pane);
            let edge = hsla(th.attention_done);
            strip = strip.child(
                div()
                    .id(("file-tab", id as usize))
                    .flex_none()
                    .h(px(22.0))
                    .px(px(8.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .rounded(px(5.0))
                    .whitespace_nowrap()
                    .bg(hsla(crate::settings::config::mix_rgb(th.background, th.foreground, if active { 0.2 } else { 0.06 })))
                    .when(!active, |d| d.opacity(0.75))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        this.update(cx, |p, cx| p.activate_doc(id, cx));
                    })
                    .on_drag(FileTabDrag { pane: drag_pane, id, name: drag_name }, |d, _, _, cx| cx.new(|_| FileTabDragView(d.name.clone())))
                    .drag_over::<FileTabDrag>(move |s, d, _, _| if d.pane == pane && d.id != id { s.border_l_2().border_color(edge) } else { s })
                    .on_drop::<FileTabDrag>(move |d, _, cx| {
                        if d.pane == pane {
                            let from = d.id;
                            dropper.update(cx, |p, cx| p.move_doc(from, id, cx));
                        }
                    })
                    .tooltip(move |_, cx| cx.new(|_| PathTip(full.clone())).into())
                    .when(dirty, |d| d.child(div().text_color(hsla(th.attention)).child("●")))
                    .child(middle_ellipsis(&name, max_chars))
                    .child(
                        div()
                            .id(("file-tab-close", id as usize))
                            .px(px(2.0))
                            .rounded(px(3.0))
                            .opacity(0.6)
                            .hover(|d| d.opacity(1.0))
                            .child("×")
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                cx.stop_propagation();
                                closer.update(cx, |_, cx| cx.emit(PaneEvent::CloseFileTab(id)));
                            }),
                    ),
            );
        }
        strip
    }

    /// The bar at the top about a file that changed, vanished or would be overwritten.
    fn render_banner(&self, cx: &mut Context<Self>) -> Option<gpui_kit::Div> {
        type Handler = fn(&mut EditorPane, &mut Context<EditorPane>);
        let b = self.banner?;
        let large_msg = format!("⚠ ファイルが外部で変更されました。大きいため ({}) 自動では再読み込みしません", largefile::format_mb(self.large_size));
        let cfg = config::get();
        let (th, ec) = (&cfg.theme, &cfg.theme.editor);
        let (msg, buttons): (String, Vec<(&str, Handler)>) = match b {
            Banner::Changed => (
                "⚠ ファイルが外部で変更されました".into(),
                vec![("再読み込み (自分の変更を破棄)", Self::banner_reload), ("自分の変更を保持", Self::banner_keep)],
            ),
            Banner::ConfirmReload => (
                "未保存の変更を破棄して、ディスク上の内容を読み込みますか?".into(),
                vec![("破棄して再読み込み (Enter)", Self::banner_discard_reload), ("キャンセル (Esc)", Self::banner_cancel)],
            ),
            Banner::Deleted => (
                "⚠ ファイルが削除または移動されました (保存すると再作成されます)".into(),
                vec![("保存して再作成", Self::do_save), ("閉じる", Self::banner_dismiss)],
            ),
            Banner::TooLarge => (
                large_msg,
                vec![("再読み込み", Self::banner_reload), ("このまま (自分の内容を保持)", Self::banner_keep)],
            ),
            Banner::ConfirmOverwrite => (
                "⚠ ディスク上のファイルが外部で変更されています。保存すると外部の変更を上書きします".into(),
                vec![("上書き保存 (Enter)", Self::write_now), ("キャンセル (Esc)", Self::banner_cancel)],
            ),
        };
        let (lh, fg) = (self.lh, hsla(th.foreground));
        let mut row = div()
            .flex_none()
            .w_full()
            .h(self.bar_row_h())
            .px(px(8.0))
            .gap(px(6.0))
            .flex()
            .flex_row()
            .items_center()
            .bg(hsla(ec.current_line))
            .border_b_1()
            .border_color(hsla(th.ansi[3]))
            .text_color(fg)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.focus_handle, cx);
                    cx.emit(PaneEvent::Focused);
                }),
            )
            .child(div().flex_1().min_w(px(0.0)).overflow_hidden().whitespace_nowrap().child(msg));
        for (label, f) in buttons {
            row = row.child(
                div()
                    .flex_none()
                    .px(px(7.0))
                    .h(lh)
                    .flex()
                    .items_center()
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .bg(hsla(ec.selection))
                    .child(label)
                    .on_mouse_down(MouseButton::Left, Self::click(cx, f)),
            );
        }
        Some(row)
    }

    /// The find/replace bar drawn over the bottom of the pane.
    fn render_bar(&self, sel: &Range<usize>, cx: &mut Context<Self>) -> gpui_kit::Div {
        let cfg = config::get();
        let (th, ec) = (&cfg.theme, &cfg.theme.editor);
        let (fg, lh, row_h) = (hsla(th.foreground), self.lh, self.bar_row_h());
        let o = self.search.opts;
        let btn = |label: &'static str, active: bool, cx: &mut Context<Self>, f: fn(&mut Self, &mut Context<Self>)| {
            div()
                .flex_none()
                .px(px(7.0))
                .h(lh)
                .flex()
                .items_center()
                .rounded(px(3.0))
                .cursor_pointer()
                .when(active, |d| d.bg(hsla(ec.selection)))
                .child(label)
                .on_mouse_down(MouseButton::Left, Self::click(cx, f))
        };
        let input = |f: Field, cx: &mut Context<Self>| {
            let (inp, hint) = match f {
                Field::Find => (&self.search.find, "Find"),
                Field::Replace => (&self.search.replace, "Replace"),
            };
            let active = self.search.field == Some(f);
            let marked = self.marked.as_ref().filter(|_| active);
            let mut d = div()
                .flex_1()
                .min_w(px(40.0))
                .h(lh + px(2.0))
                .px(px(6.0))
                .flex()
                .flex_row()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .border_1()
                .rounded(px(3.0))
                .border_color(if active { hsla(th.ansi[4]) } else { hsla(ec.line_number) })
                .bg(hsla(th.background));
            if inp.text().is_empty() && marked.is_none() {
                d = d.child(div().text_color(hsla(ec.line_number)).child(hint));
                if active {
                    d = d.child(div().absolute().left(px(6.0)).w(px(2.0)).h(lh).bg(hsla(ec.cursor)));
                }
                return d;
            }
            if inp.all_selected() {
                // Cmd+A: the whole text is selected (no caret); the next edit replaces it.
                return d.child(div().bg(hsla(ec.selection)).child(SharedString::from(inp.text())));
            }
            d = d.child(SharedString::from(inp.before()));
            if let Some(m) = marked {
                d = d.child(div().underline().child(SharedString::from(m.clone())));
            }
            if active {
                d = d.child(div().flex_none().w(px(2.0)).h(lh).bg(hsla(ec.cursor)));
            }
            let _ = cx;
            d.child(SharedString::from(inp.after()))
        };
        let label = self.search.count_label(sel);
        let label_color = if self.search.error.is_some() { hsla(th.ansi[9]) } else { hsla(ec.line_number) };
        let row = |cx: &mut Context<Self>| {
            div()
                .w_full()
                .h(row_h)
                .px(px(8.0))
                .gap(px(4.0))
                .flex()
                .flex_row()
                .items_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.focus_handle, cx);
                        cx.emit(PaneEvent::Focused);
                    }),
                )
        };
        let find_input = input(Field::Find, cx).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                window.focus(&this.focus_handle, cx);
                this.search.field = Some(Field::Find);
                cx.emit(PaneEvent::Focused);
                cx.notify();
            }),
        );
        let find_row = row(cx)
            .child(find_input)
            .child(div().flex_none().max_w(px(220.0)).overflow_hidden().whitespace_nowrap().px(px(4.0)).text_color(label_color).child(SharedString::from(label)))
            .child(btn("Aa", o.case, cx, |t, cx| t.toggle_opt(|o| o.case = !o.case, cx)))
            .child(btn("ab", o.word, cx, |t, cx| t.toggle_opt(|o| o.word = !o.word, cx)))
            .child(btn(".*", o.regex, cx, |t, cx| t.toggle_opt(|o| o.regex = !o.regex, cx)))
            .child(btn("↑", false, cx, |t, cx| t.find_step(false, cx)))
            .child(btn("↓", false, cx, |t, cx| t.find_step(true, cx)))
            .child(btn("×", false, cx, |t, cx| t.close_search(cx)));
        let mut bar = div()
            .absolute()
            .left_0()
            .bottom_0()
            .w_full()
            .h(self.bar_h())
            .flex()
            .flex_col()
            .bg(hsla(ec.current_line))
            .border_t_1()
            .border_color(hsla(ec.line_number))
            .text_color(fg)
            .child(find_row);
        if self.search.show_replace {
            let repl_input = input(Field::Replace, cx).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.focus_handle, cx);
                    this.search.field = Some(Field::Replace);
                    cx.emit(PaneEvent::Focused);
                    cx.notify();
                }),
            );
            bar = bar.child(
                row(cx)
                    .child(repl_input)
                    .child(btn("Replace", false, cx, |t, cx| t.do_replace(cx)))
                    .child(btn("Replace All", false, cx, |t, cx| t.do_replace_all(cx))),
            );
        }
        bar
    }
}

// ---------------------------------------------------------------------------
// IME
// ---------------------------------------------------------------------------

fn human_bytes(n: usize) -> String {
    if n >= 1 << 20 && n % (1 << 20) == 0 {
        format!("{} MB", n >> 20)
    } else if n >= 1 << 20 {
        format!("{:.1} MB", n as f64 / (1 << 20) as f64)
    } else {
        format!("{} KB", n.div_ceil(1024))
    }
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

impl EntityInputHandler for EditorPane {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let m = self.marked.as_ref()?;
        let u: Vec<u16> = m.encode_utf16().collect();
        let (a, b) = (range.start.min(u.len()), range.end.min(u.len()));
        *adjusted = Some(a..b);
        Some(String::from_utf16_lossy(&u[a..b.max(a)]))
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let range = if self.marked.is_some() { self.marked_sel.clone() } else { 0..0 };
        Some(UTF16Selection { range, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|m| 0..utf16_len(m))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    /// Committed text (typed characters, IME results) is inserted at the cursor.
    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        if self.preview {
            return;
        }
        self.marked = None;
        self.marked_sel = 0..0;
        if self.in_bar() {
            if !text.is_empty() {
                self.bar_insert(text, cx);
            } else {
                cx.notify();
            }
            return;
        }
        if !text.is_empty() {
            let t: String = text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')).collect();
            self.buf.insert_text(&t);
            self.edited(cx);
        } else {
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        new_text: &str,
        new_selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preview {
            return;
        }
        if new_text.is_empty() {
            self.marked = None;
            self.marked_sel = 0..0;
        } else {
            let len = utf16_len(new_text);
            self.marked_sel = new_selected.map(|r| r.start.min(len)..r.end.min(len)).unwrap_or(len..len);
            self.marked = Some(new_text.to_string());
        }
        cx.notify();
    }

    /// Put the IME candidate window next to the cursor (after the composed text so far).
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.in_bar() {
            let (f, mut cols) = (self.search.field?, 0usize);
            let before = match f {
                Field::Find => self.search.find.before(),
                Field::Replace => self.search.replace.before(),
            };
            cols += before.chars().map(crate::pane::terminal::char_cols).sum::<usize>();
            if let Some(m) = &self.marked {
                let mut n = 0;
                for c in m.chars() {
                    if n >= range.start {
                        break;
                    }
                    n += c.len_utf16();
                    cols += crate::pane::terminal::char_cols(c);
                }
            }
            let row = if f == Field::Replace { 1.0 } else { 0.0 };
            return Some(Bounds::new(
                point(
                    element_bounds.origin.x + px(16.0) + self.cw * cols as f32,
                    element_bounds.origin.y + self.view.height - self.bar_h() + self.bar_row_h() * row,
                ),
                size(self.cw, self.lh),
            ));
        }
        let rows = self.vrows();
        let (ri, col) = self.cursor_in_rows(&rows)?;
        let extra = self
            .marked
            .as_deref()
            .map(|m| {
                let mut n = 0;
                let mut cols = 0;
                for c in m.chars() {
                    if n >= range.start {
                        break;
                    }
                    n += c.len_utf16();
                    cols += crate::pane::terminal::char_cols(c);
                }
                cols
            })
            .unwrap_or(0);
        let x_off = if self.wrap() { 0 } else { self.left };
        let cx_cols = (col + extra) as f32 - x_off as f32;
        Some(Bounds::new(
            point(
                element_bounds.origin.x + self.text_x0() + self.cw * cx_cols,
                element_bounds.origin.y + self.banner_h() + self.lh * ri as f32,
            ),
            size(self.cw, self.lh),
        ))
    }

    fn character_index_for_point(&mut self, _: gpui_kit::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(0)
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

impl Render for EditorPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.clamp_scroll();
        self.sync_syntax();
        self.search.refresh(&self.buf);
        let cfg = config::get();
        let th = &cfg.theme;
        let (family, font_size, _) = cfg.editor.resolved_font(&cfg.font);
        let (cw, lh, tab, wrap) = (self.cw, self.lh, self.tab(), self.wrap());
        let x_off = if wrap { 0 } else { self.left };
        let text_cols = self.text_cols();
        let gutter_cols = self.gutter_cols();
        let focused = self.focus_handle.is_focused(window);

        let rows = self.vrows();
        let cur = self.cursor_in_rows(&rows);
        let (cur_line, _) = self.buf.line_col(self.buf.cursor());

        // Visible char window -> syntax categories and search matches.
        let (vis_a, vis_b) = match (rows.first(), rows.last()) {
            (Some(f), Some(l)) => (self.buf.line_start(f.line) + f.start, self.buf.line_start(l.line) + l.end),
            _ => (0, 0),
        };
        let hl = match &self.syntax {
            Some(sx) if vis_b > vis_a => {
                sx.highlights(&self.buf, self.buf.char_to_byte(vis_a)..self.buf.char_to_byte(vis_b))
            }
            _ => Highlights::empty(),
        };
        let search_matches = if self.search.open { self.search.visible(&self.buf, vis_a, vis_b) } else { Vec::new() };
        let sel = self.buf.sel_range();
        let lc = self.buf.line_count();
        let (fg, bg) = (hsla(th.foreground), th.background);
        let ec = th.editor;

        let row_els = rows.iter().enumerate().map(|(ri, r)| {
            let s = self.row_str(r);
            let ls = self.buf.line_start(r.line);
            let (a, row_end) = (ls + r.start, ls + r.end);

            // Selection highlight (a selected line break is shown as one extra cell).
            let nl_sel = r.last && r.line + 1 < lc && sel.start <= row_end && sel.end > row_end;
            let (lo, hi) = (sel.start.max(a), sel.end.min(row_end));
            let sel_cols = (lo < hi || nl_sel).then(|| {
                let c0 = col_of(&s, lo.min(row_end) - a, tab);
                let c1 = col_of(&s, hi.max(lo.min(row_end)) - a, tab) + usize::from(nl_sel);
                (c0, c1)
            });

            // Per-char syntax keys (0 = foreground) of this row.
            let keys: Vec<u8> = {
                let mut byte = self.buf.char_to_byte(a);
                s.chars()
                    .map(|c| {
                        let k = hl.key_at(byte);
                        byte += c.len_utf8();
                        k
                    })
                    .collect()
            };
            let segs = segments_keyed(&s, tab, x_off, x_off + text_cols + 2, |i| keys.get(i).copied().unwrap_or(0));
            // Search match rects on this row (columns), the current one apart.
            let mut match_cols: Vec<(usize, usize, bool)> = Vec::new();
            for m in search_matches.iter().filter(|m| m.end > a && m.start < row_end) {
                let (lo, hi) = (m.start.max(a), m.end.min(row_end));
                let c0 = col_of(&s, lo - a, tab);
                let c1 = col_of(&s, hi - a, tab).max(c0 + usize::from(hi == lo));
                match_cols.push((c0, c1, *m == sel));
            }
            let mut text = div()
                .absolute()
                .left(self.text_x0())
                .top_0()
                .right_0()
                .h_full()
                .overflow_hidden();
            let match_rect = |c0: usize, c1: usize, color: u32| {
                let (c0, c1) = (c0.max(x_off), c1.max(x_off));
                div().absolute().left(cw * (c0 - x_off) as f32).top_0().w(cw * (c1 - c0) as f32).h(lh).bg(hsla(color))
            };
            for (c0, c1, _) in match_cols.iter().filter(|m| !m.2) {
                text = text.child(match_rect(*c0, *c1, ec.search_match));
            }
            if let Some((c0, c1)) = sel_cols {
                let (c0, c1) = (c0.max(x_off), c1.max(x_off));
                text = text.child(
                    div()
                        .absolute()
                        .left(cw * (c0 - x_off) as f32)
                        .top_0()
                        .w(cw * (c1 - c0) as f32)
                        .h(lh)
                        .bg(hsla(ec.selection)),
                );
            }
            for (c0, c1, _) in match_cols.iter().filter(|m| m.2) {
                text = text.child(match_rect(*c0, *c1, ec.search_current));
            }
            for sg in segs {
                let color = match sg.key {
                    0 => None,
                    k => ec.syntax.get(CATS[k as usize - 1]),
                };
                text = text.child(
                    div()
                        .absolute()
                        .left(cw * (sg.col as f32 - x_off as f32))
                        .top_0()
                        .w(cw * sg.cols as f32)
                        .h(lh)
                        .when_some(color, |d, c| d.text_color(hsla(c)))
                        .child(SharedString::from(sg.text)),
                );
            }
            if let Some((ci, col)) = cur.filter(|(ci, _)| *ci == ri) {
                let x = cw * (col as f32 - x_off as f32);
                if let Some(m) = &self.marked {
                    let mut el = div()
                        .absolute()
                        .left(x)
                        .top_0()
                        .h(lh)
                        .flex()
                        .flex_row()
                        .bg(hsla(bg))
                        .text_color(fg)
                        .underline();
                    for c in m.chars() {
                        el = el.child(
                            div()
                                .w(cw * crate::pane::terminal::char_cols(c) as f32)
                                .flex_none()
                                .h(lh)
                                .child(SharedString::from(c.to_string())),
                        );
                    }
                    text = text.child(el);
                } else if focused {
                    let _ = ci;
                    text = text.child(div().absolute().left(x).top_0().w(px(2.0)).h(lh).bg(hsla(ec.cursor)));
                }
            }

            let current = r.line == cur_line;
            div()
                .relative()
                .flex_none()
                .w_full()
                .h(lh)
                .line_height(lh)
                .whitespace_nowrap()
                .when(current, |d| d.bg(hsla(ec.current_line)))
                .when(gutter_cols > 0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .w(cw * gutter_cols as f32)
                            .h(lh)
                            .flex()
                            .flex_row()
                            .justify_end()
                            .pr(cw)
                            .text_color(if current { fg } else { hsla(ec.line_number) })
                            .when(r.first, |d| d.child(SharedString::from((r.line + 1).to_string()))),
                    )
                })
                .child(text)
        });

        let (entity_c, entity_in, focus_in) = (cx.entity(), cx.entity(), self.focus_handle.clone());
        let mut root = div()
            .id("editor")
            .relative()
            .size_full()
            .overflow_hidden()
            .key_context("Editor")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &EditCopy, _, cx| {
                if this.preview || (this.split_active() && this.preview_runs.borrow().sel.is_some()) {
                    let t = this.preview_runs.borrow().selected_text();
                    if let Some(t) = t {
                        cx.write_to_clipboard(ClipboardItem::new_string(t));
                    }
                    return;
                }
                this.copy(cx)
            }))
            .on_action(cx.listener(|this, _: &EditCut, _, cx| {
                if this.in_bar() || this.preview {
                    return;
                }
                this.copy(cx);
                this.buf.delete_selection();
                this.edited(cx);
            }))
            .on_action(cx.listener(|this, _: &EditPaste, _, cx| {
                if this.preview {
                    return;
                }
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    if this.in_bar() {
                        this.bar_insert(&t, cx);
                        return;
                    }
                    this.buf.insert_text(&t);
                    this.edited(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &EditSelectAll, _, cx| {
                if this.preview {
                    this.preview_runs.borrow_mut().select_all();
                    cx.notify();
                    return;
                }
                if let Some(f) = this.search.field.filter(|_| this.search.open) {
                    this.field_input(f).select_all();
                    cx.notify();
                    return;
                }
                this.buf.select_all();
                this.changed(cx);
            }))
            .on_action(cx.listener(|this, _: &EditUndo, _, cx| {
                if !this.in_bar() && !this.preview && this.buf.undo() {
                    this.edited(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &EditRedo, _, cx| {
                if !this.in_bar() && !this.preview && this.buf.redo() {
                    this.edited(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Find, _, cx| if !this.preview { this.open_search(false, cx) }))
            .on_action(cx.listener(|this, _: &FindReplace, _, cx| if !this.preview { this.open_search(true, cx) }))
            .on_action(cx.listener(|this, _: &FindNext, _, cx| this.find_step(true, cx)))
            .on_action(cx.listener(|this, _: &FindPrev, _, cx| this.find_step(false, cx)))
            .on_action(cx.listener(|this, _: &ToggleCase, _, cx| this.toggle_opt(|o| o.case = !o.case, cx)))
            .on_action(cx.listener(|this, _: &ToggleRegex, _, cx| this.toggle_opt(|o| o.regex = !o.regex, cx)))
            .on_action(cx.listener(|this, _: &ToggleWord, _, cx| this.toggle_opt(|o| o.word = !o.word, cx)))
            .on_action(cx.listener(|this, _: &ReplaceAll, _, cx| if !this.preview { this.do_replace_all(cx) }))
            .on_action(cx.listener(|this, _: &TogglePreview, _, cx| this.toggle_preview(cx)))
            .on_action(cx.listener(|this, _: &ToggleSplit, _, cx| this.toggle_split(cx)))
            .on_action(cx.listener(|this, _: &Save, _, cx| this.do_save(cx)))
            .on_action(cx.listener(|this, _: &EditTab, _, cx| {
                if this.preview {
                    return;
                }
                if this.in_bar() {
                    this.switch_bar_field(cx);
                    return;
                }
                let c = &config::get().editor;
                if this.buf.selection_spans_lines() {
                    this.buf.indent_lines(c.tab_width, c.insert_spaces);
                } else {
                    this.buf.insert_tab(c.tab_width, c.insert_spaces);
                }
                this.edited(cx);
            }))
            // Shift+Tab: outdent the selected lines (the cursor line without a selection).
            .on_action(cx.listener(|this, _: &EditBackTab, _, cx| {
                if this.preview {
                    return;
                }
                if this.in_bar() {
                    this.switch_bar_field(cx);
                    return;
                }
                if this.buf.outdent_lines(config::get().editor.tab_width) {
                    this.edited(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleComment, _, cx| {
                if this.in_bar() || this.preview {
                    return;
                }
                match this.path.as_deref().and_then(Lang::from_path).and_then(Lang::comment_style) {
                    Some(style) => {
                        if this.buf.toggle_comment_lines(&style) {
                            this.edited(cx);
                        }
                    }
                    None => cx.emit(PaneEvent::Notice("Toggle comment: not supported for this file type".into())),
                }
            }))
            .on_action(cx.listener(|_, _: &SaveAs, _, cx| cx.emit(PaneEvent::NeedSavePath)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_wheel))
            .bg(bg_alpha(bg))
            .text_color(fg)
            .font_family(family)
            .text_size(px(font_size))
            .flex()
            .flex_col()
            .child(
                // Invisible overlay: reports the pane's pixel size, registers the IME handler.
                canvas(
                    move |bounds, _, cx| {
                        entity_c.update(cx, |pane, cx| {
                            pane.origin = bounds.origin;
                            if pane.view != bounds.size {
                                pane.view = bounds.size;
                                pane.reveal_cursor();
                                cx.notify();
                            }
                        });
                    },
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus_in, ElementInputHandler::new(bounds, entity_in), cx);
                    },
                )
                .absolute()
                .size_full(),
            );
        root.text_style().font_fallbacks = Some(FontFallbacks::from_fonts(cfg.font.fallback.clone()));
        let bar = self.search.open.then(|| self.render_bar(&sel, cx));
        let banner = self.render_banner(cx);
        let (vt, ht) = self.tracks();
        let bars = [(Axis::V, vt), (Axis::H, ht)].into_iter().filter(|(a, _)| *a == Axis::V || !wrap).filter_map(|(a, t)| {
            let (off, len) = self.thumb_of(a)?;
            let alpha = if self.sb_drag.map(|d| d.0) == Some(a) { 0.5 } else { 0.28 };
            let mut c = fg;
            c.a = alpha;
            let (x, y, w, h) = t;
            let (tx, ty, tw, th) = if a == Axis::V { (1.0, off, SB_W - 2.0, len) } else { (off, 1.0, len, SB_W - 2.0) };
            Some(
                div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).child(
                    div().absolute().left(px(tx)).top(px(ty)).w(px(tw)).h(px(th)).rounded(px(3.0)).bg(c),
                ),
            )
        });
        // The Preview / Edit button (Markdown files only), top right.
        let (th_bg, th_fg) = { let t = &config::get().theme; (t.background, t.foreground) };
        let button = self.is_markdown().then(|| {
            let toggle = cx.entity();
            let on = self.preview;
            div()
                .id("md-preview-toggle")
                .absolute()
                .top(px((TOOLBAR_H - 22.0) / 2.0))
                .left(px(8.0))
                .px(px(8.0))
                .h(px(22.0))
                .flex()
                .items_center()
                .rounded(px(5.0))
                .text_size(px(11.0))
                .text_color(fg)
                .bg(hsla(crate::settings::config::mix_rgb(th_bg, th_fg, if on { 0.2 } else { 0.1 })))
                .when(!on, |d| d.opacity(0.85))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    toggle.update(cx, |p, cx| p.toggle_preview(cx));
                })
                .child(if on { "Edit" } else { "Preview" })
        });
        // The Split button (next to Preview / Edit): side-by-side editor + live preview.
        let split_button = self.is_markdown().then(|| {
            let toggle = cx.entity();
            let on = self.split;
            div()
                .id("md-split-toggle")
                .absolute()
                .top(px((TOOLBAR_H - 22.0) / 2.0))
                .left(px(SPLIT_BTN_X))
                .px(px(8.0))
                .h(px(22.0))
                .flex()
                .items_center()
                .rounded(px(5.0))
                .text_size(px(11.0))
                .text_color(fg)
                .bg(hsla(crate::settings::config::mix_rgb(th_bg, th_fg, if on { 0.2 } else { 0.1 })))
                .when(!on, |d| d.opacity(0.85))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    toggle.update(cx, |p, cx| p.toggle_split(cx));
                })
                .child("Split")
        });
        let too_narrow = self.split && !self.preview && !self.split_active();
        // The toolbar strip: the file name (left, after the Preview button for Markdown) and, over it, the
        // buttons; the text never enters it.
        let name_x = if self.is_markdown() { SPLIT_BTN_X + 52.0 } else { 12.0 };
        let max_chars = (((f32::from(self.view.width) - name_x - 12.0) / 6.6).floor().max(8.0)) as usize;
        let shown = middle_ellipsis(&self.title(), max_chars);
        let full: SharedString = self.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "Untitled".into()).into();
        let dirty = self.active_dirty();
        let mut name_fg = fg;
        name_fg.a = 0.85;
        let name_el = div()
            .id("editor-file-name")
            .absolute()
            .top_0()
            .left(px(name_x))
            .h(px(TOOLBAR_H))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.))
            .text_size(px(11.))
            .text_color(name_fg)
            .whitespace_nowrap()
            .when(dirty, |d| d.child(div().text_color(hsla(th.attention)).child("●")))
            .child(shown)
            .when(too_narrow, |d| d.child(div().opacity(0.6).child("· pane too narrow for split")))
            .tooltip(move |_, cx| cx.new(|_| PathTip(full.clone())).into());
        // With several file tabs, the tab strip takes the place of the file name.
        let tabs = (self.docs.len() > 1).then(|| self.render_file_tabs(name_x, cx));
        let root = root.child(div().flex_none().w_full().h(px(TOOLBAR_H))).when(tabs.is_none(), |r| r.child(name_el)).children(tabs).children(banner);
        if self.preview {
            let p = self.render_preview(false, cx);
            root.child(p).children(button).children(split_button)
        } else {
            let mut root = root.children(row_els).children(bar).children(bars);
            if self.split_active() {
                let p = self.render_preview(true, cx);
                self.sync_preview_scroll();
                root = root.child(p);
            }
            root.children(button).children(split_button)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn middle_ellipsis_keeps_head_and_extension() {
        assert_eq!(middle_ellipsis("main.rs", 20), "main.rs");
        let s = middle_ellipsis("a_really_long_file_name_for_testing.rs", 16);
        assert!(s.chars().count() <= 16, "{s}");
        assert!(s.ends_with(".rs") && s.starts_with("a_re") && s.contains('…'), "{s}");
        assert_eq!(middle_ellipsis("日本語のとても長いファイル名.md", 10).chars().count(), 10);
    }

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mt-editor-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn fresh_buffers_share_revision_so_preview_cache_must_be_dropped_on_replace() {
        // Cause of #109: the preview cache is keyed on `revision()`, which is 0 for every freshly loaded
        // buffer, so a swapped-in file hit the old file's cached blocks. opening a file resets the cache (`reset_preview`).
        let a = Buffer::from_text("# A");
        let b = Buffer::from_text("# B");
        assert_eq!(a.revision(), b.revision());
    }

    #[test]
    fn scroll_limits() {
        // 100 lines, 20 rows: the last line may reach the bottom edge, not beyond.
        assert_eq!(max_top(100, 20, false), 80);
        assert_eq!(max_top(10, 20, false), 0);
        assert_eq!(max_top(100, 20, true), 99);
        // widest line 150 cols + margin, 80 visible
        assert_eq!(max_left(150, 80), 72);
        assert_eq!(max_left(30, 80), 0);
    }

    #[test]
    fn thumb_geometry_and_inverse() {
        assert_eq!(thumb(0, 20, 0, 400.0, 24.0), None);
        let (off, len) = thumb(80, 20, 0, 400.0, 24.0).unwrap();
        assert_eq!((off, len), (0.0, 80.0));
        let (off, len) = thumb(80, 20, 80, 400.0, 24.0).unwrap();
        assert!((off + len - 400.0).abs() < 1e-3);
        // very long document: the thumb keeps a minimum length
        assert_eq!(thumb(1_000_000, 20, 5, 400.0, 24.0).unwrap().1, 24.0);
        // out-of-range positions are clamped
        assert_eq!(thumb(80, 20, 500, 400.0, 24.0), thumb(80, 20, 80, 400.0, 24.0));
        for pos in [0, 1, 37, 80] {
            let (off, len) = thumb(80, 20, pos, 400.0, 24.0).unwrap();
            assert_eq!(pos_from_thumb(80, 400.0, len, off), pos);
        }
        assert_eq!(pos_from_thumb(80, 400.0, 80.0, -50.0), 0);
        assert_eq!(pos_from_thumb(80, 400.0, 80.0, 9999.0), 80);
        assert_eq!(pos_from_thumb(80, 20.0, 20.0, 5.0), 0);
    }

    #[test]
    fn load_missing_is_empty_new_buffer_and_none_is_untitled() {
        let d = tmpdir("missing");
        let b = load(Some(&d.join("new.txt"))).unwrap();
        assert_eq!((b.line_count(), b.is_dirty()), (1, false));
        assert!(load(None).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn load_rejects_directories_and_invalid_utf8() {
        let d = tmpdir("reject");
        let e = load(Some(&d)).err().unwrap();
        assert!(e.contains("is a directory"), "{e}");
        let f = d.join("bin");
        std::fs::write(&f, [b'o', b'k', 0xff]).unwrap();
        let e = load(Some(&f)).err().unwrap();
        assert!(e.contains("UTF-8") && e.contains("bin"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn save_roundtrip_keeps_crlf_and_clears_dirty() {
        let d = tmpdir("save");
        let f = d.join("a.txt");
        std::fs::write(&f, "one\r\ntwo\r\n").unwrap();
        let mut b = load(Some(&f)).unwrap();
        assert!(!b.is_dirty());
        b.move_doc_end(false);
        b.insert_text("three");
        assert!(b.is_dirty());
        write_buffer(&f, &mut b).unwrap();
        assert!(!b.is_dirty());
        assert_eq!(std::fs::read(&f).unwrap(), b"one\r\ntwo\r\nthree");
        // saving into a missing directory fails and keeps the buffer dirty
        b.insert_text("!");
        let e = write_buffer(&d.join("nope/x.txt"), &mut b).err().unwrap();
        assert!(e.contains("nope"), "{e}");
        assert!(b.is_dirty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn external_change_flow_own_save_clean_reload_and_conflict() {
        let d = tmpdir("external");
        let f = d.join("a.txt");
        std::fs::write(&f, "one\ntwo\n").unwrap();
        let mut b = load(Some(&f)).unwrap();
        // our own save never counts as an external change
        b.move_doc_end(false);
        b.insert_text("three\n");
        let mut rec = write_buffer(&f, &mut b).unwrap();
        assert_eq!(rec.check(&f).0, Change::Unchanged);
        // somebody else edits: a clean buffer reloads ...
        std::fs::write(&f, "one\ntwo\nthree\nfour (external)\n").unwrap();
        let (c, now) = rec.check(&f);
        assert_eq!((c, diskwatch::decide(c, b.is_dirty())), (Change::Modified, Action::Reload));
        b.reload_from(load(Some(&f)).unwrap());
        rec = now;
        assert_eq!(b.line_count(), 5);
        assert!(!b.is_dirty());
        // ... while unsaved edits make it a conflict
        b.insert_text("mine ");
        std::fs::write(&f, "replaced entirely\n").unwrap();
        let (c, _) = rec.check(&f);
        assert_eq!(diskwatch::decide(c, b.is_dirty()), Action::Warn(Change::Modified));
        // the record was not adopted, so a save is still recognised as overwriting
        assert_eq!(rec.check(&f).0, Change::Modified);
        // "keep my changes": adopt the disk state, then saving is unremarkable
        rec = DiskRecord::current(&f);
        assert_eq!(rec.check(&f).0, Change::Unchanged);
        rec = write_buffer(&f, &mut b).unwrap();
        assert_eq!(rec.check(&f).0, Change::Unchanged);
        assert!(std::fs::read_to_string(&f).unwrap().contains("mine "));
        // deleted while open: warned once, saving recreates it
        std::fs::remove_file(&f).unwrap();
        let (c, gone) = rec.check(&f);
        assert_eq!(diskwatch::decide(c, false), Action::Warn(Change::Deleted));
        assert_eq!(gone.check(&f).0, Change::Unchanged);
        rec = write_buffer(&f, &mut b).unwrap();
        assert!(f.exists());
        assert_eq!(rec.check(&f).0, Change::Unchanged);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn save_as_new_path_updates_language_and_watch_target() {
        let d = tmpdir("saveas");
        let (a, b_path) = (d.join("a.txt"), d.join("b.rs"));
        std::fs::write(&a, "fn main() {}\n").unwrap();
        let mut b = load(Some(&a)).unwrap();
        assert_eq!(Lang::from_path(&a), None);
        let rec = write_buffer(&b_path, &mut b).unwrap();
        // language follows the new extension; the new file is what is watched
        assert!(Lang::from_path(&b_path).is_some());
        assert_eq!(rec.check(&b_path).0, Change::Unchanged);
        std::fs::write(&a, "changed elsewhere\n").unwrap();
        assert_eq!(rec.check(&b_path).0, Change::Unchanged, "the old path is no longer watched");
        let _ = std::fs::remove_dir_all(&d);
    }
}
