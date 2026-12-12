//! Syntax highlighting of the editor: language detection by file extension,
//! tree-sitter incremental parsing (`Tree::edit` + re-parse with the old tree)
//! and the classification of highlight-query captures into a few categories
//! whose colors are `theme.editor.syntax.<category>`.
//!
//! Everything here is independent of gpui and unit-tested.

use std::{
    collections::HashMap,
    ops::{ControlFlow, Range},
    path::Path,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use tree_sitter::{InputEdit, Language, ParseOptions, Parser, Point, Query, QueryCursor, StreamingIterator, Tree};

use crate::editing::buffer::Buffer;

/// Highlight categories (`theme.editor.syntax.<key>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cat {
    Keyword,
    String,
    Escape,
    Comment,
    Function,
    Type,
    Number,
    Constant,
    Variable,
    Property,
    Operator,
    Punctuation,
    Tag,
    Attribute,
    Heading,
    Link,
    Emphasis,
    Strong,
    Code,
}

pub const CATS: [Cat; 19] = [
    Cat::Keyword,
    Cat::String,
    Cat::Escape,
    Cat::Comment,
    Cat::Function,
    Cat::Type,
    Cat::Number,
    Cat::Constant,
    Cat::Variable,
    Cat::Property,
    Cat::Operator,
    Cat::Punctuation,
    Cat::Tag,
    Cat::Attribute,
    Cat::Heading,
    Cat::Link,
    Cat::Emphasis,
    Cat::Strong,
    Cat::Code,
];

impl Cat {
    /// The YAML key under `theme.editor.syntax`.
    pub fn key(self) -> &'static str {
        match self {
            Cat::Keyword => "keyword",
            Cat::String => "string",
            Cat::Escape => "escape",
            Cat::Comment => "comment",
            Cat::Function => "function",
            Cat::Type => "type",
            Cat::Number => "number",
            Cat::Constant => "constant",
            Cat::Variable => "variable",
            Cat::Property => "property",
            Cat::Operator => "operator",
            Cat::Punctuation => "punctuation",
            Cat::Tag => "tag",
            Cat::Attribute => "attribute",
            Cat::Heading => "heading",
            Cat::Link => "link",
            Cat::Emphasis => "emphasis",
            Cat::Strong => "strong",
            Cat::Code => "code",
        }
    }

    pub fn index(self) -> usize {
        CATS.iter().position(|c| *c == self).unwrap()
    }
}

/// Category of a highlight-query capture name (`@keyword.control` -> keyword).
/// Dotted names fall back to their prefixes; unknown / helper names are `None`.
pub fn category_of(capture: &str) -> Option<Cat> {
    if capture.starts_with('_') {
        return None;
    }
    let mut name = capture;
    loop {
        let c = match name {
            "keyword" | "conditional" | "repeat" | "include" | "exception" | "storageclass" | "define" | "preproc"
            | "keyword.operator" | "variable.builtin" | "type.qualifier" | "attribute.builtin" => Some(Cat::Keyword),
            "string.escape" | "escape" | "string.special.escape" => Some(Cat::Escape),
            "string.special.key" => Some(Cat::Property),
            "string" | "character" | "string.special" | "string.regexp" => Some(Cat::String),
            "text.literal" | "markup.raw" | "markup.code" => Some(Cat::Code),
            "text.emphasis" | "markup.emphasis" | "markup.italic" => Some(Cat::Emphasis),
            "text.strong" | "markup.strong" | "markup.bold" => Some(Cat::Strong),
            "text.strike" | "markup.strikethrough" => Some(Cat::Comment),
            "comment" => Some(Cat::Comment),
            "function" | "method" | "function.method" | "function.macro" | "function.builtin" | "function.call" => {
                Some(Cat::Function)
            }
            "type" | "class" | "interface" | "namespace" | "module" | "constructor" | "struct" | "enum" => Some(Cat::Type),
            "number" | "float" | "constant.numeric" | "number.float" => Some(Cat::Number),
            "constant" | "boolean" | "constant.builtin" | "constant.macro" => Some(Cat::Constant),
            "variable" | "variable.parameter" | "parameter" | "label" => Some(Cat::Variable),
            "property" | "field" | "variable.member" | "variable.other.member" => Some(Cat::Property),
            "operator" => Some(Cat::Operator),
            "punctuation" | "delimiter" | "tag.delimiter" | "punctuation.bracket" | "punctuation.delimiter" => {
                Some(Cat::Punctuation)
            }
            "tag" | "tag.builtin" | "tag.error" => Some(Cat::Tag),
            "attribute" | "tag.attribute" => Some(Cat::Attribute),
            "text.title" | "markup.heading" => Some(Cat::Heading),
            "text.uri" | "text.reference" | "markup.link" | "markup.link.url" | "link_uri" | "link_text" => Some(Cat::Link),
            _ => None,
        };
        if c.is_some() {
            return c;
        }
        match name.rfind('.') {
            Some(i) => name = &name[..i],
            None => return None,
        }
    }
}

// ---------------------------------------------------------------------------
// Languages
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
    Json,
    Yaml,
    Toml,
    Markdown,
    Bash,
    Html,
    Css,
    Go,
    C,
    Cpp,
    Java,
    Ruby,
    Dockerfile,
    Hcl,
    /// Highlighted by the hand-written lexer in `sqllex.rs` (SQL + dbt Jinja), not tree-sitter.
    Sql,
    /// Internal: the inline grammar of Markdown (parsed over the block tree's `inline` ranges).
    MarkdownInline,
}

#[cfg(test)]
pub const LANGS: [Lang; 21] = [
    Lang::Rust,
    Lang::Python,
    Lang::JavaScript,
    Lang::TypeScript,
    Lang::Tsx,
    Lang::Json,
    Lang::Yaml,
    Lang::Toml,
    Lang::Markdown,
    Lang::Bash,
    Lang::Html,
    Lang::Css,
    Lang::Go,
    Lang::C,
    Lang::Cpp,
    Lang::Java,
    Lang::Ruby,
    Lang::Dockerfile,
    Lang::Hcl,
    Lang::Sql,
    Lang::MarkdownInline,
];

/// How a language writes comments (for `Cmd+/`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentStyle {
    /// A marker that comments out the rest of the line (`//`, `#`, `--`).
    Line(&'static str),
    /// A pair wrapped around each line (`<!-- -->`, `/* */`).
    Block(&'static str, &'static str),
}

