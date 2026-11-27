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

use crate::buffer::Buffer;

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
}

pub const CATS: [Cat; 16] = [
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
            "string" | "character" | "string.special" | "string.regexp" | "text.literal" | "markup.raw" => Some(Cat::String),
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
}

#[cfg(test)]
pub const LANGS: [Lang; 17] = [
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
];

impl Lang {
    /// Language from the file name / extension (case-insensitive); `None` = plain text.
    pub fn from_path(path: &Path) -> Option<Lang> {
        let name = path.file_name()?.to_str()?;
        match name {
            "Gemfile" | "Rakefile" | "Guardfile" | "Podfile" => return Some(Lang::Ruby),
            ".bashrc" | ".bash_profile" | ".zshrc" | ".zprofile" | ".profile" | ".zshenv" => return Some(Lang::Bash),
            _ => {}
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
        };
        parts.join("\n")
    }
}

/// A compiled highlight query with its capture-index -> category table.
struct Compiled {
    query: Query,
    cats: Vec<Option<Cat>>,
    /// Dots in the capture name: `string.special.key` is more specific than `string`.
    depth: Vec<usize>,
}

/// Compiled queries, built on first use of a language and kept for the process.
fn compiled(lang: Lang) -> Option<&'static Compiled> {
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
    parser: Parser,
    tree: Option<Tree>,
    revision: Option<u64>,
}

impl Syntax {
    /// `None` when the language's query/grammar cannot be set up.
    pub fn new(lang: Lang) -> Option<Self> {
        compiled(lang)?;
        let mut parser = Parser::new();
        parser.set_language(&lang.language()).ok()?;
        Some(Self { lang, parser, tree: None, revision: None })
    }

    #[cfg(test)]
    pub fn has_tree(&self) -> bool {
        self.tree.is_some()
    }

    /// Bring the tree up to date with the buffer: apply the logged edits to the
    /// old tree and re-parse incrementally. A failed/aborted parse leaves no tree
    /// (no highlighting) but never panics.
    pub fn update(&mut self, buf: &mut Buffer) {
        let edits = buf.take_edits();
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
        let started = Instant::now();
        let mut progress = |_: &tree_sitter::ParseState| {
            if started.elapsed() > PARSE_BUDGET { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
        };
        let options = ParseOptions::new().progress_callback(&mut progress);
        let b: &Buffer = buf;
        let new = self.parser.parse_with_options(&mut |byte, _| b.chunk_from_byte(byte), self.tree.as_ref(), Some(options));
        if new.is_none() {
            self.parser.reset();
        }
        self.tree = new;
        self.revision = Some(buf.revision());
    }

    /// Categories of the bytes in `range` (clipped to `WINDOW_LIMIT` bytes).
    pub fn highlights(&self, buf: &Buffer, range: Range<usize>) -> Highlights {
        let range = range.start..range.end.min(range.start + WINDOW_LIMIT);
        let mut h = Highlights { start: range.start, cats: vec![0; range.len()] };
        let (Some(tree), Some(c)) = (&self.tree, compiled(self.lang)) else { return h };
        if range.is_empty() {
            return h;
        }
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(range.clone());
        let mut caps: Vec<(usize, usize, usize, usize, bool, Cat)> = Vec::new(); // (start, end, pattern, depth, is_variable, cat)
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
        for (s, e, _, _, _, cat) in caps {
            for b in s..e {
                h.cats[b - range.start] = cat.index() as u8 + 1;
            }
        }
        h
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
        // SQL is not supported (its grammar alone would add ~13 MB to the binary)
        assert_eq!(lang("q.sql"), None);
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
}
