//! Draws the blocks of `markdown_preview` as gpui elements for the editor pane's preview. Colours come from the
//! theme (`foreground`, `background`, `editor.syntax`), so dark and light themes both read well.

use gpui_kit::{img, div, prelude::*, px, AnyElement, FontStyle, FontWeight, HighlightStyle, Hsla, Pixels, Point, SharedString, StrikethroughStyle, StyledText, TextLayout, UnderlineStyle};

use crate::settings::config::Config;
use crate::editing::markdown_preview::{highlight_code, is_mermaid, mermaid_key, Align, Block, Item, Span};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use crate::editing::syntax::{Cat, CATS};
use crate::pane::terminal::hsla;

/// Linear blend of two 0xRRGGBB colours (`t` = weight of `b`).
fn blend(a: u32, b: u32, t: f32) -> u32 {
    let ch = |sh: u32| {
        let (x, y) = (((a >> sh) & 0xff) as f32, ((b >> sh) & 0xff) as f32);
        (x + (y - x) * t).round() as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Everything the drawing needs, taken from the config once per frame.
pub struct Style {
    fg: u32,
    muted: u32,
    link: u32,
    rule: u32,
    code_bg: u32,
    quote_bar: u32,
    syntax: Vec<Option<u32>>,
    mono: String,
    size: f32,
    /// Looks a Mermaid diagram up by its source key (the pane starts the rendering and caches it).
    pub diagram: Rc<dyn Fn(u64, &str) -> Diagram>,
    sel_bg: u32,
    /// Text runs of this frame (filled while building) and the selection over them (owned by the pane).
    pub runs: Rc<RefCell<Runs>>,
}

/// A place in the document: (run index, byte offset in that run's text).
pub type Pos = (usize, usize);

/// One piece of selectable text: an inline paragraph / heading / table cell, or one line of a code block.
pub struct Run {
    text: String,
    /// A blank code line is drawn as one space; it copies as nothing.
    blank: bool,
    layout: TextLayout,
}

/// The selectable runs in document order, rebuilt on every render, and the selection (anchor, head) over them.
#[derive(Default)]
pub struct Runs {
    list: Vec<Run>,
    pub sel: Option<(Pos, Pos)>,
}

fn ordered((a, b): (Pos, Pos)) -> (Pos, Pos) {
    if a <= b { (a, b) } else { (b, a) }
}

/// The part of run `i` (of `len` bytes) the selection covers.
fn sel_in_run(sel: Option<(Pos, Pos)>, i: usize, len: usize) -> Option<Range<usize>> {
    let (s, e) = ordered(sel?);
    if i < s.0 || i > e.0 {
        return None;
    }
    let from = if i == s.0 { s.1 } else { 0 };
    let to = if i == e.0 { e.1 } else { len };
    let (from, to) = (from.min(len), to.min(len));
    (from < to).then_some(from..to)
}

/// `marks` (sorted, not overlapping) with the selection colour painted over `sel`.
fn with_selection(marks: Vec<(Range<usize>, HighlightStyle)>, sel: Range<usize>, bg: Hsla) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut out = Vec::new();
    let mut at = sel.start;
    let paint = |h: HighlightStyle| HighlightStyle { background_color: Some(bg), ..h };
    for (r, h) in marks {
        if r.end <= sel.start || r.start >= sel.end {
            out.push((r, h));
            continue;
        }
        if r.start < sel.start {
            out.push((r.start..sel.start, h));
        }
        let (a, b) = (r.start.max(sel.start), r.end.min(sel.end));
        if a > at {
            out.push((at..a, paint(HighlightStyle::default())));
        }
        out.push((a..b, paint(h)));
        at = b;
        if r.end > sel.end {
            out.push((sel.end..r.end, h));
        }
    }
    if at < sel.end {
        out.push((at..sel.end, paint(HighlightStyle::default())));
    }
    out.sort_by_key(|(r, _)| r.start);
    out
}

/// Text of the selection over `runs` (`(text, blank)`), one line per run.
fn extract(runs: &[(&str, bool)], sel: (Pos, Pos)) -> String {
    let (s, e) = ordered(sel);
    let mut lines = Vec::new();
    for (i, (t, blank)) in runs.iter().enumerate().take(e.0 + 1).skip(s.0) {
        let from = if i == s.0 { s.1 } else { 0 };
        let to = if i == e.0 { e.1 } else { t.len() };
        let piece = if *blank { "" } else { t.get(from.min(t.len())..to.min(t.len())).unwrap_or("") };
        lines.push(piece);
    }
    lines.join("\n")
}

impl Runs {
    /// The selected text, if anything is selected.
    pub fn selected_text(&self) -> Option<String> {
        let sel = self.sel.filter(|(a, b)| a != b)?;
        let runs: Vec<(&str, bool)> = self.list.iter().map(|r| (r.text.as_str(), r.blank)).collect();
        Some(extract(&runs, sel)).filter(|t| !t.is_empty())
    }

    /// Selects everything.
    pub fn select_all(&mut self) {
        self.sel = self.list.last().map(|l| ((0, 0), (self.list.len() - 1, l.text.len())));
    }

    /// The position under a window point: the run it is in, or else the nearest run vertically. `None` while no
    /// run has been painted yet.
    pub fn hit(&self, at: Point<Pixels>) -> Option<Pos> {
        let mut best: Option<(f32, usize)> = None;
        for (i, r) in self.list.iter().enumerate() {
            let Some(b) = painted_bounds(&r.layout) else { continue };
            let dy = if at.y < b.top() { f32::from(b.top() - at.y) } else if at.y > b.bottom() { f32::from(at.y - b.bottom()) } else { 0.0 };
            let dx = if at.x < b.left() { f32::from(b.left() - at.x) } else if at.x > b.right() { f32::from(at.x - b.right()) } else { 0.0 };
            // Vertical distance first; among runs on the same row (table cells) the horizontally nearest.
            let d = dy * 10_000.0 + dx;
            if best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, i));
            }
        }
        let (_, i) = best?;
        let r = &self.list[i];
        let p = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| r.layout.index_for_position(at))).ok()?;
        Some((i, p.unwrap_or_else(|e| e).min(r.text.len())))
    }

    /// The word (or the whole run) around `p`, as a selection.
    pub fn unit_at(&self, p: Pos, whole_run: bool) -> Option<(Pos, Pos)> {
        let t = &self.list.get(p.0)?.text;
        if whole_run {
            return Some(((p.0, 0), (p.0, t.len())));
        }
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let at = p.1.min(t.len());
        let start = t[..at].char_indices().rev().take_while(|(_, c)| word(*c)).last().map_or(at, |(i, _)| i);
        let end = t[at..].char_indices().find(|(_, c)| !word(*c)).map_or(t.len(), |(i, _)| at + i);
        Some(((p.0, start), (p.0, end)))
    }
}