impl Lang {
    /// Comment syntax used to toggle comments; `None` = not supported (JSON has no comments).
    pub fn comment_style(self) -> Option<CommentStyle> {
        use CommentStyle::{Block, Line};
        Some(match self {
            Lang::Rust | Lang::JavaScript | Lang::TypeScript | Lang::Tsx | Lang::Go | Lang::C | Lang::Cpp | Lang::Java => {
                Line("//")
            }
            Lang::Python | Lang::Ruby | Lang::Bash | Lang::Yaml | Lang::Toml | Lang::Dockerfile | Lang::Hcl => Line("#"),
            Lang::Sql => Line("--"),
            Lang::Html | Lang::Markdown => Block("<!--", "-->"),
            Lang::Css => Block("/*", "*/"),
            Lang::Json | Lang::MarkdownInline => return None,
        })
    }

    /// Language from the file name / extension (case-insensitive); `None` = plain text.
    pub fn from_path(path: &Path) -> Option<Lang> {
        let name = path.file_name()?.to_str()?;
        match name {
            "Gemfile" | "Rakefile" | "Guardfile" | "Podfile" => return Some(Lang::Ruby),
            "Dockerfile" | "Containerfile" => return Some(Lang::Dockerfile),
            ".bashrc" | ".bash_profile" | ".zshrc" | ".zprofile" | ".profile" | ".zshenv" => return Some(Lang::Bash),
            _ => {}
        }
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("dockerfile.") || lower.starts_with("containerfile.") || lower.ends_with(".dockerfile") {
            return Some(Lang::Dockerfile);
        }
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "rs" => Lang::Rust,
            "py" | "pyi" | "pyw" => Lang::Python,
            "js" | "mjs" | "cjs" | "jsx" => Lang::JavaScript,
            "ts" | "mts" | "cts" => Lang::TypeScript,
            "tsx" => Lang::Tsx,
            "json" | "jsonc" | "geojson" => Lang::Json,
            "yml" | "yaml" => Lang::Yaml,
            "toml" => Lang::Toml,
            "md" | "markdown" | "mdx" => Lang::Markdown,
            "sh" | "bash" | "zsh" => Lang::Bash,
            "html" | "htm" => Lang::Html,
            "css" => Lang::Css,
            "go" => Lang::Go,
            "c" | "h" => Lang::C,
            "cpp" | "cc" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" => Lang::Cpp,
            "java" => Lang::Java,
            "rb" | "rake" | "gemspec" => Lang::Ruby,
            "sql" => Lang::Sql,
            "tf" | "tfvars" | "hcl" => Lang::Hcl,
            _ => return None,
        })
    }

    /// Language of a Markdown code-fence info string (`rust`, `py`, `sh` …); `None` = not highlighted.
    pub fn from_fence_name(info: &str) -> Option<Lang> {
        Some(match info.trim().to_ascii_lowercase().as_str() {
            "rust" | "rs" => Lang::Rust,
            "python" | "py" | "python3" => Lang::Python,
            "javascript" | "js" | "jsx" | "mjs" | "node" => Lang::JavaScript,
            "typescript" | "ts" => Lang::TypeScript,
            "tsx" => Lang::Tsx,
            "json" | "jsonc" => Lang::Json,
            "yaml" | "yml" => Lang::Yaml,
            "toml" => Lang::Toml,
            "bash" | "sh" | "shell" | "zsh" | "console" => Lang::Bash,
            "html" => Lang::Html,
            "css" => Lang::Css,
            "go" | "golang" => Lang::Go,
            "c" | "h" => Lang::C,
            "cpp" | "c++" | "cc" | "cxx" | "hpp" => Lang::Cpp,
            "java" => Lang::Java,
            "ruby" | "rb" => Lang::Ruby,
            "dockerfile" | "docker" | "containerfile" => Lang::Dockerfile,
            "terraform" | "tf" | "hcl" => Lang::Hcl,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Lang::Rust => "Rust",
            Lang::Python => "Python",
            Lang::JavaScript => "JavaScript",
            Lang::TypeScript => "TypeScript",
            Lang::Tsx => "TSX",
            Lang::Json => "JSON",
            Lang::Yaml => "YAML",
            Lang::Toml => "TOML",
            Lang::Markdown => "Markdown",
            Lang::Bash => "Shell",
            Lang::Html => "HTML",
            Lang::Css => "CSS",
            Lang::Go => "Go",
            Lang::C => "C",
            Lang::Cpp => "C++",
            Lang::Java => "Java",
            Lang::Ruby => "Ruby",
            Lang::Dockerfile => "Dockerfile",
            Lang::Hcl => "Terraform (HCL)",
            Lang::Sql => "SQL",
            Lang::MarkdownInline => "Markdown (inline)",
        }
    }

    fn language(self) -> Language {
        match self {
            Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
            Lang::Python => tree_sitter_python::LANGUAGE.into(),
            Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Lang::Json => tree_sitter_json::LANGUAGE.into(),
            Lang::Yaml => tree_sitter_yaml::LANGUAGE.into(),
            Lang::Toml => tree_sitter_toml_ng::LANGUAGE.into(),
            Lang::Markdown => tree_sitter_md::LANGUAGE.into(),
            Lang::Bash => tree_sitter_bash::LANGUAGE.into(),
            Lang::Html => tree_sitter_html::LANGUAGE.into(),
            Lang::Css => tree_sitter_css::LANGUAGE.into(),
            Lang::Go => tree_sitter_go::LANGUAGE.into(),
            Lang::C => tree_sitter_c::LANGUAGE.into(),
            Lang::Cpp => tree_sitter_cpp::LANGUAGE.into(),
            Lang::Java => tree_sitter_java::LANGUAGE.into(),
            Lang::Ruby => tree_sitter_ruby::LANGUAGE.into(),
            Lang::Dockerfile => tree_sitter_containerfile::LANGUAGE.into(),
            Lang::Hcl => tree_sitter_hcl::LANGUAGE.into(),
            Lang::MarkdownInline => tree_sitter_md::INLINE_LANGUAGE.into(),
            Lang::Sql => unreachable!("SQL is lexed by sqllex, it has no tree-sitter grammar"),
        }
    }

    /// Highlight query source (a language that extends another concatenates both).
    fn query_source(self) -> String {
        let parts: Vec<&str> = match self {
            Lang::Rust => vec![tree_sitter_rust::HIGHLIGHTS_QUERY],
            Lang::Python => vec![tree_sitter_python::HIGHLIGHTS_QUERY],
            Lang::JavaScript => vec![tree_sitter_javascript::HIGHLIGHT_QUERY, tree_sitter_javascript::JSX_HIGHLIGHT_QUERY],
            Lang::TypeScript => vec![tree_sitter_javascript::HIGHLIGHT_QUERY, tree_sitter_typescript::HIGHLIGHTS_QUERY],
            Lang::Tsx => vec![
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
                tree_sitter_typescript::HIGHLIGHTS_QUERY,
            ],
            Lang::Json => vec![tree_sitter_json::HIGHLIGHTS_QUERY],
            Lang::Yaml => vec![tree_sitter_yaml::HIGHLIGHTS_QUERY],
            Lang::Toml => vec![tree_sitter_toml_ng::HIGHLIGHTS_QUERY],
            Lang::Markdown => vec![tree_sitter_md::HIGHLIGHT_QUERY_BLOCK],
            Lang::Bash => vec![tree_sitter_bash::HIGHLIGHT_QUERY],
            Lang::Html => vec![tree_sitter_html::HIGHLIGHTS_QUERY],
            Lang::Css => vec![tree_sitter_css::HIGHLIGHTS_QUERY],
            Lang::Go => vec![tree_sitter_go::HIGHLIGHTS_QUERY],
            Lang::C => vec![tree_sitter_c::HIGHLIGHT_QUERY],
            Lang::Cpp => vec![tree_sitter_c::HIGHLIGHT_QUERY, tree_sitter_cpp::HIGHLIGHT_QUERY],
            Lang::Java => vec![tree_sitter_java::HIGHLIGHTS_QUERY],
            Lang::Ruby => vec![tree_sitter_ruby::HIGHLIGHTS_QUERY],
            Lang::Dockerfile => vec![tree_sitter_containerfile::HIGHLIGHTS_QUERY],
            Lang::Hcl => vec![HCL_HIGHLIGHTS],
            Lang::MarkdownInline => vec![tree_sitter_md::HIGHLIGHT_QUERY_INLINE, "(strikethrough) @markup.strikethrough"],
            Lang::Sql => unreachable!("SQL is lexed by sqllex"),
        };
        parts.join("\n")
    }
}

