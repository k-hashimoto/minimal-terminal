//! Find / replace model of the editor's inline search bar. Pure logic (no gpui):
//! the `regex` crate does the matching on a cached copy of the buffer text, so
//! it is unit-tested directly.
//!
//! Matches are reported to the editor as char ranges; internally everything is
//! bytes into the cached text. The match *list* (count, "3/12") is capped at
//! `MATCH_LIMIT` so a huge buffer never stalls the UI; highlighting of the
//! visible rows is computed separately (`visible`), so it works past the cap.

use std::ops::Range;

use regex::{Regex, RegexBuilder};

use crate::editing::buffer::Buffer;
use crate::pane::prompt::LineInput;

/// Matches counted/listed at most; more is shown as `1000+`.
pub const MATCH_LIMIT: usize = 1000;
/// Matches highlighted at most per redraw.
const VISIBLE_LIMIT: usize = 2000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Opts {
    /// Case-sensitive (default: insensitive).
    pub case: bool,
    /// The query is a regular expression (`$1` in the replacement).
    pub regex: bool,
    /// Whole words only.
    pub word: bool,
}

/// Compile the query. An empty query is `Ok(None)` (nothing to search).
pub fn compile(query: &str, o: Opts) -> Result<Option<Regex>, String> {
    if query.is_empty() {
        return Ok(None);
    }
    let mut pat = if o.regex { query.to_string() } else { regex::escape(query) };
    if o.word {
        pat = format!(r"\b(?:{pat})\b");
    }
    RegexBuilder::new(&pat)
        .case_insensitive(!o.case)
        .multi_line(true)
        .build()
        .map(Some)
        .map_err(|e| short_error(&e.to_string()))
}

/// The one-line reason out of a (multi-line, pointer-decorated) regex error.
fn short_error(e: &str) -> String {
    e.lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix("error:"))
        .map(|m| m.trim().to_string())
        .unwrap_or_else(|| e.lines().next().unwrap_or("invalid regular expression").trim().to_string())
}

/// First non-empty match starting at or after `from` (byte offset).
pub fn find_at(re: &Regex, text: &str, from: usize) -> Option<Range<usize>> {
    let mut at = from;
    while at <= text.len() {
        let m = re.find_at(text, at)?;
        if m.start() < m.end() {
            return Some(m.range());
        }
        at = next_boundary(text, m.end());
    }
    None
}

/// The byte offset of the char boundary after `p` (or `len + 1` at the end).
fn next_boundary(text: &str, p: usize) -> usize {
    match text[p.min(text.len())..].chars().next() {
        Some(c) => p + c.len_utf8(),
        None => text.len() + 1,
    }
}

/// Last non-empty match that ends at or before `before`.
pub fn find_prev(re: &Regex, text: &str, before: usize) -> Option<Range<usize>> {
    let mut last = None;
    let mut at = 0;
    while let Some(r) = find_at(re, text, at) {
        if r.end > before {
            break;
        }
        at = r.end;
        last = Some(r);
    }
    last
}

/// Non-empty matches starting within `a..b` (bytes), at most `VISIBLE_LIMIT`.
pub fn visible(re: &Regex, text: &str, a: usize, b: usize) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = a.min(text.len());
    while out.len() < VISIBLE_LIMIT {
        let Some(r) = find_at(re, text, at) else { break };
        if r.start >= b {
            break;
        }
        at = r.end;
        out.push(r);
    }
    out
}

/// Up to `limit` matches from the start, and whether there were more.
pub fn list(re: &Regex, text: &str, limit: usize) -> (Vec<Range<usize>>, bool) {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(r) = find_at(re, text, at) {
        if out.len() >= limit {
            return (out, true);
        }
        at = r.end;
        out.push(r);
    }
    (out, false)
}

/// Turn `\n`, `\t` and `\\` in a regex-mode replacement into the characters.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(o) => {
                out.push('\\');
                out.push(o);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// The replacement text for the match `m`: literal in plain mode; in regex mode