/// Bounds of a layout, but only once it has been laid out and painted (the accessors panic before that).
fn painted_bounds(l: &TextLayout) -> Option<gpui_kit::Bounds<Pixels>> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| l.bounds())).ok().filter(|b| b.size.height > px(0.0))
}

/// Registers `text` as the next run and returns the element with the selection painted over its part of it.
fn selectable(text: String, blank: bool, marks: Vec<(Range<usize>, HighlightStyle)>, st: &Style) -> StyledText {
    let mut runs = st.runs.borrow_mut();
    let marks = match sel_in_run(runs.sel, runs.list.len(), text.len()) {
        Some(r) => with_selection(marks, r, hsla(st.sel_bg)),
        None => marks,
    };
    let el = StyledText::new(SharedString::from(text.clone())).with_highlights(marks);
    runs.list.push(Run { text, blank, layout: el.layout().clone() });
    el
}

/// State of one Mermaid diagram.
#[derive(Clone)]
pub enum Diagram {
    Pending,
    Ready(std::sync::Arc<gpui_kit::Image>),
    Failed(String),
}

impl Style {
    pub fn from_config(cfg: &Config, diagram: Rc<dyn Fn(u64, &str) -> Diagram>, runs: Rc<RefCell<Runs>>) -> Style {
        let th = &cfg.theme;
        let (family, size, _) = cfg.editor.resolved_font(&cfg.font);
        let towards = if (0.299 * ((th.background >> 16) & 0xff) as f32 + 0.587 * ((th.background >> 8) & 0xff) as f32 + 0.114 * (th.background & 0xff) as f32) / 255.0 < 0.5 { 0xffffff } else { 0x000000 };
        Style {
            fg: th.foreground,
            muted: blend(th.foreground, th.background, 0.45),
            link: th.editor.syntax.get(Cat::Link).unwrap_or(th.foreground),
            rule: blend(th.background, towards, 0.22),
            code_bg: blend(th.background, towards, 0.07),
            quote_bar: blend(th.background, towards, 0.3),
            syntax: CATS.iter().map(|c| th.editor.syntax.get(*c)).collect(),
            mono: family.to_string(),
            size: size.max(11.0),
            diagram,
            sel_bg: th.editor.selection,
            runs,
        }
    }
}