/// tree-sitter-hcl ships no highlight query, so this one is ours. It covers `.tf` / `.tfvars` / `.hcl`:
/// block types (`resource`, `variable`, `module`, `data`, `locals`, `output` ...) are keywords, block labels and
/// string text are strings, the `${` / `%{` markers of a template are punctuation and what is inside them is
/// highlighted as an expression.
const HCL_HIGHLIGHTS: &str = r#"
(comment) @comment
(block . (identifier) @keyword)
(block (string_lit) @string)
(attribute (identifier) @property)
(object_elem key: (expression (variable_expr (identifier) @property)))
(function_call (identifier) @function)
(get_attr (identifier) @property)
(variable_expr (identifier) @variable)
(numeric_lit) @number
(bool_lit) @constant
(null_lit) @constant
(template_literal) @string
(quoted_template_start) @string
(quoted_template_end) @string
(heredoc_start) @string
(heredoc_identifier) @string
(template_interpolation_start) @punctuation
(template_interpolation_end) @punctuation
(template_directive_start) @punctuation
(template_directive_end) @punctuation
(strip_marker) @punctuation
(binary_operation ["+" "-" "*" "/" "%" "==" "!=" "<" "<=" ">" ">=" "&&" "||"] @operator)
(unary_operation ["!" "-"] @operator)
(conditional ["?" ":"] @operator)
["{" "}" "[" "]" "(" ")" "," "." "=" "=>" ":"] @punctuation
["for" "in" "if" "else" "endif" "endfor"] @keyword
"#;

/// A compiled highlight query with its capture-index -> category table.
struct Compiled {
    query: Query,
    cats: Vec<Option<Cat>>,
    /// Dots in the capture name: `string.special.key` is more specific than `string`.
    depth: Vec<usize>,
}

/// Compiled queries, built on first use of a language and kept for the process.
fn compiled(lang: Lang) -> Option<&'static Compiled> {
    if lang == Lang::Sql {
        return None;
    }
    static CACHE: OnceLock<Mutex<HashMap<Lang, Option<&'static Compiled>>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().ok()?;
    *cache.entry(lang).or_insert_with(|| {
        let query = Query::new(&lang.language(), &lang.query_source()).ok()?;
        let cats = query.capture_names().iter().map(|n| category_of(n)).collect();
        let depth = query.capture_names().iter().map(|n| n.matches('.').count()).collect();
        Some(&*Box::leak(Box::new(Compiled { query, cats, depth })))
    })
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// A parse that takes longer than this is abandoned (highlighting stays off until the next edit).
const PARSE_BUDGET: Duration = Duration::from_millis(400);
/// At most this many bytes are highlighted per redraw (a huge single line is cut off).
const WINDOW_LIMIT: usize = 256 * 1024;

pub struct Syntax {
    pub lang: Lang,
    engine: Engine,
}

enum Engine {
    TreeSitter(TsEngine),
    /// Hand-written lexer (SQL): the whole text is lexed again when the revision changes.
    Lexer { toks: Vec<crate::editing::sqllex::Tok>, revision: Option<u64> },
}

struct TsEngine {
    parser: Parser,
    tree: Option<Tree>,
    revision: Option<u64>,
    /// Markdown only: the inline grammar and code-fence injections layered over the block tree.
    md: Option<MdLayers>,
}

/// Markdown layers, rebuilt (not incrementally) after every block-tree update.
struct MdLayers {
    inline_parser: Parser,
    inline: Option<Tree>,
    fences: Vec<Fence>,
}

/// A fenced code block highlighted with another language's grammar.
struct Fence {
    lang: Lang,
    range: Range<usize>,
    tree: Tree,
}

/// At most this many fenced blocks are injected (the rest stay plain code).
const MAX_FENCES: usize = 64;
/// A fence content larger than this is not injected.
const MAX_FENCE_BYTES: usize = 64 * 1024;

fn ts_range(n: tree_sitter::Node) -> tree_sitter::Range {
    tree_sitter::Range { start_byte: n.start_byte(), end_byte: n.end_byte(), start_point: n.start_position(), end_point: n.end_position() }
}

