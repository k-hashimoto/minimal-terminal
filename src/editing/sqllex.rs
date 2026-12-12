//! A small hand-written lexer for SQL files (BigQuery first; standard SQL and
//! PostgreSQL keywords are merged into one table) with dbt's Jinja as an outer
//! layer: `{{ }}`, `{% %}` and `{# #}` are recognised first, everywhere (also
//! inside SQL strings, backtick identifiers and comments, as dbt renders Jinja
//! before the SQL is parsed). The SQL state (inside a string / comment) is kept
//! across a Jinja block and resumes after it.
//!
//! Pure functions, no gpui; the result is a sorted list of non-overlapping
//! `(start, end, category)` byte ranges (text without a range has no color).
//! Every loop advances at least one byte and only cuts at char boundaries, and
//! unterminated constructs run to the end of the text, so any input terminates.

use std::{collections::HashMap, sync::OnceLock};

use crate::editing::syntax::Cat;

pub type Tok = (usize, usize, Cat);

/// Lex a whole SQL(+Jinja) text.
pub fn lex(text: &str) -> Vec<Tok> {
    let mut lx = Lexer { t: text, b: text.as_bytes(), toks: Vec::new(), raw: false };
    lx.run();
    lx.toks
}

#[derive(Clone, Copy, PartialEq)]
enum St {
    Normal,
    /// Inside a string: quote byte, triple-quoted, raw (no backslash escapes).
    Str(u8, bool, bool),
    Block,
    Line,
    Tick,
}

struct Lexer<'a> {
    t: &'a str,
    b: &'a [u8],
    toks: Vec<Tok>,
    /// Inside `{% raw %}`: only `{% endraw %}` is Jinja.
    raw: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Word {
    Keyword,
    Type,
    Constant,
    /// A keyword that is a function when followed by `(` (`LEFT(x, 1)`, `IF(a, b, c)`).
    FnKeyword,
    /// A type that is a function when followed by `(` (`DATE(2020, 1, 1)`).
    FnType,
}

fn words() -> &'static HashMap<&'static str, Word> {
    static W: OnceLock<HashMap<&'static str, Word>> = OnceLock::new();
    W.get_or_init(|| {
        let mut m = HashMap::new();
        for w in KEYWORDS.split_whitespace() {
            m.insert(w, Word::Keyword);
        }
        for w in FN_KEYWORDS.split_whitespace() {
            m.insert(w, Word::FnKeyword);
        }
        for w in TYPES.split_whitespace() {
            m.insert(w, Word::Type);
        }
        for w in FN_TYPES.split_whitespace() {
            m.insert(w, Word::FnType);
        }
        for w in CONSTANTS.split_whitespace() {
            m.insert(w, Word::Constant);
        }
        m
    })
}

fn jinja_words() -> &'static HashMap<&'static str, Word> {
    static W: OnceLock<HashMap<&'static str, Word>> = OnceLock::new();
    W.get_or_init(|| {
        let mut m = HashMap::new();
        for w in JINJA_KEYWORDS.split_whitespace() {
            m.insert(w, Word::Keyword);
        }
        for w in "true false none".split_whitespace() {
            m.insert(w, Word::Constant);
        }
        m
    })
}