/// Prose font: a proportional face (the editor's own font is monospaced); the configured fallbacks still apply.
const PROSE_FONT: &str = "Helvetica Neue";

fn inline(spans: &[Span], st: &Style) -> StyledText {
    let mut text = String::new();
    let mut marks: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    for s in spans {
        let start = text.len();
        text.push_str(&s.text);
        let mut h = HighlightStyle::default();
        let mut any = false;
        if s.bold {
            h.font_weight = Some(FontWeight::BOLD);
            any = true;
        }
        if s.italic {
            h.font_style = Some(FontStyle::Italic);
            any = true;
        }
        if s.strike {
            h.strikethrough = Some(StrikethroughStyle { thickness: px(1.0), color: None });
            any = true;
        }
        if s.code {
            h.background_color = Some(hsla(st.code_bg));
            any = true;
        }
        if s.link.is_some() {
            h.color = Some(hsla(st.link));
            h.underline = Some(UnderlineStyle { thickness: px(1.0), color: None, wavy: false });
            any = true;
        }
        if any && !s.text.is_empty() {
            marks.push((start..text.len(), h));
        }
    }
    selectable(text, false, marks, st)
}

fn heading_scale(level: u8) -> f32 {
    match level {
        1 => 2.0,
        2 => 1.6,
        3 => 1.3,
        4 => 1.15,
        5 => 1.0,
        _ => 0.9,
    }
}

/// A ```mermaid fence: the diagram once rendered; the source as a code block while pending (quietly) or on failure
/// (with the reason in small muted text).
fn mermaid_block(lang: &Option<String>, text: &str, st: &Style) -> AnyElement {
    match (st.diagram)(mermaid_key(text), text) {
        Diagram::Ready(image) => div().w_full().mb(px(12.0)).flex().justify_center().child(img(image).max_w_full()).into_any_element(),
        Diagram::Pending => code_block(lang, text, st),
        Diagram::Failed(why) => div()
            .w_full()
            .child(code_block(&None, text, st))
            .child(div().w_full().mt(px(-8.0)).mb(px(12.0)).text_size(px(st.size * 0.85)).text_color(hsla(st.muted)).child(format!("Mermaid: {why}")))
            .into_any_element(),
    }
}

fn code_block(lang: &Option<String>, text: &str, st: &Style) -> AnyElement {
    let lines: Vec<Vec<(String, u8)>> = highlight_code(text, lang.as_deref())
        .unwrap_or_else(|| text.split('\n').map(|l| vec![(l.to_string(), 0u8)]).collect());
    let rows = lines.into_iter().map(|runs| {
        let mut s = String::new();
        let mut marks = Vec::new();
        for (t, k) in &runs {
            let a = s.len();
            s.push_str(t);
            if *k != 0 {
                if let Some(Some(c)) = st.syntax.get(*k as usize - 1) {
                    marks.push((a..s.len(), HighlightStyle { color: Some(hsla(*c)), ..Default::default() }));
                }
            }
        }
        let blank = s.is_empty();
        if blank {
            s.push(' ');
        }
        div().whitespace_nowrap().child(selectable(s, blank, marks, st))
    });
    div()
        .w_full()
        .mb(px(12.0))
        .p(px(10.0))
        .rounded(px(6.0))
        .bg(hsla(st.code_bg))
        .overflow_hidden()
        .font_family(st.mono.clone())
        .text_size(px(st.size))
        .flex()
        .flex_col()
        .children(rows)
        .into_any_element()
}

fn table(align: &[Align], head: &[Vec<Span>], rows: &[Vec<Vec<Span>>], st: &Style) -> AnyElement {
    let cell = |spans: &Vec<Span>, i: usize, bold: bool| {
        let mut d = div().flex_1().min_w(px(0.0)).px(px(8.0)).py(px(4.0));
        d = match align.get(i) {
            Some(Align::Center) => d.text_center(),
            Some(Align::Right) => d.text_right(),
            _ => d,
        };
        if bold {
            d = d.font_weight(FontWeight::BOLD);
        }
        d.child(inline(spans, st))
    };
    let head_row = div()
        .w_full()
        .flex()
        .flex_row()
        .border_b_1()
        .border_color(hsla(st.rule))
        .children(head.iter().enumerate().map(|(i, c)| cell(c, i, true)));
    let body = rows.iter().map(|r| {
        div().w_full().flex().flex_row().border_b_1().border_color(hsla(blend(st.rule, 0x808080, 0.0))).children(r.iter().enumerate().map(|(i, c)| cell(c, i, false)))
    });
    div().w_full().mb(px(12.0)).border_1().border_color(hsla(st.rule)).rounded(px(4.0)).overflow_hidden().child(head_row).children(body).into_any_element()
}