/// Parse the whole buffer with `parser` (included ranges already set) before `deadline`.
fn parse_buf(parser: &mut Parser, buf: &Buffer, old: Option<&Tree>, deadline: Instant) -> Option<Tree> {
    let mut progress = |_: &tree_sitter::ParseState| {
        if Instant::now() > deadline { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    };
    let options = ParseOptions::new().progress_callback(&mut progress);
    let t = parser.parse_with_options(&mut |byte, _| buf.chunk_from_byte(byte), old, Some(options));
    if t.is_none() {
        parser.reset();
    }
    t
}

impl MdLayers {
    fn new() -> Option<Self> {
        compiled(Lang::MarkdownInline)?;
        let mut inline_parser = Parser::new();
        inline_parser.set_language(&Lang::MarkdownInline.language()).ok()?;
        Some(Self { inline_parser, inline: None, fences: Vec::new() })
    }

    /// Re-derive the inline tree and the fence injections from the block tree.
    fn rebuild(&mut self, block: &Tree, buf: &Buffer, deadline: Instant) {
        self.inline = None;
        self.fences.clear();
        let mut inlines: Vec<tree_sitter::Range> = Vec::new();
        let mut fences: Vec<(Lang, Range<usize>, tree_sitter::Range)> = Vec::new();
        let mut cur = block.walk();
        'walk: loop {
            let n = cur.node();
            let mut descend = true;
            match n.kind() {
                "inline" => {
                    inlines.push(ts_range(n));
                    descend = false;
                }
                "fenced_code_block" => {
                    let info = (0..n.child_count())
                        .filter_map(|i| n.child(i as u32))
                        .find(|c| c.kind() == "info_string")
                        .and_then(|i| (0..i.child_count()).filter_map(|k| i.child(k as u32)).find(|c| c.kind() == "language"))
                        .map(|l| {
                            let bytes: Vec<u8> = buf.byte_chunks(l.byte_range()).flatten().copied().collect();
                            String::from_utf8_lossy(&bytes).into_owned()
                        });
                    let content = (0..n.child_count()).filter_map(|i| n.child(i as u32)).find(|c| c.kind() == "code_fence_content");
                    if let (Some(info), Some(content)) = (info, content)
                        && let Some(l) = Lang::from_fence_name(&info)
                        && content.byte_range().len() <= MAX_FENCE_BYTES
                        && fences.len() < MAX_FENCES
                    {
                        fences.push((l, content.byte_range(), ts_range(content)));
                    }
                    descend = false;
                }
                _ => {}
            }
            if descend && cur.goto_first_child() {
                continue;
            }
            loop {
                if cur.goto_next_sibling() {
                    break;
                }
                if !cur.goto_parent() {
                    break 'walk;
                }
            }
        }
        if !inlines.is_empty() && self.inline_parser.set_included_ranges(&inlines).is_ok() {
            self.inline = parse_buf(&mut self.inline_parser, buf, None, deadline);
        }
        for (l, range, r) in fences {
            if Instant::now() > deadline {
                break;
            }
            let mut p = Parser::new();
            if p.set_language(&l.language()).is_err() || p.set_included_ranges(&[r]).is_err() || compiled(l).is_none() {
                continue;
            }
            if let Some(tree) = parse_buf(&mut p, buf, None, deadline) {
                self.fences.push(Fence { lang: l, range, tree });
            }
        }
    }
}

type Cap = (usize, usize, usize, usize, bool, Cat); // (start, end, pattern, depth, is_variable, cat)

/// Highlight captures of `tree` inside `range`.
fn collect(c: &Compiled, tree: &Tree, buf: &Buffer, range: &Range<usize>) -> Vec<Cap> {
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(range.clone());
    let mut caps: Vec<Cap> = Vec::new();
    let mut it = cursor.matches(&c.query, tree.root_node(), |n: tree_sitter::Node| buf.byte_chunks(n.byte_range()));
    while let Some(m) = it.next() {
        for cap in m.captures() {
            let Some(cat) = c.cats.get(cap.index as usize).copied().flatten() else { continue };
            let r = cap.node.byte_range();
            let depth = c.depth[cap.index as usize];
            caps.push((r.start.max(range.start), r.end.min(range.end), m.pattern_index, depth, cat == Cat::Variable, cat));
        }
    }
    // Paint big ranges first so nested (smaller) ones win. For the same range:
    // a plain variable never beats anything, then the more specific capture
    // name wins, then the later pattern (grammar queries disagree on
    // first-wins vs last-wins, so neither is relied on alone).
    caps.sort_by_key(|&(s, e, p, d, v, _)| (std::cmp::Reverse(e.saturating_sub(s)), !v, d, p));
    caps
}

fn paint(h: &mut Highlights, caps: Vec<Cap>) {
    for (s, e, _, _, _, cat) in caps {
        for b in s..e {
            h.cats[b - h.start] = cat.index() as u8 + 1;
        }
    }
}

impl Syntax {
    /// `None` when the language's query/grammar cannot be set up.
    pub fn new(lang: Lang) -> Option<Self> {
        if lang == Lang::Sql {
            return Some(Self { lang, engine: Engine::Lexer { toks: Vec::new(), revision: None } });
        }
        compiled(lang)?;
        let mut parser = Parser::new();
        parser.set_language(&lang.language()).ok()?;
        let md = if lang == Lang::Markdown { MdLayers::new() } else { None };
        Some(Self { lang, engine: Engine::TreeSitter(TsEngine { parser, tree: None, revision: None, md }) })
    }

    #[cfg(test)]
    pub fn has_tree(&self) -> bool {
        match &self.engine {
            Engine::TreeSitter(e) => e.tree.is_some(),
            Engine::Lexer { revision, .. } => revision.is_some(),
        }
    }

    /// Bring the highlighting state up to date with the buffer. Tree-sitter: apply
    /// the logged edits to the old tree and re-parse incrementally; a failed/aborted
    /// parse leaves no tree (no highlighting) but never panics, and Markdown's inline
    /// / fence layers are re-derived from the new block tree within the same time
    /// budget. Lexer: lex the whole text again when the revision changed.
    pub fn update(&mut self, buf: &mut Buffer) {
        let edits = buf.take_edits();
        match &mut self.engine {
            Engine::Lexer { toks, revision } => {
                if *revision != Some(buf.revision()) {
                    *toks = crate::editing::sqllex::lex(&buf.contents());
                    *revision = Some(buf.revision());
                }
            }
            Engine::TreeSitter(e) => e.update(buf, edits),
        }
    }

    /// Categories of the bytes in `range` (clipped to `WINDOW_LIMIT` bytes).
    pub fn highlights(&self, buf: &Buffer, range: Range<usize>) -> Highlights {
        let range = range.start..range.end.min(range.start + WINDOW_LIMIT);
        let mut h = Highlights { start: range.start, cats: vec![0; range.len()] };
        if range.is_empty() {
            return h;
        }
        match &self.engine {
            Engine::Lexer { toks, .. } => {
                let first = toks.partition_point(|t| t.1 <= range.start);
                for &(s, e, cat) in toks[first..].iter().take_while(|t| t.0 < range.end) {
                    h.cats[s.max(range.start) - range.start..e.min(range.end) - range.start].fill(cat.index() as u8 + 1);
                }
            }
            Engine::TreeSitter(e) => e.highlights(self.lang, buf, range, &mut h),
        }
        h
    }
}