/// `$1` / `${name}` expand to the captures (`$$` = `$`, `\n` `\t` escapes).
pub fn replacement_for(re: &Regex, text: &str, m: &Range<usize>, repl: &str, o: Opts) -> String {
    if !o.regex {
        return repl.to_string();
    }
    let mut out = String::new();
    match re.captures_at(text, m.start).filter(|c| c.get(0).is_some_and(|g| g.range() == *m)) {
        Some(c) => c.expand(&unescape(repl), &mut out),
        None => out.push_str(&unescape(repl)),
    }
    out
}

/// Which input of the bar has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Find,
    Replace,
}

/// Search bar state: inputs, toggles and the cached matches.
pub struct SearchModel {
    pub open: bool,
    pub show_replace: bool,
    /// `Some` = the bar has the keyboard (typing goes to this input).
    pub field: Option<Field>,
    pub find: LineInput,
    pub replace: LineInput,
    pub opts: Opts,
    /// Where incremental search starts (char index): the cursor when the bar
    /// opened / the last explicit jump.
    pub origin: usize,
    pub error: Option<String>,
    re: Option<Regex>,
    key: (String, Opts),
    text: String,
    text_rev: Option<u64>,
    /// Char ranges of the first `MATCH_LIMIT` matches.
    matches: Vec<Range<usize>>,
    pub truncated: bool,
}

impl Default for SearchModel {
    fn default() -> Self {
        Self {
            open: false,
            show_replace: false,
            field: None,
            find: LineInput::new(),
            replace: LineInput::new(),
            opts: Opts::default(),
            origin: 0,
            error: None,
            re: None,
            key: (String::new(), Opts::default()),
            text: String::new(),
            text_rev: None,
            matches: Vec::new(),
            truncated: false,
        }
    }
}

impl SearchModel {
    /// Bring the compiled regex, the cached text and the match list up to date
    /// with the query, the options and the buffer. Cheap when nothing changed.
    pub fn refresh(&mut self, buf: &Buffer) {
        if !self.open {
            return;
        }
        let q = self.find.text();
        let key_changed = self.key.0 != q || self.key.1 != self.opts;
        let text_changed = self.text_rev != Some(buf.revision());
        if !key_changed && !text_changed {
            return;
        }
        if key_changed {
            match compile(&q, self.opts) {
                Ok(re) => (self.re, self.error) = (re, None),
                Err(e) => (self.re, self.error) = (None, Some(e)),
            }
            self.key = (q, self.opts);
        }
        if text_changed {
            self.text = buf.contents();
            self.text_rev = Some(buf.revision());
        }
        match &self.re {
            Some(re) => {
                let (m, t) = list(re, &self.text, MATCH_LIMIT);
                self.matches = m.into_iter().map(|r| buf.byte_to_char(r.start)..buf.byte_to_char(r.end)).collect();
                self.truncated = t;
            }
            None => (self.matches, self.truncated) = (Vec::new(), false),
        }
    }

    pub fn has_query(&self) -> bool {
        self.re.is_some()
    }

    /// Number of listed matches (see `truncated`).
    pub fn total(&self) -> usize {
        self.matches.len()
    }

    /// 1-based index of the match that is exactly the selection.
    pub fn current_index(&self, sel: &Range<usize>) -> Option<usize> {
        self.matches.binary_search_by_key(&sel.start, |m| m.start).ok().filter(|&i| self.matches[i].end == sel.end).map(|i| i + 1)
    }

    /// "3/12", "12 results", "No results", "1000+" ...
    pub fn count_label(&self, sel: &Range<usize>) -> String {
        if let Some(e) = &self.error {
            return e.clone();
        }
        if self.re.is_none() {
            return String::new();
        }
        let plus = if self.truncated { "+" } else { "" };
        match (self.total(), self.current_index(sel)) {
            (0, _) => "No results".into(),
            (n, Some(i)) => format!("{i}/{n}{plus}"),
            (n, None) => format!("?/{n}{plus}"),
        }
    }

    /// Matches overlapping the char range `a..b`, as char ranges (for highlighting).
    pub fn visible(&self, buf: &Buffer, a: usize, b: usize) -> Vec<Range<usize>> {
        let Some(re) = &self.re else { return Vec::new() };
        if self.text_rev != Some(buf.revision()) {
            return Vec::new();
        }
        // Start a little early so a match that straddles `a` is included.
        let (ba, bb) = (buf.char_to_byte(a), buf.char_to_byte(b));
        let from = ba.saturating_sub(256);
        let from = (0..=from).rev().find(|&i| self.text.is_char_boundary(i)).unwrap_or(0);
        visible(re, &self.text, from, bb)
            .into_iter()
            .map(|r| buf.byte_to_char(r.start)..buf.byte_to_char(r.end))
            .filter(|r| r.end > a && r.start < b)
            .collect()
    }