fn list(start: Option<u64>, items: &[Item], st: &Style) -> AnyElement {
    let rows = items.iter().enumerate().map(|(n, it)| {
        let marker = match (it.checked, start) {
            (Some(true), _) => "☑".to_string(),
            (Some(false), _) => "☐".to_string(),
            (None, Some(s)) => format!("{}.", s + n as u64),
            (None, None) => "•".to_string(),
        };
        div()
            .w_full()
            .flex()
            .flex_row()
            .gap(px(6.0))
            .child(div().flex_none().w(px(st.size * 1.8)).text_right().text_color(hsla(st.muted)).child(marker))
            .child(div().flex_1().min_w(px(0.0)).flex().flex_col().children(it.blocks.iter().map(|b| block(b, st, true))))
    });
    div().w_full().mb(px(8.0)).flex().flex_col().gap(px(2.0)).children(rows).into_any_element()
}

/// `tight`: inside a list item (no extra space under a paragraph).
fn block(b: &Block, st: &Style, tight: bool) -> AnyElement {
    match b {
        Block::Heading { level, spans } => {
            let d = div().w_full().mt(px(8.0)).mb(px(8.0)).font_weight(FontWeight::BOLD).text_size(px(st.size * heading_scale(*level))).child(inline(spans, st));
            if *level <= 2 {
                d.pb(px(4.0)).border_b_1().border_color(hsla(st.rule)).into_any_element()
            } else {
                d.into_any_element()
            }
        }
        Block::Paragraph(spans) => div().w_full().when(!tight, |d| d.mb(px(10.0))).child(inline(spans, st)).into_any_element(),
        Block::Code { lang, text } if is_mermaid(lang) => mermaid_block(lang, text, st),
        Block::Code { lang, text } => code_block(lang, text, st),
        Block::Quote(blocks) => div()
            .w_full()
            .mb(px(10.0))
            .pl(px(12.0))
            .border_l(px(3.0))
            .border_color(hsla(st.quote_bar))
            .text_color(hsla(st.muted))
            .children(blocks.iter().map(|b| block(b, st, false)))
            .into_any_element(),
        Block::List { start, items } => list(*start, items, st),
        Block::Table { align, head, rows } => table(align, head, rows, st),
        Block::Rule => div().w_full().my(px(12.0)).h(px(1.0)).bg(hsla(st.rule)).into_any_element(),
    }
}

/// The whole document as a column; the caller wraps it in a scroll container.
pub fn render(blocks: &[Block], st: &Style) -> AnyElement {
    st.runs.borrow_mut().list.clear();
    let col: Hsla = hsla(st.fg);
    div()
        .w_full()
        .flex()
        .flex_col()
        .font_family(PROSE_FONT)
        .text_size(px(st.size * 1.05))
        .line_height(px(st.size * 1.05 * 1.55))
        .text_color(col)
        .children(blocks.iter().map(|b| block(b, st, false)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_joins_runs_and_trims_the_ends() {
        let runs = [("hello world", false), ("", true), ("second", false)];
        assert_eq!(extract(&runs, ((0, 6), (0, 11))), "world");
        assert_eq!(extract(&runs, ((0, 6), (2, 3))), "world\n\nsec");
        // Dragged backwards.
        assert_eq!(extract(&runs, ((2, 3), (0, 6))), "world\n\nsec");
    }

    #[test]
    fn selection_covers_the_right_part_of_each_run() {
        let sel = Some(((1, 2), (3, 4)));
        assert_eq!(sel_in_run(sel, 0, 10), None);
        assert_eq!(sel_in_run(sel, 1, 10), Some(2..10));
        assert_eq!(sel_in_run(sel, 2, 5), Some(0..5));
        assert_eq!(sel_in_run(sel, 3, 10), Some(0..4));
        assert_eq!(sel_in_run(sel, 4, 10), None);
        assert_eq!(sel_in_run(Some(((1, 3), (1, 3))), 1, 10), None);
    }

    #[test]
    fn selection_colour_splits_existing_marks() {
        let bg = Hsla::default();
        let bold = HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() };
        let out = with_selection(vec![(0..4, bold), (6..9, bold)], 2..7, bg);
        let spans: Vec<_> = out.iter().map(|(r, h)| (r.clone(), h.background_color.is_some(), h.font_weight.is_some())).collect();
        assert_eq!(spans, vec![(0..2, false, true), (2..4, true, true), (4..6, true, false), (6..7, true, true), (7..9, false, true)]);
    }
}