impl TsEngine {
    fn update(&mut self, buf: &mut Buffer, edits: Vec<crate::editing::buffer::TextEdit>) {
        if self.revision == Some(buf.revision()) && self.tree.is_some() {
            return;
        }
        if let Some(t) = self.tree.as_mut() {
            for e in &edits {
                t.edit(&InputEdit {
                    start_byte: e.start_byte,
                    old_end_byte: e.old_end_byte,
                    new_end_byte: e.new_end_byte,
                    start_position: Point::new(e.start.0, e.start.1),
                    old_end_position: Point::new(e.old_end.0, e.old_end.1),
                    new_end_position: Point::new(e.new_end.0, e.new_end.1),
                });
            }
        }
        let deadline = Instant::now() + PARSE_BUDGET;
        let b: &Buffer = buf;
        let new = parse_buf(&mut self.parser, b, self.tree.as_ref(), deadline);
        if let (Some(md), Some(t)) = (self.md.as_mut(), new.as_ref()) {
            md.rebuild(t, b, deadline);
        }
        self.tree = new;
        self.revision = Some(buf.revision());
    }

    fn highlights(&self, lang: Lang, buf: &Buffer, range: Range<usize>, h: &mut Highlights) {
        let (Some(tree), Some(c)) = (&self.tree, compiled(lang)) else { return };
        paint(h, collect(c, tree, buf, &range));
        if let Some(md) = &self.md {
            if let (Some(t), Some(ic)) = (&md.inline, compiled(Lang::MarkdownInline)) {
                paint(h, collect(ic, t, buf, &range));
            }
            for f in &md.fences {
                let (s, e) = (f.range.start.max(range.start), f.range.end.min(range.end));
                let Some(fc) = compiled(f.lang) else { continue };
                if s >= e {
                    continue;
                }
                // the injected language owns the block: reset the plain-code color first
                h.cats[s - range.start..e - range.start].fill(0);
                paint(h, collect(fc, &f.tree, buf, &(s..e)));
            }
        }
    }
}

/// Per-byte categories of a window of the buffer (0 = none).
pub struct Highlights {
    start: usize,
    cats: Vec<u8>,
}

impl Highlights {
    pub fn empty() -> Self {
        Self { start: 0, cats: Vec::new() }
    }

    /// Style key for `Seg`: 0 = none, else category index + 1.
    pub fn key_at(&self, byte: usize) -> u8 {
        byte.checked_sub(self.start).and_then(|i| self.cats.get(i)).copied().unwrap_or(0)
    }

