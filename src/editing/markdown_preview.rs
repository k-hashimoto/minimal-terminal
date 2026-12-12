//! Markdown preview (editor "Preview" toggle): the document as a small tree of blocks that the editor pane turns
//! into gpui elements. Parsing is `pulldown-cmark` (CommonMark + tables, task lists, strikethrough); this module is
//! pure data so it can be tested without a window. Images, raw HTML and footnotes are shown as plain text.

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// A run of text with the inline style it has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    /// Link target; the text is drawn as a link.
    pub link: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// `Some(done)` for a `- [ ]` / `- [x]` item.
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading { level: u8, spans: Vec<Span> },
    Paragraph(Vec<Span>),
    /// `lang` is the fence's info string (first word), when there was one.
    Code { lang: Option<String>, text: String },
    Quote(Vec<Block>),
    /// `start`: the number of the first item of an ordered list.
    List { start: Option<u64>, items: Vec<Item> },
    Table { align: Vec<Align>, head: Vec<Vec<Span>>, rows: Vec<Vec<Vec<Span>>> },
    Rule,
}

fn level(l: HeadingLevel) -> u8 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// What is being collected while inside a container.
enum Frame {
    Root(Vec<Block>),
    Quote(Vec<Block>),
    Item { checked: Option<bool>, blocks: Vec<Block> },
    List { start: Option<u64>, items: Vec<Item> },
}

#[derive(Default)]
struct Inline {
    spans: Vec<Span>,
    bold: u32,
    italic: u32,
    strike: u32,
    links: Vec<String>,
}

impl Inline {
    fn push(&mut self, text: &str, code: bool) {
        if text.is_empty() {
            return;
        }
        let span = Span { text: text.to_string(), bold: self.bold > 0, italic: self.italic > 0, strike: self.strike > 0, code, link: self.links.last().cloned() };
        // Merge with the previous run when the style is the same.
        match self.spans.last_mut() {
            Some(p) if (p.bold, p.italic, p.strike, p.code, &p.link) == (span.bold, span.italic, span.strike, span.code, &span.link) => p.text.push_str(text),
            _ => self.spans.push(span),
        }
    }

    fn take(&mut self) -> Vec<Span> {
        std::mem::take(&mut self.spans)
    }
}

type TableState = (Vec<Align>, Vec<Vec<Span>>, Vec<Vec<Vec<Span>>>, Vec<Vec<Span>>);