    /// Select the first match at or after char `from` (wrapping). Returns whether one exists.
    pub fn select_from(&mut self, buf: &mut Buffer, from: usize) -> bool {
        self.refresh(buf);
        let Some(re) = &self.re else { return false };
        let at = buf.char_to_byte(from);
        let Some(r) = find_at(re, &self.text, at).or_else(|| find_at(re, &self.text, 0)) else { return false };
        buf.select(buf.byte_to_char(r.start), buf.byte_to_char(r.end));
        true
    }

    /// Next match after the selection (wrapping).
    pub fn next(&mut self, buf: &mut Buffer) -> bool {
        let from = buf.sel_range().end;
        let ok = self.select_from(buf, from);
        self.origin = buf.sel_range().start;
        ok
    }

    /// Previous match before the selection (wrapping).
    pub fn prev(&mut self, buf: &mut Buffer) -> bool {
        self.refresh(buf);
        let Some(re) = &self.re else { return false };
        let before = buf.char_to_byte(buf.sel_range().start);
        let Some(r) = find_prev(re, &self.text, before).or_else(|| find_prev(re, &self.text, self.text.len())) else {
            return false;
        };
        buf.select(buf.byte_to_char(r.start), buf.byte_to_char(r.end));
        self.origin = buf.sel_range().start;
        true
    }

    /// Replace the current match (the selection, when it is a match) and move to
    /// the next one. With nothing selected as a match this only moves to the next.
    /// Returns whether a replacement was made.
    pub fn replace_current(&mut self, buf: &mut Buffer) -> bool {
        self.refresh(buf);
        let Some(re) = self.re.clone() else { return false };
        let sel = buf.sel_range();
        let (a, b) = (buf.char_to_byte(sel.start), buf.char_to_byte(sel.end));
        let is_match = !sel.is_empty() && find_at(&re, &self.text, a).is_some_and(|m| m == (a..b));
        if !is_match {
            self.next(buf);
            return false;
        }
        let repl = replacement_for(&re, &self.text, &(a..b), &self.replace.text(), self.opts);
        buf.replace_range(sel, &repl);
        self.next(buf);
        true
    }