    #[cfg(test)]
    pub fn cat_at(&self, byte: usize) -> Option<Cat> {
        match self.key_at(byte) {
            0 => None,
            k => Some(CATS[k as usize - 1]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lang(p: &str) -> Option<Lang> {
        Lang::from_path(Path::new(p))
    }

    #[test]
    fn extension_to_language() {
        assert_eq!(lang("/a/b/main.rs"), Some(Lang::Rust));
        assert_eq!(lang("x.PY"), Some(Lang::Python));
        assert_eq!(lang("a.mjs"), Some(Lang::JavaScript));
        assert_eq!(lang("a.jsx"), Some(Lang::JavaScript));
        assert_eq!(lang("a.ts"), Some(Lang::TypeScript));
        assert_eq!(lang("a.tsx"), Some(Lang::Tsx));
        assert_eq!(lang("a.json"), Some(Lang::Json));
        assert_eq!(lang("a.yml"), Some(Lang::Yaml));
        assert_eq!(lang("a.yaml"), Some(Lang::Yaml));
        assert_eq!(lang("Cargo.toml"), Some(Lang::Toml));
        assert_eq!(lang("README.md"), Some(Lang::Markdown));
        assert_eq!(lang("run.sh"), Some(Lang::Bash));
        assert_eq!(lang("/home/u/.zshrc"), Some(Lang::Bash));
        assert_eq!(lang("i.html"), Some(Lang::Html));
        assert_eq!(lang("s.css"), Some(Lang::Css));
        assert_eq!(lang("m.go"), Some(Lang::Go));
        assert_eq!((lang("a.c"), lang("a.h")), (Some(Lang::C), Some(Lang::C)));
        assert_eq!((lang("a.cpp"), lang("a.hpp"), lang("a.cc")), (Some(Lang::Cpp), Some(Lang::Cpp), Some(Lang::Cpp)));
        assert_eq!(lang("A.java"), Some(Lang::Java));
        assert_eq!((lang("a.rb"), lang("Gemfile")), (Some(Lang::Ruby), Some(Lang::Ruby)));
        assert_eq!(
            [lang("Dockerfile"), lang("/p/Dockerfile.dev"), lang("app.dockerfile"), lang("Containerfile"), lang("dockerfile.prod")],
            [Some(Lang::Dockerfile); 5]
        );
        assert_eq!(lang("Dockerfiles"), None);
        assert_eq!(lang("docker-compose.yml"), Some(Lang::Yaml));
        assert_eq!((lang("q.sql"), lang("Q.SQL"), lang("a/b.Sql")), (Some(Lang::Sql), Some(Lang::Sql), Some(Lang::Sql)));
        assert_eq!(lang("sql"), None);
        // unknown / no extension => plain text
        assert_eq!(lang("notes.txt"), None);
        assert_eq!(lang("Makefile"), None);
        assert_eq!(lang("noext"), None);
        assert_eq!(lang(".hidden"), None);
    }

    #[test]
    fn capture_names_map_to_categories() {
        assert_eq!(category_of("keyword"), Some(Cat::Keyword));
        assert_eq!(category_of("keyword.control.return"), Some(Cat::Keyword));
        assert_eq!(category_of("string.escape"), Some(Cat::Escape));
        assert_eq!(category_of("string.special.key"), Some(Cat::Property));
        assert_eq!(category_of("string.special.url"), Some(Cat::String));
        assert_eq!(category_of("function.method"), Some(Cat::Function));
        assert_eq!(category_of("function.macro"), Some(Cat::Function));
        assert_eq!(category_of("type.builtin"), Some(Cat::Type));
        assert_eq!(category_of("constructor"), Some(Cat::Type));
        assert_eq!(category_of("constant.builtin"), Some(Cat::Constant));
        assert_eq!(category_of("variable.parameter"), Some(Cat::Variable));
        assert_eq!(category_of("variable.builtin"), Some(Cat::Keyword));
        assert_eq!(category_of("punctuation.bracket"), Some(Cat::Punctuation));
        assert_eq!(category_of("text.title"), Some(Cat::Heading));
        assert_eq!(category_of("text.emphasis"), Some(Cat::Emphasis));
        assert_eq!(category_of("text.strong"), Some(Cat::Strong));
        assert_eq!(category_of("text.literal"), Some(Cat::Code));
        assert_eq!(category_of("markup.strong.italic"), Some(Cat::Strong));
        assert_eq!(category_of("_helper"), None);
        assert_eq!(category_of("spell"), None);
        assert_eq!(category_of("totally.unknown"), None);
    }

    #[test]
    fn category_keys_are_unique_and_indexed() {
        let mut keys: Vec<_> = CATS.iter().map(|c| c.key()).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), CATS.len());
        for (i, c) in CATS.iter().enumerate() {
            assert_eq!(c.index(), i);
        }
    }

    #[test]
    fn every_language_grammar_and_query_loads() {
        for l in LANGS {
            let s = Syntax::new(l);
            assert!(s.is_some(), "{}: highlight query failed to compile", l.name());
        }
    }

    /// Category of the first occurrence of `needle` in `src`.
    fn cat_of(l: Lang, src: &str, needle: &str) -> Option<Cat> {
        let mut b = Buffer::from_text(src);
        let mut s = Syntax::new(l).unwrap();
        s.update(&mut b);
        assert!(s.has_tree(), "{}: no tree", l.name());
        let at = src.find(needle).unwrap_or_else(|| panic!("{needle} not in source"));
        let h = s.highlights(&b, 0..src.len());
        let c = h.cat_at(at);
        // the whole needle is one category
        assert!((at..at + needle.len()).all(|i| h.cat_at(i) == c), "{needle}: mixed categories in {}", l.name());
        c
    }

    #[test]
    fn sql_through_syntax() {
        let src = "-- c\nSELECT `p.d.t`, COUNT(*) FROM {{ ref('x') }}\n/* a\nb */ WHERE y = 'z'";
        assert_eq!(cat_of(Lang::Sql, src, "-- c"), Some(Cat::Comment));
        assert_eq!(cat_of(Lang::Sql, src, "SELECT"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Sql, src, "COUNT"), Some(Cat::Function));
        assert_eq!(cat_of(Lang::Sql, src, "ref"), Some(Cat::Function));
        assert_eq!(cat_of(Lang::Sql, src, "'z'"), Some(Cat::String));
        // a window that starts inside a multi-line comment is still a comment
        let mut b = Buffer::from_text(src);
        let mut s = Syntax::new(Lang::Sql).unwrap();
        s.update(&mut b);
        let at = src.find("b */").unwrap();
        let h = s.highlights(&b, at..src.len());
        assert_eq!(h.cat_at(at), Some(Cat::Comment));
        assert_eq!(h.cat_at(src.find("WHERE").unwrap()), Some(Cat::Keyword));
        // an edit re-lexes
        b.replace_range(0..0, "-- ");
        s.update(&mut b);
        assert_eq!(s.highlights(&b, 0..3).cat_at(0), Some(Cat::Comment));
    }

    #[test]
    fn rust_tokens() {
        let src = "// hi\nfn main() {\n    let s = \"a\\n\";\n    let n = 42;\n    println!(\"x\");\n}\nstruct Foo { bar: u8 }\n";
        assert_eq!(cat_of(Lang::Rust, src, "// hi"), Some(Cat::Comment));
        assert_eq!(cat_of(Lang::Rust, src, "fn"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Rust, src, "main"), Some(Cat::Function));
        assert_eq!(cat_of(Lang::Rust, src, "let"), Some(Cat::Keyword));
        // the upstream Rust query files numeric literals under `constant.builtin`
        assert_eq!(cat_of(Lang::Rust, src, "42"), Some(Cat::Constant));
        assert_eq!(cat_of(Lang::Rust, src, "\\n"), Some(Cat::Escape));
        assert_eq!(cat_of(Lang::Rust, src, "Foo"), Some(Cat::Type));
        assert_eq!(cat_of(Lang::Rust, src, "u8"), Some(Cat::Type));
        assert_eq!(cat_of(Lang::Rust, src, "bar"), Some(Cat::Property));
        assert_eq!(cat_of(Lang::Rust, src, "println"), Some(Cat::Function));
        // string body (not the escape)
        assert_eq!(cat_of(Lang::Rust, "let s = \"abc\";", "\"abc\""), Some(Cat::String));
        assert_eq!(cat_of(Lang::Rust, "let a = 1 * 2;", "*"), Some(Cat::Operator));
    }

    #[test]
    fn python_tokens() {
        let src = "# c\ndef f(x):\n    return \"s\" + str(1)\n";
        assert_eq!(cat_of(Lang::Python, src, "# c"), Some(Cat::Comment));
        assert_eq!(cat_of(Lang::Python, src, "def"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Python, src, "return"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Python, src, "\"s\""), Some(Cat::String));
        assert_eq!(cat_of(Lang::Python, src, "1"), Some(Cat::Number));
        assert_eq!(cat_of(Lang::Python, "def foo(x):\n    pass\n", "foo"), Some(Cat::Function));
    }

    #[test]
    fn js_ts_tsx_tokens() {
        let js = "// c\nconst a = 'x';\nfunction go() { return 1; }\n";
        assert_eq!(cat_of(Lang::JavaScript, js, "// c"), Some(Cat::Comment));
        assert_eq!(cat_of(Lang::JavaScript, js, "const"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::JavaScript, js, "'x'"), Some(Cat::String));
        assert_eq!(cat_of(Lang::JavaScript, js, "go"), Some(Cat::Function));
        let ts = "interface P { name: string }\nconst n: number = 1;\n";
        assert_eq!(cat_of(Lang::TypeScript, ts, "interface"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::TypeScript, ts, "number"), Some(Cat::Type));
        assert_eq!(cat_of(Lang::TypeScript, ts, "const"), Some(Cat::Keyword));
        let tsx = "const el = <div className=\"a\">hi</div>;\n";
        assert_eq!(cat_of(Lang::Tsx, tsx, "div"), Some(Cat::Tag));
        assert_eq!(cat_of(Lang::Tsx, tsx, "const"), Some(Cat::Keyword));
    }

    #[test]
    fn data_languages() {
        assert_eq!(cat_of(Lang::Json, "{\"k\": 12, \"s\": \"v\", \"b\": true}", "12"), Some(Cat::Number));
        assert_eq!(cat_of(Lang::Json, "{\"k\": 12, \"s\": \"v\"}", "\"v\""), Some(Cat::String));
        assert_eq!(cat_of(Lang::Json, "{\"k\": 12}", "\"k\""), Some(Cat::Property));
        assert_eq!(cat_of(Lang::Yaml, "# c\nkey: value\nn: 3\n", "# c"), Some(Cat::Comment));
        assert_eq!(cat_of(Lang::Yaml, "key: value\nn: 3\n", "key"), Some(Cat::Property));
        assert_eq!(cat_of(Lang::Toml, "# c\n[sec]\nname = \"x\"\nn = 5\n", "# c"), Some(Cat::Comment));
        assert_eq!(cat_of(Lang::Toml, "name = \"x\"\nn = 5\n", "\"x\""), Some(Cat::String));
        assert_eq!(cat_of(Lang::Toml, "name = \"x\"\nn = 5\n", "5"), Some(Cat::Number));
        // the upstream TOML query files bare keys under `type`
        assert_eq!(cat_of(Lang::Toml, "name = \"x\"\nn = 5\n", "name"), Some(Cat::Type));
    }

    #[test]
    fn markup_languages() {
        assert_eq!(cat_of(Lang::Markdown, "# Title\n\ntext\n", "Title"), Some(Cat::Heading));
        assert_eq!(cat_of(Lang::Html, "<div class=\"a\">x</div>", "div"), Some(Cat::Tag));
        assert_eq!(cat_of(Lang::Html, "<div class=\"a\">x</div>", "class"), Some(Cat::Attribute));
        assert_eq!(cat_of(Lang::Css, "a { color: red; margin: 10px; }", "color"), Some(Cat::Property));
        assert_eq!(cat_of(Lang::Css, "/* c */ a { margin: 10px; }", "/* c */"), Some(Cat::Comment));
    }

    #[test]
    fn systems_and_scripting_languages() {
        assert_eq!(cat_of(Lang::Bash, "# c\nif [ -f x ]; then echo \"hi\"; fi\n", "# c"), Some(Cat::Comment));
        assert_eq!(cat_of(Lang::Bash, "if true; then echo \"hi\"; fi\n", "if"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Bash, "echo \"hi\"\n", "\"hi\""), Some(Cat::String));
        assert_eq!(cat_of(Lang::Go, "package main\nfunc main() { x := 1 }\n", "func"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Go, "package main\nfunc main() { x := 1 }\n", "1"), Some(Cat::Number));
        assert_eq!(cat_of(Lang::C, "int main(void) { return 0; }\n", "return"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::C, "int main(void) { return 0; }\n", "0"), Some(Cat::Number));
        assert_eq!(cat_of(Lang::Cpp, "class A { public: int x; };\n", "class"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Cpp, "int main() { return 0; } // c\n", "// c"), Some(Cat::Comment));
        assert_eq!(cat_of(Lang::Java, "class A { int x = 1; }\n", "class"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Java, "class A { String s = \"q\"; }\n", "\"q\""), Some(Cat::String));
        assert_eq!(cat_of(Lang::Ruby, "def hi\n  puts \"x\"\nend\n", "def"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Ruby, "# c\ndef hi; end\n", "# c"), Some(Cat::Comment));
    }

    #[test]
    fn incremental_reparse_matches_a_fresh_parse() {
        let mut b = Buffer::from_text("fn a() {}\nfn b() {}\n");
        let mut s = Syntax::new(Lang::Rust).unwrap();
        s.update(&mut b);
        // typing, newline, deletion, multibyte, undo/redo
        b.set_cursor(9, false);
        b.insert_text(" // 日本語");
        s.update(&mut b);
        b.set_cursor(0, false);
        b.insert_text("let x = \"q\";\n");
        s.update(&mut b);
        b.backspace();
        s.update(&mut b);
        b.undo();
        s.update(&mut b);
        b.redo();
        b.insert_text("// z\n");
        s.update(&mut b);
        let n = b.len_bytes();
        let inc = s.highlights(&b, 0..n);
        let mut fresh = Syntax::new(Lang::Rust).unwrap();
        fresh.update(&mut b);
        let full = fresh.highlights(&b, 0..n);
        assert_eq!(inc.cats, full.cats);
        assert!(inc.cats.iter().any(|c| *c != 0));
        // the incremental tree really is reused: the edit log is drained
        assert!(b.take_edits().is_empty());
    }

    #[test]
    fn highlights_window_and_broken_code_do_not_panic() {
        let mut b = Buffer::from_text("fn (((( let \"unterminated\n\u{0}\u{7f} 日本 ??");
        let mut s = Syntax::new(Lang::Rust).unwrap();
        s.update(&mut b);
        let n = b.len_bytes();
        let h = s.highlights(&b, 0..n);
        assert_eq!(h.cats.len(), n);
        // a window in the middle / past the end
        let _ = s.highlights(&b, 5..n + 100);
        let _ = s.highlights(&b, n..n);
        // an empty buffer
        let mut e = Buffer::from_text("");
        let mut s = Syntax::new(Lang::Python).unwrap();
        s.update(&mut e);
        let _ = s.highlights(&e, 0..0);
        assert_eq!(Highlights::empty().cat_at(3), None);
    }

    /// Per-byte category of every occurrence-free `needle` (first match) in a markdown fragment.
    fn md_cat(src: &str, needle: &str) -> Option<Cat> {
        cat_of(Lang::Markdown, src, needle)
    }

    #[test]
    fn markdown_inline_elements() {
        let src = "Hello *em* and **strong** and `code` here\n";
        assert_eq!(md_cat(src, "em"), Some(Cat::Emphasis));
        assert_eq!(md_cat(src, "strong"), Some(Cat::Strong));
        assert_eq!(md_cat(src, "code"), Some(Cat::Code));
        assert_eq!(md_cat(src, "Hello"), None);
        let h = {
            let mut b = Buffer::from_text(src);
            let mut s = Syntax::new(Lang::Markdown).unwrap();
            s.update(&mut b);
            s.highlights(&b, 0..src.len())
        };
        assert_eq!(h.cat_at(src.find("`code`").unwrap()), Some(Cat::Punctuation));
        assert_eq!(h.cat_at(src.find("and").unwrap()), None);

        let link = "see [the docs](https://example.com/x) now\n";
        assert_eq!(md_cat(link, "the docs"), Some(Cat::Link));
        assert_eq!(md_cat(link, "https://example.com/x"), Some(Cat::Link));
        assert_eq!(md_cat(link, "see"), None);
        let img = "![alt text](img.png)\n";
        assert_eq!(md_cat(img, "alt text"), Some(Cat::Link));
        assert_eq!(md_cat(img, "img.png"), Some(Cat::Link));
        assert_eq!(md_cat("a ~~gone~~ b\n", "gone"), Some(Cat::Comment));
        // inline inside headings / lists / quotes
        assert_eq!(md_cat("# Title with `code`\n", "code"), Some(Cat::Code));
        assert_eq!(md_cat("# Title\n", "Title"), Some(Cat::Heading));
        assert_eq!(md_cat("- item **b**\n", "b"), Some(Cat::Strong));
        assert_eq!(md_cat("> quote *zz*\n", "zz"), Some(Cat::Emphasis));
    }

    #[test]
    fn markdown_fenced_code_uses_the_fence_language() {
        let src = "text\n\n```rust\nfn main() { let x = 1; }\n```\n\n```\nplain fn\n```\n\n```nosuchlang\nfn y\n```\n";
        let mut b = Buffer::from_text(src);
        let mut s = Syntax::new(Lang::Markdown).unwrap();
        s.update(&mut b);
        let h = s.highlights(&b, 0..src.len());
        let at = |n: &str| h.cat_at(src.find(n).unwrap());
        assert_eq!(at("fn main"), Some(Cat::Keyword));
        assert_eq!(at("main()"), Some(Cat::Function));
        assert_eq!(at("let"), Some(Cat::Keyword));
        // unlabeled / unknown-language fences stay plain code
        assert_eq!(at("plain"), Some(Cat::Code));
        assert_eq!(at("fn y"), Some(Cat::Code));
        // an unterminated fence does not panic
        let mut b = Buffer::from_text("```rust\nfn a(");
        let mut s = Syntax::new(Lang::Markdown).unwrap();
        s.update(&mut b);
        let _ = s.highlights(&b, 0..b.len_bytes());
    }

    #[test]
    fn markdown_incremental_edits_match_a_fresh_parse() {
        let mut b = Buffer::from_text("# T\n\nsome *text* here\n\n```rust\nfn a() {}\n```\n");
        let mut s = Syntax::new(Lang::Markdown).unwrap();
        s.update(&mut b);
        b.set_cursor(12, false);
        b.insert_text("**x** ");
        s.update(&mut b);
        b.set_cursor(0, false);
        b.insert_text("`c` ");
        s.update(&mut b);
        b.backspace();
        s.update(&mut b);
        let at = b.len_bytes() - 6;
        b.set_cursor(at, false);
        b.insert_text("// z\nlet q = 1;\n");
        s.update(&mut b);
        b.undo();
        s.update(&mut b);
        b.redo();
        s.update(&mut b);
        let n = b.len_bytes();
        let inc = s.highlights(&b, 0..n);
        let mut fresh = Syntax::new(Lang::Markdown).unwrap();
        fresh.update(&mut b);
        assert_eq!(inc.cats, fresh.highlights(&b, 0..n).cats);
        assert!(inc.cats.iter().any(|c| *c == Cat::Strong.index() as u8 + 1));
        assert!(inc.cats.iter().any(|c| *c == Cat::Keyword.index() as u8 + 1));
        // empty / degenerate documents
        for t in ["", "*", "**", "`", "[](", "```", "![", "\n\n\n"] {
            let mut b = Buffer::from_text(t);
            let mut s = Syntax::new(Lang::Markdown).unwrap();
            s.update(&mut b);
            let _ = s.highlights(&b, 0..b.len_bytes());
        }
    }

    #[test]
    fn dockerfile_tokens() {
        let src = "# base\nFROM rust:1.80 AS build\nENV NAME=\"x\" PORT=80\nRUN cargo build --release\nEXPOSE 8080\nCOPY --from=build /a /b\n";
        assert_eq!(cat_of(Lang::Dockerfile, src, "# base"), Some(Cat::Comment));
        assert_eq!(cat_of(Lang::Dockerfile, src, "FROM"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Dockerfile, src, "AS"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Dockerfile, src, "RUN"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Dockerfile, src, "COPY"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Dockerfile, src, "\"x\""), Some(Cat::String));
        assert_eq!(cat_of(Lang::Dockerfile, src, "NAME"), Some(Cat::Property));
        assert_eq!(cat_of(Lang::Dockerfile, src, "8080"), Some(Cat::Number));
    }

    #[test]
    fn terraform_files_and_tokens() {
        for f in ["main.tf", "prod.tfvars", "x.hcl", "MAIN.TF"] {
            assert_eq!(lang(f), Some(Lang::Hcl), "{f}");
        }
        assert_eq!(Lang::from_fence_name("terraform"), Some(Lang::Hcl));
        let src = "# c\n// d\n/* e */\nresource \"aws_s3_bucket\" \"b\" {\n  acl    = \"x-${var.env}-y\"\n  count  = 42\n  on     = true\n  tags   = merge(local.t, { Name = \"n\" })\n}\nvariable \"v\" {}\n";
        assert_eq!(cat_of(Lang::Hcl, src, "# c"), Some(Cat::Comment));
        assert_eq!(cat_of(Lang::Hcl, src, "// d"), Some(Cat::Comment));
        assert_eq!(cat_of(Lang::Hcl, src, "/* e */"), Some(Cat::Comment));
        assert_eq!(cat_of(Lang::Hcl, src, "resource"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Hcl, src, "variable"), Some(Cat::Keyword));
        assert_eq!(cat_of(Lang::Hcl, src, "\"aws_s3_bucket\""), Some(Cat::String));
        assert_eq!(cat_of(Lang::Hcl, src, "acl"), Some(Cat::Property));
        assert_eq!(cat_of(Lang::Hcl, src, "42"), Some(Cat::Number));
        assert_eq!(cat_of(Lang::Hcl, src, "true"), Some(Cat::Constant));
        assert_eq!(cat_of(Lang::Hcl, src, "merge"), Some(Cat::Function));
        // an interpolation inside a string: the literal parts stay strings, `${ }` is delimited, the inside is an expression
        assert_eq!(cat_of(Lang::Hcl, src, "x-"), Some(Cat::String));
        assert_eq!(cat_of(Lang::Hcl, src, "${"), Some(Cat::Punctuation));
        assert_eq!(cat_of(Lang::Hcl, src, "var"), Some(Cat::Variable));
        assert_eq!(cat_of(Lang::Hcl, src, "-y"), Some(Cat::String));
    }
}
