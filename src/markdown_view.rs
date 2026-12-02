//! Draws the blocks of `markdown_preview` as gpui elements for the editor pane's preview. Colours come from the
//! theme (`foreground`, `background`, `editor.syntax`), so dark and light themes both read well.

use gpui_kit::{img, div, prelude::*, px, AnyElement, FontStyle, FontWeight, HighlightStyle, Hsla, SharedString, StrikethroughStyle, StyledText, UnderlineStyle};

use crate::config::Config;
use crate::markdown_preview::{highlight_code, is_mermaid, mermaid_key, Align, Block, Item, Span};
use std::rc::Rc;
use crate::syntax::{Cat, CATS};
use crate::terminal::hsla;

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
}

/// State of one Mermaid diagram.
#[derive(Clone)]
pub enum Diagram {
    Pending,
    Ready(std::sync::Arc<gpui_kit::Image>),
    Failed(String),
}

impl Style {
    pub fn from_config(cfg: &Config, diagram: Rc<dyn Fn(u64, &str) -> Diagram>) -> Style {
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
    StyledText::new(SharedString::from(text)).with_highlights(marks)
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
        if s.is_empty() {
            s.push(' ');
        }
        div().whitespace_nowrap().child(StyledText::new(SharedString::from(s)).with_highlights(marks))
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