pub fn parse(text: &str) -> Vec<Block> {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut stack = vec![Frame::Root(Vec::new())];
    let mut inl = Inline::default();
    // Table under construction: (alignments, head, rows, cells of the current row).
    let mut table: Option<TableState> = None;
    let mut code: Option<(Option<String>, String)> = None;
    let mut heading: Option<u8> = None;

    fn add(stack: &mut [Frame], b: Block) {
        match stack.last_mut() {
            Some(Frame::Root(v) | Frame::Quote(v)) => v.push(b),
            Some(Frame::Item { blocks, .. }) => blocks.push(b),
            _ => {}
        }
    }

    for ev in Parser::new_ext(text, opts) {
        match ev {
            Event::Start(tag) => match tag {
                Tag::Heading { level: l, .. } => heading = Some(level(l)),
                Tag::BlockQuote(_) => stack.push(Frame::Quote(Vec::new())),
                Tag::CodeBlock(kind) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(info) => info.split_whitespace().next().map(str::to_string),
                        CodeBlockKind::Indented => None,
                    };
                    code = Some((lang, String::new()));
                }
                Tag::List(start) => stack.push(Frame::List { start, items: Vec::new() }),
                Tag::Item => stack.push(Frame::Item { checked: None, blocks: Vec::new() }),
                Tag::Emphasis => inl.italic += 1,
                Tag::Strong => inl.bold += 1,
                Tag::Strikethrough => inl.strike += 1,
                Tag::Link { dest_url, .. } => inl.links.push(dest_url.to_string()),
                Tag::Image { dest_url, .. } => {
                    // Not drawn: shown as `[image: url]` text.
                    inl.push(&format!("[image: {dest_url}] "), false);
                }
                Tag::Table(aligns) => {
                    let a = aligns
                        .iter()
                        .map(|a| match a {
                            Alignment::Center => Align::Center,
                            Alignment::Right => Align::Right,
                            _ => Align::Left,
                        })
                        .collect();
                    table = Some((a, Vec::new(), Vec::new(), Vec::new()));
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => {
                    let spans = inl.take();
                    if !spans.is_empty() {
                        add(&mut stack, Block::Paragraph(spans));
                    }
                }
                TagEnd::Heading(_) => {
                    let spans = inl.take();
                    add(&mut stack, Block::Heading { level: heading.take().unwrap_or(1), spans });
                }
                TagEnd::BlockQuote(_) => {
                    if let Some(Frame::Quote(v)) = stack.pop() {
                        add(&mut stack, Block::Quote(v));
                    }
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, mut text)) = code.take() {
                        if text.ends_with('\n') {
                            text.pop();
                        }
                        add(&mut stack, Block::Code { lang, text });
                    }
                }
                TagEnd::List(_) => {
                    if let Some(Frame::List { start, items }) = stack.pop() {
                        add(&mut stack, Block::List { start, items });
                    }
                }
                TagEnd::Item => {
                    // Text of a tight item has no paragraph around it.
                    let rest = inl.take();
                    if let Some(Frame::Item { checked, mut blocks }) = stack.pop() {
                        if !rest.is_empty() {
                            blocks.push(Block::Paragraph(rest));
                        }
                        if let Some(Frame::List { items, .. }) = stack.last_mut() {
                            items.push(Item { checked, blocks });
                        }
                    }
                }
                TagEnd::Emphasis => inl.italic = inl.italic.saturating_sub(1),
                TagEnd::Strong => inl.bold = inl.bold.saturating_sub(1),
                TagEnd::Strikethrough => inl.strike = inl.strike.saturating_sub(1),
                TagEnd::Link => {
                    inl.links.pop();
                }
                TagEnd::TableCell => {
                    let cell = inl.take();
                    if let Some(t) = table.as_mut() {
                        t.3.push(cell);
                    }
                }
                TagEnd::TableHead => {
                    if let Some(t) = table.as_mut() {
                        t.1 = std::mem::take(&mut t.3);
                    }
                }
                TagEnd::TableRow => {
                    if let Some(t) = table.as_mut() {
                        let row = std::mem::take(&mut t.3);
                        t.2.push(row);
                    }
                }
                TagEnd::Table => {
                    if let Some((align, head, rows, _)) = table.take() {
                        add(&mut stack, Block::Table { align, head, rows });
                    }
                }
                _ => {}
            },
            Event::Text(t) => match code.as_mut() {
                Some((_, buf)) => buf.push_str(&t),
                None => inl.push(&t, false),
            },
            Event::Code(t) => inl.push(&t, true),
            Event::InlineHtml(t) | Event::Html(t) => match code.as_mut() {
                Some((_, buf)) => buf.push_str(&t),
                None => inl.push(t.trim_end_matches('\n'), false),
            },
            Event::SoftBreak => inl.push(" ", false),
            Event::HardBreak => inl.push("\n", false),
            Event::Rule => add(&mut stack, Block::Rule),
            Event::TaskListMarker(done) => {
                if let Some(Frame::Item { checked, .. }) = stack.last_mut() {
                    *checked = Some(done);
                }
            }
            _ => {}
        }
    }
    match stack.pop() {
        Some(Frame::Root(v)) => v,
        _ => Vec::new(),
    }
}

/// Source lines of a code block as `(text, category key)` runs, using the editor's highlighter; `None` when the
/// fence names no known language. Capped so that a huge block stays cheap.
pub fn highlight_code(code: &str, lang: Option<&str>) -> Option<Vec<Vec<(String, u8)>>> {
    use crate::editing::buffer::Buffer;
    use crate::editing::syntax::{Lang, Syntax};
    const MAX_LINES: usize = 2000;
    let lang = Lang::from_fence_name(lang?)?;
    if code.lines().count() > MAX_LINES {
        return None;
    }
    let mut buf = Buffer::from_text(code);
    let mut sx = Syntax::new(lang)?;
    sx.update(&mut buf);
    let hl = sx.highlights(&buf, 0..buf.len_bytes());
    let mut byte = 0usize;
    let mut lines = Vec::new();
    for line in code.split('\n') {
        let mut runs: Vec<(String, u8)> = Vec::new();
        for c in line.chars() {
            let k = hl.key_at(byte);
            byte += c.len_utf8();
            match runs.last_mut() {
                Some((t, rk)) if *rk == k => t.push(c),
                _ => runs.push((c.to_string(), k)),
            }
        }
        byte += 1; // the newline
        lines.push(runs);
    }
    Some(lines)
}

/// Mermaid source -> SVG text, or a short reason. Never panics (the renderer runs on a worker thread).
pub fn render_mermaid(src: &str) -> Result<String, String> {
    let src = src.to_string();
    match std::panic::catch_unwind(move || mermaid_rs_renderer::render(&src)) {
        Ok(Ok(svg)) if svg.contains("<svg") => Ok(svg),
        Ok(Ok(_)) => Err("no diagram produced".into()),
        Ok(Err(e)) => Err(e.to_string().lines().next().unwrap_or("render error").chars().take(160).collect()),
        Err(_) => Err("renderer failed".into()),
    }
}

/// Stable cache key of a diagram's source.
pub fn mermaid_key(src: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    h.finish()
}