// Standard SQL + BigQuery + PostgreSQL (union), lower case.
const KEYWORDS: &str = "
all alter analyze and any as asc assert_rows_modified at begin between by call cascade case check cluster collate
column columns commit constraint create cross cube current cursor cycle database default define delete desc describe
distinct do drop else elseif end enum escape except exception execute exists explain export extract fetch filter first
following for foreign from full function grant group grouping groups having hash ignore ilike immediate in include
index inner insert intersect into is isnull join lateral last lateral like limit load lock loop materialized merge
natural new no not notnull nothing null nulls of offset on only or order others outer over partition pivot
preceding primary procedure qualify range recursive references repeat respect restrict return returning returns
revoke rollback rollup row rows savepoint schema select sequence set similar some stable start struct table
tablesample temp temporary then to transaction trigger truncate unbounded union unique unnest unpivot until update
using vacuum values view volatile when where while window with within without work zone
add after before bernoulli by clone copy cross currval data delete deterministic domain each exclude extension
external generated identity inherits initially instead language leave limit local match minvalue maxvalue
nextval option options owner partitioned policy privileges public replace role rule sample security
serial setof shared statement system tables tablespace temp type unlogged user vacuum varying
";
const FN_KEYWORDS: &str = "if left right replace insert mod";
const TYPES: &str = "
int int64 int8 int16 int32 integer smallint bigint tinyint byteint float float32 float64 real double precision
numeric bignumeric decimal bigdecimal string bytes bool boolean varchar char character text bytea uuid json jsonb
geography geometry serial bigserial smallserial money inet cidr macaddr xml bit varbit oid void any
";
const FN_TYPES: &str = "date time datetime timestamp timestamptz interval array range struct";
const CONSTANTS: &str = "true false null unknown";
const JINJA_KEYWORDS: &str = "
if elif else endif for endfor in not and or is macro endmacro set endset call endcall block endblock include import
from with endwith do raw endraw test endtest materialization endmaterialization as filter endfilter extends ignore
missing context snapshot endsnapshot docs enddocs
";

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}
fn is_ident_char(c: char) -> bool {
    c == '_' || c == '$' || c.is_alphanumeric()
}