    /// Replace every match in one undo group. Returns how many were replaced.
    pub fn replace_all(&mut self, buf: &mut Buffer) -> usize {
        self.refresh(buf);
        let Some(re) = self.re.clone() else { return 0 };
        let repl = self.replace.text();
        let mut edits = Vec::new();
        let mut at = 0;
        while let Some(m) = find_at(&re, &self.text, at) {
            at = m.end;
            let r = replacement_for(&re, &self.text, &m, &repl, self.opts);
            edits.push((buf.byte_to_char(m.start)..buf.byte_to_char(m.end), r));
        }
        let n = edits.len();
        buf.replace_many(edits);
        self.refresh(buf);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(q: &str, o: Opts) -> SearchModel {
        let mut m = SearchModel { open: true, opts: o, ..Default::default() };
        m.find.insert(q);
        m
    }

    #[test]
    fn case_sensitivity_and_plain_text_is_escaped() {
        let b = Buffer::from_text("Foo foo FOO f.o");
        let mut m = model("foo", Opts::default());
        m.refresh(&b);
        assert_eq!(m.total(), 3); // insensitive by default
        m.opts.case = true;
        m.refresh(&b);
        assert_eq!(m.total(), 1);
        let mut m = model("f.o", Opts::default());
        m.refresh(&b);
        assert_eq!(m.total(), 1); // '.' is literal outside regex mode
        m.opts.regex = true;
        m.refresh(&b);
        assert_eq!(m.total(), 4);
    }

    #[test]
    fn whole_word_option() {
        let b = Buffer::from_text("cat concat cat_x cat");
        let mut m = model("cat", Opts::default());
        m.refresh(&b);
        assert_eq!(m.total(), 4);
        m.opts.word = true;
        m.refresh(&b);
        assert_eq!(m.matches, vec![0..3, 17..20]);
    }

    #[test]
    fn invalid_regex_reports_error_and_finds_nothing() {
        let mut b = Buffer::from_text("a(b");
        let mut m = model("(", Opts { regex: true, ..Default::default() });
        m.refresh(&b);
        assert!(m.error.is_some() && !m.has_query());
        assert_eq!(m.total(), 0);
        assert!(!m.next(&mut b));
        assert!(!m.error.as_deref().unwrap().contains('\n'));
        assert_eq!(m.count_label(&(0..0)), m.error.clone().unwrap());
        // a valid query recovers
        m.opts.regex = false;
        m.refresh(&b);
        assert!(m.error.is_none());
        assert_eq!(m.total(), 1);
    }

    #[test]
    fn next_prev_wrap_and_labels() {
        let mut b = Buffer::from_text("x a x b x");
        let mut m = model("x", Opts::default());
        m.refresh(&b);
        assert_eq!(m.count_label(&b.sel_range()), "?/3");
        assert!(m.next(&mut b));
        assert_eq!(b.sel_range(), 0..1);
        assert_eq!(m.count_label(&b.sel_range()), "1/3");
        m.next(&mut b);
        assert_eq!(b.sel_range(), 4..5);
        m.next(&mut b);
        m.next(&mut b); // wraps
        assert_eq!(b.sel_range(), 0..1);
        m.prev(&mut b); // wraps backwards
        assert_eq!(b.sel_range(), 8..9);
        m.prev(&mut b);
        assert_eq!(b.sel_range(), 4..5);
        assert_eq!(m.count_label(&b.sel_range()), "2/3");
        let m2 = model("zzz", Opts::default());
        let mut m2 = m2;
        m2.refresh(&b);
        assert_eq!(m2.count_label(&(0..0)), "No results");
    }

    #[test]
    fn matches_follow_buffer_edits() {
        let mut b = Buffer::from_text("ab ab");
        let mut m = model("ab", Opts::default());
        m.refresh(&b);
        assert_eq!(m.total(), 2);
        b.move_doc_end(false);
        b.insert_text(" ab");
        m.refresh(&b);
        assert_eq!(m.total(), 3);
        assert_eq!(m.matches[2], 6..8);
        b.undo();
        m.refresh(&b);
        assert_eq!(m.total(), 2);
    }

    #[test]
    fn multibyte_positions_are_char_indices() {
        let mut b = Buffer::from_text("日本語 日本");
        let mut m = model("日本", Opts::default());
        m.refresh(&b);
        assert_eq!(m.matches, vec![0..2, 4..6]);
        m.next(&mut b);
        m.next(&mut b);
        assert_eq!(b.sel_range(), 4..6);
        assert_eq!(m.visible(&b, 3, 10), vec![4..6]);
    }

    #[test]
    fn match_list_is_capped() {
        let b = Buffer::from_text(&"a ".repeat(MATCH_LIMIT + 50));
        let mut m = model("a", Opts::default());
        m.refresh(&b);
        assert_eq!((m.total(), m.truncated), (MATCH_LIMIT, true));
        assert_eq!(m.count_label(&(0..1)), format!("1/{MATCH_LIMIT}+"));
        // highlighting still works past the cap
        let far = b.len_chars() - 10;
        assert!(!m.visible(&b, far, b.len_chars()).is_empty());
    }

    #[test]
    fn empty_matches_are_skipped() {
        let b = Buffer::from_text("abc\n\nabc");
        let mut m = model("^", Opts { regex: true, ..Default::default() });
        m.refresh(&b);
        assert_eq!(m.total(), 0);
        let mut m = model("x*", Opts { regex: true, ..Default::default() });
        m.refresh(&b);
        assert_eq!(m.total(), 0);
    }

    #[test]
    fn replace_current_advances_and_is_one_undo_each() {
        let mut b = Buffer::from_text("foo bar foo");
        let mut m = model("foo", Opts::default());
        m.replace.insert("quux");
        m.refresh(&b);
        // nothing selected as a match: only moves to the first one
        assert!(!m.replace_current(&mut b));
        assert_eq!(b.sel_range(), 0..3);
        assert!(m.replace_current(&mut b));
        assert_eq!(b.text(), "quux bar foo");
        assert_eq!(b.sel_range(), 9..12); // moved on to the next match
        assert!(m.replace_current(&mut b));
        assert_eq!(b.text(), "quux bar quux");
        b.undo();
        assert_eq!(b.text(), "quux bar foo");
        b.undo();
        assert_eq!(b.text(), "foo bar foo");
    }

    #[test]
    fn replace_all_is_a_single_undo_group() {
        let mut b = Buffer::from_text("a1 a2\na3");
        let mut m = model("a", Opts::default());
        m.replace.insert("bb");
        assert_eq!(m.replace_all(&mut b), 3);
        assert_eq!(b.text(), "bb1 bb2\nbb3");
        assert!(b.is_dirty());
        assert!(b.undo());
        assert_eq!(b.text(), "a1 a2\na3");
        assert!(!b.undo()); // nothing else was recorded
        assert!(b.redo());
        assert_eq!(b.text(), "bb1 bb2\nbb3");
        // matches refreshed after the replacement
        assert_eq!(m.total(), 0);
        // replacing with a shorter/empty text and multibyte
        let mut b = Buffer::from_text("日a日a");
        let mut m = model("a", Opts::default());
        assert_eq!(m.replace_all(&mut b), 2);
        assert_eq!(b.text(), "日日");
        b.undo();
        assert_eq!(b.text(), "日a日a");
    }

    #[test]
    fn replace_all_past_the_display_cap_replaces_everything() {
        let n = MATCH_LIMIT + 20;
        let mut b = Buffer::from_text(&"x ".repeat(n));
        let mut m = model("x", Opts::default());
        m.replace.insert("yy");
        assert_eq!(m.replace_all(&mut b), n);
        assert_eq!(b.text(), "yy ".repeat(n).trim_end_matches(' ').to_string() + " ");
    }

    #[test]
    fn regex_replacement_expands_captures() {
        let mut b = Buffer::from_text("john smith\nada lovelace");
        let o = Opts { regex: true, case: true, ..Default::default() };
        let mut m = model(r"(\w+) (\w+)", o);
        m.replace.insert("$2, $1");
        assert_eq!(m.replace_all(&mut b), 2);
        assert_eq!(b.text(), "smith, john\nlovelace, ada");
        b.undo();
        assert_eq!(b.text(), "john smith\nada lovelace");
        // single replace expands too; \n becomes a newline; $$ is a literal $
        let mut m = model(r"(\w+) (\w+)", o);
        m.replace.insert(r"$1\n$$$2");
        m.refresh(&b);
        m.next(&mut b);
        assert!(m.replace_current(&mut b));
        assert_eq!(b.line_text(0), "john");
        assert_eq!(b.line_text(1), "$smith");
        // plain mode keeps `$1` literal
        let mut b = Buffer::from_text("a b");
        let mut m = model("a", Opts::default());
        m.replace.insert("$1");
        m.replace_all(&mut b);
        assert_eq!(b.text(), "$1 b");
    }

    #[test]
    fn replace_keeps_dirty_and_save_point_semantics() {
        let mut b = Buffer::from_text("a a");
        b.mark_saved();
        let mut m = model("a", Opts::default());
        m.replace.insert("b");
        m.replace_all(&mut b);
        assert!(b.is_dirty());
        b.undo();
        assert!(!b.is_dirty());
    }

    #[test]
    fn edits_are_logged_for_the_highlighter() {
        let mut b = Buffer::from_text("a\nbc");
        b.take_edits();
        b.set_cursor(2, false);
        b.insert_text("x\n");
        let e = b.take_edits();
        assert_eq!(e.len(), 1);
        assert_eq!((e[0].start_byte, e[0].old_end_byte, e[0].new_end_byte), (2, 2, 4));
        assert_eq!((e[0].start, e[0].new_end), ((1, 0), (2, 0)));
        b.undo();
        let e = b.take_edits();
        assert_eq!((e[0].start_byte, e[0].old_end_byte, e[0].new_end_byte), (2, 4, 2));
        assert_eq!((e[0].old_end, e[0].new_end), ((2, 0), (1, 0)));
    }
}