pub fn is_mermaid(lang: &Option<String>) -> bool {
    lang.as_deref().is_some_and(|l| l.eq_ignore_ascii_case("mermaid"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn parse_thousands_of_lines_is_fast() {
        let mut doc = String::new();
        for i in 0..800 {
            doc.push_str(&format!("## Section {i}\n\nSome *emphasis* and **bold** with `code` and a [link](http://x).\n\n- item a\n- item b\n\n```rust\nfn main() {{}}\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n"));
        }
        assert!(doc.lines().count() > 10_000);
        let t = std::time::Instant::now();
        let blocks = parse(&doc);
        let ms = t.elapsed().as_millis();
        eprintln!("parse {} lines -> {} blocks in {ms} ms", doc.lines().count(), blocks.len());
        assert!(ms < 500, "parse took {ms} ms");
    }

    use super::*;

    fn plain(spans: &[Span]) -> String {
        spans.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn headings_paragraphs_and_inline_styles() {
        let b = parse("# Title\n\nHello **bold** and *it* and ~~gone~~ and `code` and [link](http://x).\n");
        assert_eq!(b.len(), 2);
        let Block::Heading { level, spans } = &b[0] else { panic!("{b:?}") };
        assert_eq!((*level, plain(spans).as_str()), (1, "Title"));
        let Block::Paragraph(s) = &b[1] else { panic!() };
        assert_eq!(plain(s), "Hello bold and it and gone and code and link.");
        let find = |t: &str| s.iter().find(|x| x.text == t).unwrap();
        assert!(find("bold").bold && find("it").italic && find("gone").strike && find("code").code);
        assert_eq!(find("link").link.as_deref(), Some("http://x"));
        assert!(!find("Hello ").bold);
    }

    #[test]
    fn nested_lists_and_task_items() {
        let b = parse("1. one\n2. two\n   - sub a\n   - [x] sub b\n   - [ ] sub c\n");
        let Block::List { start, items } = &b[0] else { panic!("{b:?}") };
        assert_eq!(*start, Some(1));
        assert_eq!(items.len(), 2);
        let Block::List { start: s2, items: sub } = items[1].blocks.iter().find(|b| matches!(b, Block::List { .. })).unwrap() else { panic!() };
        assert_eq!(*s2, None);
        assert_eq!(sub.iter().map(|i| i.checked).collect::<Vec<_>>(), vec![None, Some(true), Some(false)]);
        let Block::Paragraph(p) = &sub[1].blocks[0] else { panic!("{sub:?}") };
        assert_eq!(plain(p), "sub b");
    }

    #[test]
    fn quotes_rules_and_code_fences() {
        let b = parse("> quoted\n> more\n\n---\n\n```rust\nfn main() {}\n```\n\n    indented\n");
        assert!(matches!(&b[0], Block::Quote(q) if matches!(&q[0], Block::Paragraph(p) if plain(p) == "quoted more")));
        assert_eq!(b[1], Block::Rule);
        assert_eq!(b[2], Block::Code { lang: Some("rust".into()), text: "fn main() {}".into() });
        assert_eq!(b[3], Block::Code { lang: None, text: "indented".into() });
    }

    #[test]
    fn tables_keep_alignment_head_and_rows() {
        let b = parse("| a | b |\n|:--|--:|\n| 1 | **2** |\n| 3 | 4 |\n");
        let Block::Table { align, head, rows } = &b[0] else { panic!("{b:?}") };
        assert_eq!(align, &vec![Align::Left, Align::Right]);
        assert_eq!(head.iter().map(|c| plain(c)).collect::<Vec<_>>(), vec!["a", "b"]);
        assert_eq!(rows.len(), 2);
        assert!(rows[0][1][0].bold);
    }

    #[test]
    fn images_and_html_degrade_to_text_and_empty_is_empty() {
        let b = parse("![alt](pic.png)\n\n<b>raw</b>\n");
        let Block::Paragraph(p) = &b[0] else { panic!("{b:?}") };
        assert!(plain(p).starts_with("[image: pic.png]"));
        assert!(!b.is_empty());
        assert!(parse("").is_empty());
    }

    #[test]
    fn code_is_highlighted_by_fence_name_only() {
        let lines = highlight_code("fn main() {\n    let x = 1;\n}", Some("rust")).unwrap();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1].iter().map(|r| r.0.as_str()).collect::<String>(), "    let x = 1;");
        assert!(lines[0].iter().any(|r| r.1 != 0), "keyword/function categories are found: {:?}", lines[0]);
        assert!(highlight_code("x", Some("nosuchlang")).is_none());
        assert!(highlight_code("x", None).is_none());
    }

    #[test]
    fn mermaid_renders_svg_and_reports_garbage() {
        let svg = render_mermaid("graph TD\n  A[Start] --> B[End]\n").unwrap();
        assert!(svg.contains("<svg"));
        assert!(is_mermaid(&Some("Mermaid".into())) && !is_mermaid(&Some("rust".into())) && !is_mermaid(&None));
        // Garbage must not panic: either an error reason or some output.
        let _ = render_mermaid("this is not a diagram \u{0}\n-->-->");
        assert_eq!(mermaid_key("a"), mermaid_key("a"));
        assert_ne!(mermaid_key("a"), mermaid_key("b"));
    }
}