impl Lexer<'_> {
    fn push(&mut self, s: usize, e: usize, c: Cat) {
        if e > s {
            self.toks.push((s, e, c));
        }
    }

    fn at(&self, i: usize) -> Option<char> {
        self.t.get(i..)?.chars().next()
    }

    fn starts(&self, i: usize, p: &str) -> bool {
        self.b.get(i..).is_some_and(|r| r.starts_with(p.as_bytes()))
    }

    /// `i` is at a Jinja delimiter that counts as Jinja now.
    fn jinja_here(&self, i: usize) -> bool {
        if self.b[i] != b'{' {
            return false;
        }
        if self.raw {
            return self.endraw_at(i);
        }
        matches!(self.b.get(i + 1), Some(b'{' | b'%' | b'#'))
    }

    fn endraw_at(&self, i: usize) -> bool {
        if !self.starts(i, "{%") {
            return false;
        }
        let mut j = i + 2;
        if matches!(self.b.get(j), Some(b'-' | b'+')) {
            j += 1;
        }
        while matches!(self.b.get(j), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            j += 1;
        }
        self.starts(j, "endraw")
    }

    fn run(&mut self) {
        let n = self.b.len();
        let mut i = 0;
        let mut st = St::Normal;
        while i < n {
            if self.jinja_here(i) {
                i = self.jinja(i);
                continue;
            }
            match st {
                St::Normal => {
                    let (ni, nst) = self.normal(i);
                    i = ni;
                    st = nst;
                }
                St::Str(q, triple, raw) => (i, st) = self.string(i, i, q, triple, raw),
                St::Block | St::Line | St::Tick => (i, st) = self.rest_of(st, i, i),
            }
        }
    }

    /// One SQL token at `i` in the normal state.
    fn normal(&mut self, i: usize) -> (usize, St) {
        let b = self.b;
        let c = self.at(i).unwrap_or(' ');
        let cl = c.len_utf8();
        match c {
            c if c.is_whitespace() => (i + cl, St::Normal),
            '#' => self.rest_of(St::Line, i, i + 1),
            '-' if self.starts(i, "--") => self.rest_of(St::Line, i, i + 2),
            '/' if self.starts(i, "/*") => self.rest_of(St::Block, i, i + 2),
            '`' => self.rest_of(St::Tick, i, i + 1),
            '\'' | '"' => self.open_string(i, i, false),
            '@' => {
                let mut j = i + 1;
                if self.starts(j, "@") {
                    j += 1;
                }
                let e = self.ident_end(j);
                self.push(i, e.max(i + 1), Cat::Variable);
                (e.max(i + 1), St::Normal)
            }
            c if c.is_ascii_digit() || (c == '.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) => {
                let e = self.number_end(i);
                self.push(i, e, Cat::Number);
                (e, St::Normal)
            }
            c if is_ident_start(c) => {
                let e = self.ident_end(i);
                // string prefixes: r'..' b'..' rb'..' br'..' (also with " and triple quotes)
                if e - i <= 2 && matches!(b.get(e), Some(b'\'' | b'"')) {
                    let p = self.t[i..e].to_ascii_lowercase();
                    if matches!(p.as_str(), "r" | "b" | "rb" | "br") {
                        return self.open_string(i, e, p.contains('r'));
                    }
                }
                let cat = self.classify(i, e);
                if let Some(cat) = cat {
                    self.push(i, e, cat);
                }
                (e, St::Normal)
            }
            '=' | '<' | '>' | '!' | '+' | '-' | '*' | '/' | '%' | '|' | '&' | '^' | '~' | ':' | '?' => {
                self.push(i, i + 1, Cat::Operator);
                (i + 1, St::Normal)
            }
            '(' | ')' | '[' | ']' | ',' | ';' | '.' => {
                self.push(i, i + 1, Cat::Punctuation);
                (i + 1, St::Normal)
            }
            _ => (i + cl, St::Normal),
        }
    }

    fn ident_end(&self, mut j: usize) -> usize {
        while let Some(c) = self.at(j).filter(|c| is_ident_char(*c)) {
            j += c.len_utf8();
        }
        j
    }

    fn number_end(&self, i: usize) -> usize {
        let b = self.b;
        let mut j = i;
        if self.starts(i, "0x") || self.starts(i, "0X") {
            j += 2;
            while b.get(j).is_some_and(u8::is_ascii_hexdigit) {
                j += 1;
            }
            return j;
        }
        while b.get(j).is_some_and(u8::is_ascii_digit) {
            j += 1;
        }
        if b.get(j) == Some(&b'.') && b.get(j + 1).is_some_and(u8::is_ascii_digit) || (j > i && b.get(j) == Some(&b'.')) {
            j += 1;
            while b.get(j).is_some_and(u8::is_ascii_digit) {
                j += 1;
            }
        }
        if matches!(b.get(j), Some(b'e' | b'E')) {
            let mut k = j + 1;
            if matches!(b.get(k), Some(b'+' | b'-')) {
                k += 1;
            }
            if b.get(k).is_some_and(u8::is_ascii_digit) {
                while b.get(k).is_some_and(u8::is_ascii_digit) {
                    k += 1;
                }
                j = k;
            }
        }
        j
    }

    /// Next non-blank byte after `j` is `(`.
    fn call_follows(&self, mut j: usize) -> bool {
        while matches!(self.b.get(j), Some(b' ' | b'\t')) {
            j += 1;
        }
        self.b.get(j) == Some(&b'(')
    }

    fn classify(&self, s: usize, e: usize) -> Option<Cat> {
        let w = &self.t[s..e];
        let kind = if w.len() <= 24 && w.is_ascii() { words().get(w.to_ascii_lowercase().as_str()).copied() } else { None };
        let call = self.call_follows(e);
        match kind {
            Some(Word::Keyword) => Some(Cat::Keyword),
            Some(Word::FnKeyword) => Some(if call { Cat::Function } else { Cat::Keyword }),
            Some(Word::Type) => Some(Cat::Type),
            Some(Word::FnType) => Some(if call { Cat::Function } else { Cat::Type }),
            Some(Word::Constant) => Some(Cat::Constant),
            None if call => Some(Cat::Function),
            None => None,
        }
    }

    /// Start of a string whose prefix (if any) begins at `start` and whose quote is at `q`.
    fn open_string(&mut self, start: usize, q: usize, raw: bool) -> (usize, St) {
        let qc = self.b[q];
        let triple = self.b.get(q + 1) == Some(&qc) && self.b.get(q + 2) == Some(&qc);
        self.string(start, q + if triple { 3 } else { 1 }, qc, triple, raw)
    }

    /// Scan string content from `j`; the token run starts at `run`.
    fn string(&mut self, run: usize, mut j: usize, q: u8, triple: bool, raw: bool) -> (usize, St) {
        let n = self.b.len();
        while j < n {
            let c = self.b[j];
            if c == b'{' && self.jinja_here(j) {
                self.push(run, j, Cat::String);
                return (j, St::Str(q, triple, raw));
            }
            if c == b'\\' && !raw {
                j += 1;
                if let Some(ch) = self.at(j).filter(|ch| *ch != '\n') {
                    j += ch.len_utf8();
                }
                continue;
            }
            if c == b'\n' && !triple {
                self.push(run, j, Cat::String);
                return (j, St::Normal);
            }
            if c == q {
                if !triple {
                    self.push(run, j + 1, Cat::String);
                    return (j + 1, St::Normal);
                }
                if self.b.get(j + 1) == Some(&q) && self.b.get(j + 2) == Some(&q) {
                    self.push(run, j + 3, Cat::String);
                    return (j + 3, St::Normal);
                }
            }
            j += self.at(j).map_or(1, char::len_utf8);
        }
        self.push(run, n, Cat::String);
        (n, St::Normal)
    }

    /// Scan the rest of a comment / backtick identifier from `j`; the run starts at `run`.
    fn rest_of(&mut self, st: St, run: usize, mut j: usize) -> (usize, St) {
        let n = self.b.len();
        let cat = if st == St::Tick { Cat::Variable } else { Cat::Comment };
        while j < n {
            let c = self.b[j];
            if c == b'{' && self.jinja_here(j) {
                self.push(run, j, cat);
                return (j, st);
            }
            match (st, c) {
                (St::Line, b'\n') => {
                    self.push(run, j, cat);
                    return (j, St::Normal);
                }
                (St::Tick, b'\n') => {
                    self.push(run, j, cat);
                    return (j, St::Normal);
                }
                (St::Tick, b'`') => {
                    self.push(run, j + 1, cat);
                    return (j + 1, St::Normal);
                }
                (St::Block, b'*') if self.b.get(j + 1) == Some(&b'/') => {
                    self.push(run, j + 2, cat);
                    return (j + 2, St::Normal);
                }
                _ => {}
            }
            j += self.at(j).map_or(1, char::len_utf8);
        }
        self.push(run, n, cat);
        (n, St::Normal)
    }

    // --- Jinja ---------------------------------------------------------------

    /// Lex the Jinja block starting at `i` (`{{`, `{%` or `{#`); returns the position after it.
    fn jinja(&mut self, i: usize) -> usize {
        let n = self.b.len();
        if self.b[i + 1] == b'#' {
            let end = self.t[i + 2..].find("#}").map_or(n, |p| i + 2 + p + 2);
            self.push(i, end, Cat::Comment);
            return end;
        }
        let stmt = self.b[i + 1] == b'%';
        let closer = if stmt { "%}" } else { "}}" };
        let mut j = i + 2;
        if matches!(self.b.get(j), Some(b'-' | b'+')) {
            j += 1;
        }
        self.push(i, j, Cat::Punctuation);
        let mut first = true; // first word of a `{% %}` is the tag name
        let mut after_pipe = false;
        let mut tag = String::new();
        while j < n {
            if self.starts(j, closer) {
                self.push(j, j + 2, Cat::Punctuation);
                j += 2;
                break;
            }
            let c = self.at(j).unwrap_or(' ');
            if matches!(c, '-' | '+') && self.starts(j + 1, closer) {
                self.push(j, j + 3, Cat::Punctuation);
                j += 3;
                break;
            }
            let cl = c.len_utf8();
            match c {
                c if c.is_whitespace() => j += cl,
                '\'' | '"' => {
                    let mut k = j + 1;
                    while k < n && self.b[k] != c as u8 {
                        k += if self.b[k] == b'\\' { 1 + self.at(k + 1).map_or(0, char::len_utf8) } else { self.at(k).map_or(1, char::len_utf8) };
                    }
                    let k = (k + 1).min(n);
                    self.push(j, k, Cat::String);
                    j = k;
                    first = false;
                    after_pipe = false;
                }
                c if c.is_ascii_digit() => {
                    let e = self.number_end(j);
                    self.push(j, e, Cat::Number);
                    j = e;
                    first = false;
                    after_pipe = false;
                }
                c if is_ident_start(c) => {
                    let e = self.ident_end(j);
                    let w = self.t[j..e].to_ascii_lowercase();
                    let cat = if stmt && first {
                        tag = w.clone();
                        Some(Cat::Keyword)
                    } else if after_pipe {
                        Some(Cat::Function)
                    } else {
                        match jinja_words().get(w.as_str()) {
                            Some(Word::Keyword) => Some(Cat::Keyword),
                            Some(_) => Some(Cat::Constant),
                            None if self.call_follows(e) => Some(Cat::Function),
                            None => None,
                        }
                    };
                    if let Some(cat) = cat {
                        self.push(j, e, cat);
                    }
                    j = e;
                    first = false;
                    after_pipe = false;
                }
                '|' => {
                    self.push(j, j + 1, Cat::Operator);
                    j += 1;
                    after_pipe = true;
                }
                '=' | '<' | '>' | '!' | '+' | '-' | '*' | '/' | '%' | '~' | ':' | '&' | '?' => {
                    self.push(j, j + 1, Cat::Operator);
                    j += 1;
                    after_pipe = false;
                }
                '(' | ')' | '[' | ']' | '{' | '}' | ',' | '.' | ';' => {
                    self.push(j, j + 1, Cat::Punctuation);
                    j += 1;
                    after_pipe = false;
                }
                _ => j += cl,
            }
        }
        if stmt {
            match tag.as_str() {
                "raw" => self.raw = true,
                "endraw" => self.raw = false,
                _ => {}
            }
        }
        j.min(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Category of the first occurrence of `needle` (all its bytes must agree).
    fn cat(src: &str, needle: &str) -> Option<Cat> {
        let toks = lex(src);
        let at = src.find(needle).unwrap_or_else(|| panic!("{needle} not in {src}"));
        let of = |b: usize| toks.iter().find(|t| t.0 <= b && b < t.1).map(|t| t.2);
        let c = of(at);
        for b in at..at + needle.len() {
            if src.is_char_boundary(b) {
                assert_eq!(of(b), c, "{needle:?} mixed at byte {b} in {src:?}");
            }
        }
        c
    }

    #[test]
    fn keywords_types_functions_numbers() {
        let s = "SELECT a, count(*) AS n, 1.5e-3, .5, 0xFF, t1 FROM `p-1.ds.t` WHERE x IS NOT NULL;";
        assert_eq!(cat(s, "SELECT"), Some(Cat::Keyword));
        assert_eq!(cat(s, "count"), Some(Cat::Function));
        assert_eq!(cat(s, "AS"), Some(Cat::Keyword));
        assert_eq!(cat(s, "1.5e-3"), Some(Cat::Number));
        assert_eq!(cat(s, ".5"), Some(Cat::Number));
        assert_eq!(cat(s, "0xFF"), Some(Cat::Number));
        assert_eq!(cat(s, "t1"), None);
        assert_eq!(cat(s, "`p-1.ds.t`"), Some(Cat::Variable));
        assert_eq!(cat(s, "NULL"), Some(Cat::Constant));
        assert_eq!(cat(s, "a"), None);
        assert_eq!(cat(s, ";"), Some(Cat::Punctuation));
        assert_eq!(cat("select 1 = 2", "="), Some(Cat::Operator));
        for k in ["select", "Select", "sElEcT"] {
            assert_eq!(cat(k, k), Some(Cat::Keyword));
        }
    }

    #[test]
    fn types_and_function_like_words() {
        let s = "CAST(x AS INT64), ARRAY<STRUCT<a STRING>>, DATE(2020, 1, 1), DATE '2020-01-01', LEFT(s, 1), a LEFT JOIN b, NUMERIC(10, 2)";
        assert_eq!(cat(s, "CAST"), Some(Cat::Function));
        assert_eq!(cat(s, "INT64"), Some(Cat::Type));
        assert_eq!(cat(s, "ARRAY"), Some(Cat::Type));
        assert_eq!(cat(s, "STRUCT"), Some(Cat::Type));
        assert_eq!(cat(s, "STRING"), Some(Cat::Type));
        assert_eq!(cat(s, "DATE"), Some(Cat::Function));
        assert_eq!(cat("LEFT(s, 1)", "LEFT"), Some(Cat::Function));
        assert_eq!(cat("a LEFT JOIN b", "LEFT"), Some(Cat::Keyword));
        assert_eq!(cat("NUMERIC(10, 2)", "NUMERIC"), Some(Cat::Type));
        assert_eq!(cat("x DATE '2020-01-01'", "DATE"), Some(Cat::Type));
    }

    #[test]
    fn comments() {
        let s = "a -- line 'x'\nb # hash\nc /* multi\nline */ d /* open";
        assert_eq!(cat(s, "-- line 'x'"), Some(Cat::Comment));
        assert_eq!(cat(s, "# hash"), Some(Cat::Comment));
        assert_eq!(cat(s, "/* multi\nline */"), Some(Cat::Comment));
        assert_eq!(cat(s, "b"), None);
        assert_eq!(cat(s, "d"), None);
        assert_eq!(cat(s, "/* open"), Some(Cat::Comment));
        assert_eq!(cat("'-- not comment' x", "'-- not comment'"), Some(Cat::String));
        assert_eq!(cat("-- 'not string\nselect", "select"), Some(Cat::Keyword));
        assert_eq!(cat("/* ' */ select", "select"), Some(Cat::Keyword));
        assert_eq!(cat("/* a -- b */ select", "select"), Some(Cat::Keyword));
    }

    #[test]
    fn strings_bigquery() {
        assert_eq!(cat("x = 'it''s'", "'it''s'"), Some(Cat::String));
        assert_eq!(cat("x = \"dq\" y", "\"dq\""), Some(Cat::String));
        assert_eq!(cat(r"x = 'a\'b' y", r"'a\'b'"), Some(Cat::String));
        assert_eq!(cat(r#"x = "a\"b" select"#, "select"), Some(Cat::Keyword));
        // raw: backslash does not escape, so the string ends at the second quote
        assert_eq!(cat(r"x = r'a\' select", "select"), Some(Cat::Keyword));
        assert_eq!(cat(r"x = r'a\'", r"r'a\'"), Some(Cat::String));
        for p in ["b'x'", "rb'x'", "BR'x'", "R\"x\""] {
            assert_eq!(cat(p, p), Some(Cat::String), "{p}");
        }
        assert_eq!(cat("rx'x'", "rx"), None);
        let t = "x = '''a\n'b'\nc''' select";
        assert_eq!(cat(t, "'''a\n'b'\nc'''"), Some(Cat::String));
        assert_eq!(cat(t, "select"), Some(Cat::Keyword));
        let t = "x = \"\"\"a \"q\"\n\"\"\" y";
        assert_eq!(cat(t, "\"\"\"a \"q\"\n\"\"\""), Some(Cat::String));
        assert_eq!(cat("x = '' select", "select"), Some(Cat::Keyword));
        assert_eq!(cat("x = rb'''a\\'''' z", "rb'''a\\''''"), Some(Cat::String));
        // an unterminated single-quoted string ends at the line break
        assert_eq!(cat("x = 'oops\nselect", "select"), Some(Cat::Keyword));
        assert_eq!(cat("x = 'oops\nselect", "'oops"), Some(Cat::String));
        assert_eq!(cat("'日本語' x", "'日本語'"), Some(Cat::String));
        assert_eq!(cat("select @p, @@sys", "@p"), Some(Cat::Variable));
        assert_eq!(cat("select @p, @@sys", "@@sys"), Some(Cat::Variable));
    }

    #[test]
    fn jinja_basics() {
        let s = "select * from {{ ref('orders') | upper }} where x = {{ var(\"a\", 1) }} {%- if is_incremental() -%} and 1 {% endif %}";
        assert_eq!(cat(s, "{{"), Some(Cat::Punctuation));
        assert_eq!(cat(s, "ref"), Some(Cat::Function));
        assert_eq!(cat(s, "'orders'"), Some(Cat::String));
        assert_eq!(cat(s, "upper"), Some(Cat::Function));
        assert_eq!(cat(s, "|"), Some(Cat::Operator));
        assert_eq!(cat(s, "var"), Some(Cat::Function));
        assert_eq!(cat(s, "\"a\""), Some(Cat::String));
        assert_eq!(cat(s, "{%-"), Some(Cat::Punctuation));
        assert_eq!(cat(s, "if"), Some(Cat::Keyword));
        assert_eq!(cat(s, "is_incremental"), Some(Cat::Function));
        assert_eq!(cat(s, "-%}"), Some(Cat::Punctuation));
        assert_eq!(cat(s, "endif"), Some(Cat::Keyword));
        assert_eq!(cat(s, "and"), Some(Cat::Keyword));
        assert_eq!(cat("{{ 12 }}", "12"), Some(Cat::Number));
        assert_eq!(cat("{% for i in range(3) %}", "for"), Some(Cat::Keyword));
        assert_eq!(cat("{% for i in range(3) %}", "in"), Some(Cat::Keyword));
        assert_eq!(cat("{% for i in range(3) %}", "range"), Some(Cat::Function));
        assert_eq!(cat("{% for i in range(3) %}", "i"), None);
        assert_eq!(cat("{% set x = true %}", "true"), Some(Cat::Constant));
        assert_eq!(cat("{% macro name(a) %}", "name"), Some(Cat::Function));
        assert_eq!(cat("{% materialization x, adapter='y' %}", "materialization"), Some(Cat::Keyword));
        assert_eq!(cat("{{ a }}select", "select"), Some(Cat::Keyword));
    }

    #[test]
    fn jinja_inside_sql_strings_comments_and_identifiers() {
        // Jinja wins inside a string; the string resumes afterwards
        let s = "x = 'a {{ var('b') }} c' select";
        assert_eq!(cat(s, "'a "), Some(Cat::String));
        assert_eq!(cat(s, " c'"), Some(Cat::String));
        assert_eq!(cat(s, "var"), Some(Cat::Function));
        assert_eq!(cat(s, "select"), Some(Cat::Keyword));
        let s = "-- see {{ ref('a') }} here\nselect";
        assert_eq!(cat(s, "-- see "), Some(Cat::Comment));
        assert_eq!(cat(s, "ref"), Some(Cat::Function));
        assert_eq!(cat(s, " here"), Some(Cat::Comment));
        assert_eq!(cat(s, "select"), Some(Cat::Keyword));
        let s = "from `{{ target.project }}.ds.t` x";
        assert_eq!(cat(s, "`"), Some(Cat::Variable));
        assert_eq!(cat(s, ".ds.t`"), Some(Cat::Variable));
        assert_eq!(cat(s, "target"), None);
        let s = "/* {{ x }}\n */ select";
        assert_eq!(cat(s, "select"), Some(Cat::Keyword));
        assert_eq!(cat(s, "*/"), Some(Cat::Comment));
        // a `}}` or `%}` inside a Jinja string does not close the block
        assert_eq!(cat("{{ '}}' }} select", "'}}'"), Some(Cat::String));
        assert_eq!(cat("{{ '}}' }} select", "select"), Some(Cat::Keyword));
        // an SQL comment opener inside Jinja is not a comment
        assert_eq!(cat("{{ a -- b }} select", "select"), Some(Cat::Keyword));
    }

    #[test]
    fn jinja_comments_and_nesting() {
        let s = "{# a 'b' -- c\n d #} select";
        assert_eq!(cat(s, "{# a 'b' -- c\n d #}"), Some(Cat::Comment));
        assert_eq!(cat(s, "select"), Some(Cat::Keyword));
        assert_eq!(cat("{#- x -#} select", "{#- x -#}"), Some(Cat::Comment));
        assert_eq!(cat("{{ f(g(1)) }} select", "g"), Some(Cat::Function));
        assert_eq!(cat("{{ f(g(1)) }} select", "select"), Some(Cat::Keyword));
        let s = "{% if a %}{% for x in y %}{{ x }}{% endfor %}{% endif %} select";
        assert_eq!(cat(s, "endfor"), Some(Cat::Keyword));
        assert_eq!(cat(s, "select"), Some(Cat::Keyword));
    }

    #[test]
    fn jinja_raw_block() {
        let s = "{% raw %}select '{{ not jinja }}' {# x #}{% endraw %} select {{ x }}";
        // inside raw: plain SQL, Jinja is inert
        assert_eq!(cat(s, "select"), Some(Cat::Keyword));
        assert_eq!(cat(s, "'{{ not jinja }}'"), Some(Cat::String));
        assert_eq!(cat(s, "{{ not jinja }}"), Some(Cat::String));
        assert_eq!(cat(s, "raw"), Some(Cat::Keyword));
        assert_eq!(cat(s, "endraw"), Some(Cat::Keyword));
        assert_eq!(cat(s, "{{"), Some(Cat::String)); // the first `{{` is inside a string in the raw block
        let tail = &s[s.rfind("{{").unwrap()..];
        assert_eq!(cat(tail, "{{"), Some(Cat::Punctuation));
        let after = s.rfind("select").unwrap();
        assert_eq!(cat(&s[after..], "select"), Some(Cat::Keyword));
        assert_eq!(cat("{%- raw -%} {{ a }} {%- endraw -%}", "a }}"), None);
        // an unterminated raw block stays raw to the end
        assert_eq!(cat("{% raw %} {{ a }} {% x %}", "x"), None);
    }

    #[test]
    fn unterminated_input_terminates() {
        for s in [
            "{{", "{{ x", "{%", "{% if", "{#", "{# x", "{{ 'abc", "{{ \"", "'''abc", "\"\"\"", "/*", "`abc", "x = 'a {{ ", "{{ x -", "{{ x -}",
            "{% raw %}{{", "{% raw", "r'", "@", "{", "{{{{", "}}", "\\", "'\\", "日本{{", "{{ 日本 }}",
        ] {
            let toks = lex(s);
            for w in toks.windows(2) {
                assert!(w[0].1 <= w[1].0, "overlap in {s:?}: {toks:?}");
            }
            assert!(toks.iter().all(|t| t.0 < t.1 && t.1 <= s.len() && s.is_char_boundary(t.0) && s.is_char_boundary(t.1)), "{s:?}");
        }
        assert_eq!(cat("{{ x", "x"), None);
        assert_eq!(cat("{# x", "{# x"), Some(Cat::Comment));
        assert_eq!(cat("{{ 'abc", "'abc"), Some(Cat::String));
        assert!(lex("").is_empty());
    }

    #[test]
    fn non_ascii_is_safe() {
        let s = "select 名前 -- 日本語のコメント\nfrom `プロジェクト.ds` where x = '値' /* ✓ */";
        assert_eq!(cat(s, "-- 日本語のコメント"), Some(Cat::Comment));
        assert_eq!(cat(s, "'値'"), Some(Cat::String));
        assert_eq!(cat(s, "/* ✓ */"), Some(Cat::Comment));
        assert_eq!(cat(s, "名前"), None);
    }

    #[test]
    #[ignore = "timing: cargo test --release lex_one_megabyte -- --ignored --nocapture"]
    fn lex_one_megabyte() {
        let unit = "-- c\nSELECT a, COUNT(*) AS n, 'x\\'y', \"z\", `p.d.t`, 1.5 /* m\nl */ FROM {{ ref('t') }} WHERE x = @p AND y IN (1, 2);\n{% if a %}{# c #}{% endif %}\n";
        let text = unit.repeat(1_048_576 / unit.len() + 1);
        let t = std::time::Instant::now();
        let toks = lex(&text);
        eprintln!("lexed {} bytes into {} tokens in {:?}", text.len(), toks.len(), t.elapsed());
    }
}
