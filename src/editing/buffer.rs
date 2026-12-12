//! Text buffer of the built-in editor: rope text, cursor/selection, undo/redo,
//! line-ending detection and display-column helpers. Pure logic (no gpui), so it
//! is unit-tested directly.
//!
//! Positions are char indices into the rope. Text is stored with `\n` only; CRLF
//! files are normalized on load and converted back on save (`Eol`).

use std::ops::Range;

use ropey::Rope;

use crate::editing::syntax::CommentStyle;
use crate::pane::terminal::char_cols;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eol {
    Lf,
    Crlf,
}

impl Eol {
    pub fn label(self) -> &'static str {
        match self {
            Eol::Lf => "LF",
            Eol::Crlf => "CRLF",
        }
    }
}

/// How an edit may be merged into the previous undo group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Typing,
    Backspace,
    Delete,
    /// Never merged (newline, paste, selection replace, ...).
    Other,
}

#[derive(Clone, Debug)]
struct Edit {
    pos: usize,
    removed: String,
    inserted: String,
}

/// One rope mutation in the units tree-sitter's `InputEdit` wants (bytes and
/// (row, byte column) points), logged for the syntax highlighter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
    pub start: (usize, usize),
    pub old_end: (usize, usize),
    pub new_end: (usize, usize),
}

/// (row, byte column) after `text` starts at `from`.
fn advance_point(from: (usize, usize), text: &str) -> (usize, usize) {
    match text.rfind('\n') {
        Some(i) => (from.0 + text.matches('\n').count(), text.len() - i - 1),
        None => (from.0, from.1 + text.len()),
    }
}

#[derive(Clone, Debug)]
struct Group {
    edits: Vec<Edit>,
    /// (anchor, cursor) before the first edit / after the last edit.
    before: (usize, usize),
    after: (usize, usize),
}

pub struct Buffer {
    rope: Rope,
    anchor: usize,
    cursor: usize,
    /// Display column kept across consecutive vertical moves.
    desired: Option<usize>,
    undo: Vec<Group>,
    redo: Vec<Group>,
    /// `undo.len()` at the last save; `None` = the saved state is unreachable.
    save_point: Option<usize>,
    last: Option<Kind>,
    pub eol: Eol,
    pub bom: bool,
    /// Bumped by every text mutation (search / highlight caches key on it).
    revision: u64,
    /// Mutations not yet consumed by the syntax highlighter.
    pending: Vec<TextEdit>,
}

// ---------------------------------------------------------------------------
// Decoding / encoding
// ---------------------------------------------------------------------------

/// UTF-8 only. Invalid bytes are an error (the file is not opened).
pub fn decode(bytes: &[u8]) -> Result<Buffer, String> {
    let s = std::str::from_utf8(bytes)
        .map_err(|e| format!("not valid UTF-8 (invalid byte at offset {})", e.valid_up_to()))?;
    Ok(Buffer::from_text(s))
}

pub fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

impl Buffer {
    pub fn from_text(s: &str) -> Self {
        let (s, bom) = match s.strip_prefix('\u{feff}') {
            Some(r) => (r, true),
            None => (s, false),
        };
        let crlf = s.matches("\r\n").count();
        let lf = s.matches('\n').count() - crlf;
        // Mixed endings are normalized to the majority one on save.
        let eol = if crlf > 0 && crlf >= lf { Eol::Crlf } else { Eol::Lf };
        let text = if crlf > 0 { s.replace("\r\n", "\n") } else { s.to_string() };
        Buffer {
            rope: Rope::from_str(&text),
            anchor: 0,
            cursor: 0,
            desired: None,
            undo: Vec::new(),
            redo: Vec::new(),
            save_point: Some(0),
            last: None,
            eol,
            bom,
            revision: 0,
            pending: Vec::new(),
        }
    }

    /// File contents to write: original line endings and BOM restored.
    pub fn to_file_string(&self) -> String {
        let mut s = String::new();
        if self.bom {
            s.push('\u{feff}');
        }
        let t = self.rope.to_string();
        match self.eol {
            Eol::Lf => s.push_str(&t),
            Eol::Crlf => s.push_str(&t.replace('\n', "\r\n")),
        }
        s
    }

    #[cfg(test)]
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// The whole text (LF line breaks).
    pub fn contents(&self) -> String {
        self.rope.to_string()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Take the mutation log since the last call.
    pub fn take_edits(&mut self) -> Vec<TextEdit> {
        std::mem::take(&mut self.pending)
    }

    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn char_to_byte(&self, c: usize) -> usize {
        self.rope.char_to_byte(c.min(self.len_chars()))
    }

    pub fn byte_to_char(&self, b: usize) -> usize {
        self.rope.byte_to_char(b.min(self.len_bytes()))
    }

    /// The bytes from `byte` to the end of the rope chunk holding it (empty at the end).
    pub fn chunk_from_byte(&self, byte: usize) -> &[u8] {
        if byte >= self.len_bytes() {
            return &[];
        }
        let (chunk, start, _, _) = self.rope.chunk_at_byte(byte);
        &chunk.as_bytes()[byte - start..]
    }

    /// The chunks of the byte range (for tree-sitter predicate text).
    pub fn byte_chunks(&self, r: Range<usize>) -> impl Iterator<Item = &[u8]> {
        let n = self.len_bytes();
        self.rope.byte_slice(r.start.min(n)..r.end.min(n)).chunks().map(str::as_bytes)
    }

    // --- state ------------------------------------------------------------

    pub fn is_dirty(&self) -> bool {
        self.save_point != Some(self.undo.len())
    }

    pub fn mark_saved(&mut self) {
        self.save_point = Some(self.undo.len());
        self.last = None;
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn sel_range(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.cursor
    }

    pub fn selected_text(&self) -> Option<String> {
        self.has_selection().then(|| self.rope.slice(self.sel_range()).to_string())
    }

    // --- lines ------------------------------------------------------------

    /// Number of lines (a trailing newline yields a final empty line).
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.rope.line_to_char(line.min(self.line_count() - 1))
    }

    /// Chars in the line, excluding the newline.
    pub fn line_len(&self, line: usize) -> usize {
        let l = self.rope.line(line.min(self.line_count() - 1));
        let n = l.len_chars();
        if n > 0 && l.char(n - 1) == '\n' { n - 1 } else { n }
    }

    pub fn line_text(&self, line: usize) -> String {
        let l = self.rope.line(line.min(self.line_count() - 1));
        let n = self.line_len(line);
        l.slice(..n).to_string()
    }

    /// (line, char column) of `pos`.
    pub fn line_col(&self, pos: usize) -> (usize, usize) {
        let pos = pos.min(self.len_chars());
        let line = self.rope.char_to_line(pos);
        (line, pos - self.rope.line_to_char(line))
    }

    fn char_at(&self, pos: usize) -> char {
        self.rope.char(pos)
    }

    /// Put the cursor at the start of the 1-based `line` (clamped to the last line).
    pub fn goto_line(&mut self, line: usize) {
        let pos = self.line_start(line.saturating_sub(1));
        self.set_cursor(pos, false);
    }

    // --- cursor movement ---------------------------------------------------

    pub fn set_cursor(&mut self, pos: usize, extend: bool) {
        self.cursor = pos.min(self.len_chars());
        if !extend {
            self.anchor = self.cursor;
        }
        self.desired = None;
        self.last = None;
    }

    pub fn select(&mut self, anchor: usize, cursor: usize) {
        let n = self.len_chars();
        self.anchor = anchor.min(n);
        self.cursor = cursor.min(n);
        self.desired = None;
        self.last = None;
    }

    pub fn select_all(&mut self) {
        self.select(0, self.len_chars());
    }

    pub fn move_left(&mut self, extend: bool) {
        if !extend && self.has_selection() {
            self.set_cursor(self.sel_range().start, false);
        } else if self.cursor > 0 {
            self.set_cursor(self.cursor - 1, extend);
        }
    }

    pub fn move_right(&mut self, extend: bool) {
        if !extend && self.has_selection() {
            self.set_cursor(self.sel_range().end, false);
        } else if self.cursor < self.len_chars() {
            self.set_cursor(self.cursor + 1, extend);
        }
    }

    pub fn move_line_start(&mut self, extend: bool) {
        let (l, _) = self.line_col(self.cursor);
        self.set_cursor(self.line_start(l), extend);
    }

    pub fn move_line_end(&mut self, extend: bool) {
        let (l, _) = self.line_col(self.cursor);
        self.set_cursor(self.line_start(l) + self.line_len(l), extend);
    }

    pub fn move_doc_start(&mut self, extend: bool) {
        self.set_cursor(0, extend);
    }

    pub fn move_doc_end(&mut self, extend: bool) {
        self.set_cursor(self.len_chars(), extend);
    }

    pub fn move_word_left(&mut self, extend: bool) {
        self.set_cursor(self.word_left(self.cursor), extend);
    }

    pub fn move_word_right(&mut self, extend: bool) {
        self.set_cursor(self.word_right(self.cursor), extend);
    }

    fn is_blank_line(&self, l: usize) -> bool {
        self.line_text(l).chars().all(char::is_whitespace)
    }

    /// Jump to the previous blank line (paragraph boundary), or the document start.
    pub fn move_paragraph_up(&mut self, extend: bool) {
        let (mut l, _) = self.line_col(self.cursor);
        while l > 0 && self.is_blank_line(l) && self.is_blank_line(l - 1) {
            l -= 1;
        }
        let mut pos = 0;
        while l > 0 {
            l -= 1;
            if self.is_blank_line(l) {
                pos = self.line_start(l);
                break;
            }
        }
        self.set_cursor(pos, extend);
    }

    /// Jump to the next blank line (paragraph boundary), or the document end.
    pub fn move_paragraph_down(&mut self, extend: bool) {
        let (mut l, _) = self.line_col(self.cursor);
        let last = self.line_count() - 1;
        while l < last && self.is_blank_line(l) && self.is_blank_line(l + 1) {
            l += 1;
        }
        let mut pos = self.len_chars();
        while l < last {
            l += 1;
            if self.is_blank_line(l) {
                pos = self.line_start(l);
                break;
            }
        }
        self.set_cursor(pos, extend);
    }

    /// Move by `delta` lines keeping the display column. Past the first/last
    /// line the cursor goes to the start/end of the document.
    pub fn move_vertical(&mut self, delta: isize, tab: usize, extend: bool) {
        let (line, ch) = self.line_col(self.cursor);
        let desired = match self.desired {
            Some(d) => d,
            None => col_of(&self.line_text(line), ch, tab),
        };
        let target = line as isize + delta;
        let pos = if target < 0 {
            0
        } else if target as usize >= self.line_count() {
            self.len_chars()
        } else {
            let t = target as usize;
            self.line_start(t) + char_at_col(&self.line_text(t), desired as f32, tab)
        };
        self.set_cursor(pos, extend);
        self.desired = Some(desired);
    }

    fn word_left(&self, pos: usize) -> usize {
        let mut p = pos;
        while p > 0 && class(self.char_at(p - 1)) == 0 {
            p -= 1;
        }
        if p > 0 {
            let c = class(self.char_at(p - 1));
            while p > 0 && class(self.char_at(p - 1)) == c {
                p -= 1;
            }
        }
        p
    }

    fn word_right(&self, pos: usize) -> usize {
        let n = self.len_chars();
        let mut p = pos;
        while p < n && class(self.char_at(p)) == 0 {
            p += 1;
        }
        if p < n {
            let c = class(self.char_at(p));
            while p < n && class(self.char_at(p)) == c {
                p += 1;
            }
        }
        p
    }

    /// Word (or run of same-class chars) around `pos`, not crossing a newline.
    pub fn word_range_at(&self, pos: usize) -> Range<usize> {
        let n = self.len_chars();
        let pos = pos.min(n);
        let on = |p: usize| p < n && self.char_at(p) != '\n';
        let probe = if on(pos) {
            pos
        } else if pos > 0 && on(pos - 1) {
            pos - 1
        } else {
            return pos..pos;
        };
        let c = class(self.char_at(probe));
        let (mut a, mut b) = (probe, probe + 1);
        while a > 0 && on(a - 1) && class(self.char_at(a - 1)) == c {
            a -= 1;
        }
        while on(b) && class(self.char_at(b)) == c {
            b += 1;
        }
        a..b
    }

    /// The whole line around `pos` including its newline.
    pub fn line_range_at(&self, pos: usize) -> Range<usize> {
        let (l, _) = self.line_col(pos);
        let a = self.line_start(l);
        let b = if l + 1 < self.line_count() { self.line_start(l + 1) } else { self.len_chars() };
        a..b
    }

    // --- editing -----------------------------------------------------------

    /// Replace `removed` (the current text at `pos`) with `inserted` in the rope and
    /// log it for the highlighter. All text mutations go through here.
    fn splice(&mut self, pos: usize, removed: &str, inserted: &str) {
        let start_byte = self.rope.char_to_byte(pos);
        let row = self.rope.char_to_line(pos);
        let start = (row, start_byte - self.rope.line_to_byte(row));
        let n = removed.chars().count();
        if n > 0 {
            self.rope.remove(pos..pos + n);
        }
        if !inserted.is_empty() {
            self.rope.insert(pos, inserted);
        }
        self.revision += 1;
        self.pending.push(TextEdit {
            start_byte,
            old_end_byte: start_byte + removed.len(),
            new_end_byte: start_byte + inserted.len(),
            start,
            old_end: advance_point(start, removed),
            new_end: advance_point(start, inserted),
        });
    }

    /// Replace `range` with `text`; the cursor ends after the inserted text.
    fn replace(&mut self, range: Range<usize>, text: &str, kind: Kind) {
        let removed = if range.is_empty() { String::new() } else { self.rope.slice(range.clone()).to_string() };
        if removed.is_empty() && text.is_empty() {
            return;
        }
        let before = (self.anchor, self.cursor);
        self.splice(range.start, &removed, text);
        let p = range.start + text.chars().count();
        self.anchor = p;
        self.cursor = p;
        self.desired = None;
        self.record(Edit { pos: range.start, removed, inserted: text.to_string() }, before, kind);
    }

    /// Replace a char range as its own undo group (search "replace").
    pub fn replace_range(&mut self, range: Range<usize>, text: &str) {
        self.replace(range, text, Kind::Other);
    }

    /// Many replacements (ascending, non-overlapping char ranges) as ONE undo
    /// group (replace all). The cursor goes to the start of the first one.
    pub fn replace_many(&mut self, edits: Vec<(Range<usize>, String)>) {
        if edits.is_empty() {
            return;
        }
        let before = (self.anchor, self.cursor);
        let first = edits[0].0.start;
        let mut group = Vec::with_capacity(edits.len());
        // Back to front, so earlier positions stay valid while applying.
        for (r, text) in edits.into_iter().rev() {
            let removed = if r.is_empty() { String::new() } else { self.rope.slice(r.clone()).to_string() };
            self.splice(r.start, &removed, &text);
            group.push(Edit { pos: r.start, removed, inserted: text });
        }
        self.anchor = first;
        self.cursor = first;
        self.desired = None;
        self.redo.clear();
        if self.save_point.is_some_and(|s| s > self.undo.len()) {
            self.save_point = None;
        }
        self.undo.push(Group { edits: group, before, after: (first, first) });
        self.last = None;
    }

    fn record(&mut self, edit: Edit, before: (usize, usize), kind: Kind) {
        self.redo.clear();
        if self.save_point.is_some_and(|s| s > self.undo.len()) {
            self.save_point = None; // the saved state was on the discarded redo branch
        }
        let after = (self.cursor, self.cursor);
        let merge = kind != Kind::Other
            && self.last == Some(kind)
            && self.save_point != Some(self.undo.len())
            && self.undo.last().is_some_and(|g| g.after == before && !breaks_typing(g, &edit, kind));
        if merge {
            let g = self.undo.last_mut().unwrap();
            g.edits.push(edit);
            g.after = after;
        } else {
            self.undo.push(Group { edits: vec![edit], before, after });
        }
        self.last = (kind != Kind::Other).then_some(kind);
    }

    /// Insert text at the cursor, replacing the selection. `\r\n` / `\r` become `\n`.
    pub fn insert_text(&mut self, text: &str) {
        let text = normalize_newlines(text);
        if text.is_empty() {
            return;
        }
        let single = {
            let mut it = text.chars();
            matches!((it.next(), it.next()), (Some(c), None) if c != '\n')
        };
        let kind = if single && !self.has_selection() { Kind::Typing } else { Kind::Other };
        let r = self.sel_range();
        self.replace(r, &text, kind);
    }

    /// Tab key: spaces up to the next tab stop, or a tab character.
    pub fn insert_tab(&mut self, tab: usize, spaces: bool) {
        if !spaces {
            self.insert_text("\t");
            return;
        }
        let start = self.sel_range().start;
        let (l, ch) = self.line_col(start);
        let col = col_of(&self.line_text(l), ch, tab);
        self.insert_text(&" ".repeat(tab - col % tab));
    }

    /// The selection covers a line break (Tab then indents lines instead of replacing it).
    pub fn selection_spans_lines(&self) -> bool {
        let r = self.sel_range();
        self.line_col(r.start).0 != self.line_col(r.end).0
    }

    /// Indent every line touched by the selection (blank lines are left alone) as ONE
    /// undo group; the selection is kept. A selection ending at column 0 does not
    /// include that last line. Returns whether anything changed.
    pub fn indent_lines(&mut self, tab: usize, spaces: bool) -> bool {
        let unit = if spaces { " ".repeat(tab) } else { "\t".to_string() };
        self.transform_lines(|line| if line.is_empty() { (0, String::new()) } else { (0, unit.clone()) })
    }

    /// Shift+Tab: remove one indent level from each line touched by the selection
    /// (the cursor line without a selection): a tab character, or up to `tab`
    /// leading spaces. One undo group; the selection is kept.
    pub fn outdent_lines(&mut self, tab: usize) -> bool {
        self.transform_lines(|line| {
            let n = match line.chars().next() {
                Some('\t') => 1,
                _ => line.chars().take(tab).take_while(|c| *c == ' ').count(),
            };
            (n, String::new())
        })
    }

    /// Line range (first, last) touched by the selection; a selection ending at column 0
    /// of a later line does not include that line.
    fn selected_lines(&self) -> (usize, usize) {
        let sel = self.sel_range();
        let (l0, _) = self.line_col(sel.start);
        let (mut l1, c1) = self.line_col(sel.end);
        if l1 > l0 && c1 == 0 {
            l1 -= 1;
        }
        (l0, l1)
    }

    /// For each selected line, `f(line text)` = (leading chars to remove, text to insert
    /// at the line start). All edits form one undo group.
    fn transform_lines(&mut self, f: impl Fn(&str) -> (usize, String)) -> bool {
        let (l0, l1) = self.selected_lines();
        let mut edits: Vec<(usize, String, String)> = Vec::new();
        for l in l0..=l1 {
            let text = self.line_text(l);
            let (n, ins) = f(&text);
            if n == 0 && ins.is_empty() {
                continue;
            }
            edits.push((self.line_start(l), text.chars().take(n).collect(), ins));
        }
        self.apply_line_edits(edits)
    }

    /// Toggle comments on the selected lines (the cursor line without a selection) as ONE
    /// undo group; the selection is kept. If every non-blank line is already commented the
    /// markers are removed, otherwise all non-blank lines get one, aligned to the smallest
    /// indent among them. Blank lines are left alone. Returns whether anything changed.
    pub fn toggle_comment_lines(&mut self, style: &CommentStyle) -> bool {
        let (l0, l1) = self.selected_lines();
        let lines: Vec<(usize, String)> = (l0..=l1).map(|l| (self.line_start(l), self.line_text(l))).collect();
        let indent_of = |t: &str| t.chars().take_while(|c| *c == ' ' || *c == '\t').count();
        let body = |t: &str| -> Option<(usize, usize)> {
            // (indent, end of the last non-blank char) in chars
            let n = t.chars().count();
            let trailing = t.chars().rev().take_while(|c| c.is_whitespace()).count();
            (trailing < n).then(|| (indent_of(t), n - trailing))
        };
        let slice = |t: &str, a: usize, b: usize| -> String { t.chars().skip(a).take(b - a).collect() };
        let commented = |t: &str| -> bool {
            let Some((ind, end)) = body(t) else { return true };
            let rest = slice(t, ind, end);
            match style {
                CommentStyle::Line(m) => rest.starts_with(m),
                CommentStyle::Block(o, c) => {
                    rest.len() >= o.len() + c.len() && rest.starts_with(o) && rest.ends_with(c)
                }
            }
        };
        if lines.iter().all(|(_, t)| body(t).is_none()) {
            return false;
        }
        let uncomment = lines.iter().all(|(_, t)| commented(t));
        let min_indent = lines.iter().filter_map(|(_, t)| body(t).map(|b| b.0)).min().unwrap_or(0);
        let mut edits: Vec<(usize, String, String)> = Vec::new();
        for (start, t) in &lines {
            let Some((ind, end)) = body(t) else { continue };
            let chars: Vec<char> = t.chars().collect();
            let (open, close) = match style {
                CommentStyle::Line(m) => (*m, None),
                CommentStyle::Block(o, c) => (*o, Some(*c)),
            };
            if uncomment {
                let ol = open.chars().count();
                let ol = ol + usize::from(chars.get(ind + ol) == Some(&' '));
                edits.push((start + ind, chars[ind..ind + ol].iter().collect(), String::new()));
                if let Some(c) = close {
                    let cl = c.chars().count();
                    let sp = usize::from(end - cl > ind + ol && chars[end - cl - 1] == ' ');
                    let from = end - cl - sp;
                    edits.push((start + from, chars[from..end].iter().collect(), String::new()));
                }
            } else {
                edits.push((start + min_indent, String::new(), format!("{open} ")));
                if let Some(c) = close {
                    edits.push((start + end, String::new(), format!(" {c}")));
                }
            }
        }
        self.apply_line_edits(edits)
    }

    /// Apply (position, removed text, inserted text) edits, ascending and non-overlapping,
    /// as one undo group, keeping the selection on the same text.
    fn apply_line_edits(&mut self, edits: Vec<(usize, String, String)>) -> bool {
        if edits.is_empty() {
            return false;
        }
        let before = (self.anchor, self.cursor);
        // Where a position ends up once all edits are applied.
        let map = |x: usize| -> usize {
            let mut y = x as isize;
            for (p, rem, ins) in &edits {
                let (p, r, i) = (*p, rem.chars().count(), ins.chars().count());
                if x > p {
                    y += if x >= p + r { i as isize - r as isize } else { (p + i) as isize - x as isize };
                }
            }
            y as usize
        };
        let after = (map(self.anchor), map(self.cursor));
        let mut group = Vec::with_capacity(edits.len());
        for (p, rem, ins) in edits.into_iter().rev() {
            self.splice(p, &rem, &ins);
            group.push(Edit { pos: p, removed: rem, inserted: ins });
        }
        self.anchor = after.0;
        self.cursor = after.1;
        self.desired = None;
        self.redo.clear();
        if self.save_point.is_some_and(|s| s > self.undo.len()) {
            self.save_point = None;
        }
        self.undo.push(Group { edits: group, before, after });
        self.last = None;
        true
    }

    /// Replace the whole content with `new`'s (an external change was loaded). The
    /// cursor stays at the same line/column as far as it still exists; the undo
    /// history is dropped and the buffer counts as saved.
    pub fn reload_from(&mut self, new: Buffer) {
        let (line, col) = self.line_col(self.cursor);
        let revision = self.revision + 1;
        *self = new;
        self.revision = revision;
        let l = line.min(self.line_count() - 1);
        let pos = self.line_start(l) + col.min(self.line_len(l));
        self.set_cursor(pos, false);
    }

    pub fn backspace(&mut self) {
        if self.has_selection() {
            self.delete_selection();
        } else if self.cursor > 0 {
            self.replace(self.cursor - 1..self.cursor, "", Kind::Backspace);
        }
    }

    pub fn delete_forward(&mut self) {
        if self.has_selection() {
            self.delete_selection();
        } else if self.cursor < self.len_chars() {
            self.replace(self.cursor..self.cursor + 1, "", Kind::Delete);
        }
    }

    pub fn delete_selection(&mut self) {
        let r = self.sel_range();
        self.replace(r, "", Kind::Other);
    }

    pub fn delete_word_back(&mut self) {
        if self.has_selection() {
            return self.delete_selection();
        }
        let a = self.word_left(self.cursor);
        self.replace(a..self.cursor, "", Kind::Other);
    }

    pub fn delete_word_forward(&mut self) {
        if self.has_selection() {
            return self.delete_selection();
        }
        let b = self.word_right(self.cursor);
        self.replace(self.cursor..b, "", Kind::Other);
    }

    /// Cmd+Backspace: delete to the line start (or the previous newline when already there).
    pub fn delete_to_line_start(&mut self) {
        if self.has_selection() {
            return self.delete_selection();
        }
        let (l, _) = self.line_col(self.cursor);
        let s = self.line_start(l);
        let a = if s == self.cursor { s.saturating_sub(1) } else { s };
        self.replace(a..self.cursor, "", Kind::Other);
    }

    // --- undo / redo -------------------------------------------------------

    pub fn undo(&mut self) -> bool {
        let Some(g) = self.undo.pop() else { return false };
        for e in g.edits.iter().rev() {
            self.splice(e.pos, &e.inserted, &e.removed);
        }
        self.select(g.before.0, g.before.1);
        self.redo.push(g);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(g) = self.redo.pop() else { return false };
        for e in &g.edits {
            self.splice(e.pos, &e.removed, &e.inserted);
        }
        self.select(g.after.0, g.after.1);
        self.undo.push(g);
        true
    }
}

/// Typing group boundary: a space typed right after a non-space starts a new group.
fn breaks_typing(g: &Group, e: &Edit, kind: Kind) -> bool {
    if kind != Kind::Typing {
        return false;
    }
    let prev = g.edits.last().and_then(|p| p.inserted.chars().last());
    let new = e.inserted.chars().next();
    matches!((prev, new), (Some(p), Some(n)) if n.is_whitespace() && !p.is_whitespace())
}

/// 0 = whitespace/newline, 1 = word char, 2 = other (punctuation).
fn class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

// ---------------------------------------------------------------------------
// Display columns (monospace grid, tab stops, full-width chars)
// ---------------------------------------------------------------------------

/// Columns taken by `c` when it starts at column `col`.
pub fn advance(c: char, col: usize, tab: usize) -> usize {
    if c == '\t' { tab - col % tab } else { char_cols(c) }
}

/// Display column of char index `idx` in `s` (columns counted from the start of `s`).
pub fn col_of(s: &str, idx: usize, tab: usize) -> usize {
    s.chars().take(idx).fold(0, |col, c| col + advance(c, col, tab))
}

/// Char index nearest to the fractional column `x` (a click lands on the closer edge).
pub fn char_at_col(s: &str, x: f32, tab: usize) -> usize {
    let mut col = 0usize;
    for (i, c) in s.chars().enumerate() {
        let w = advance(c, col, tab);
        if x < col as f32 + w as f32 / 2.0 {
            return i;
        }
        col += w;
    }
    s.chars().count()
}

/// Split a line into visual rows of at most `width` columns (char index ranges; never empty).
pub fn wrap_chunks(s: &str, width: usize, tab: usize) -> Vec<Range<usize>> {
    let width = width.max(2);
    let mut out = Vec::new();
    let (mut start, mut col, mut n) = (0, 0, 0);
    for c in s.chars() {
        let w = advance(c, col, tab);
        if col + w > width && n > start {
            out.push(start..n);
            start = n;
            col = advance(c, 0, tab);
        } else {
            col += w;
        }
        n += 1;
    }
    out.push(start..n);
    out
}

/// A run of text to draw at a display column.
#[derive(Debug, PartialEq, Eq)]
pub struct Seg {
    pub col: usize,
    pub cols: usize,
    pub text: String,
    /// Caller-defined style key (e.g. syntax category) shared by the whole run.
    pub key: u8,
}

/// Drawable segments of `s` intersecting the columns `from..to`. Tabs become spaces,
/// control chars `·`; each full-width char is its own segment so it stays anchored
/// to its cell whatever the fallback font's advance is.
#[cfg(test)]
pub fn segments(s: &str, tab: usize, from: usize, to: usize) -> Vec<Seg> {
    segments_keyed(s, tab, from, to, |_| 0)
}

/// Like `segments`, but runs also break where `key(char index)` changes.
pub fn segments_keyed(s: &str, tab: usize, from: usize, to: usize, key: impl Fn(usize) -> u8) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    let mut run = false; // the last segment is an open narrow run
    let mut col = 0usize;
    for (i, c) in s.chars().enumerate() {
        let w = advance(c, col, tab);
        let (c0, c1) = (col, col + w);
        col = c1;
        if c1 <= from {
            continue;
        }
        if c0 >= to {
            break;
        }
        let k = key(i);
        let start = c0.max(from);
        if w >= 2 && c != '\t' {
            out.push(Seg { col: c0, cols: w, text: c.to_string(), key: k });
            run = false;
            continue;
        }
        let (text, cols) = match c {
            '\t' => (" ".repeat(c1 - start), c1 - start),
            c if c.is_control() => ("·".to_string(), 1),
            c => (c.to_string(), 1),
        };
        match out.last_mut() {
            Some(l) if run && l.col + l.cols == start && l.key == k => {
                l.text.push_str(&text);
                l.cols += cols;
            }
            _ => {
                out.push(Seg { col: start, cols, text, key: k });
                run = true;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buf(s: &str) -> Buffer {
        Buffer::from_text(s)
    }

    #[test]
    fn insert_and_delete() {
        let mut b = buf("");
        b.insert_text("abc");
        assert_eq!(b.text(), "abc");
        assert_eq!(b.cursor(), 3);
        b.move_left(false);
        b.backspace();
        assert_eq!(b.text(), "ac");
        b.delete_forward();
        assert_eq!(b.text(), "a");
        b.backspace();
        b.backspace(); // at start: no-op
        assert_eq!(b.text(), "");
        b.insert_text("日本語");
        assert_eq!(b.len_chars(), 3);
        assert_eq!(b.line_len(0), 3);
    }

    #[test]
    fn insert_normalizes_newlines_and_replaces_selection() {
        let mut b = buf("hello world");
        b.select(0, 5);
        b.insert_text("a\r\nb\rc");
        assert_eq!(b.text(), "a\nb\nc world");
        assert!(!b.has_selection());
        assert_eq!(b.line_count(), 3);
        assert_eq!(b.line_text(1), "b");
    }

    #[test]
    fn selection_movement_collapse_and_extend() {
        let mut b = buf("abcdef");
        b.set_cursor(2, false);
        b.move_right(true);
        b.move_right(true);
        assert_eq!(b.sel_range(), 2..4);
        assert_eq!(b.selected_text().as_deref(), Some("cd"));
        b.move_left(false); // collapses to the start
        assert_eq!((b.cursor(), b.has_selection()), (2, false));
        b.select(4, 1);
        assert_eq!(b.sel_range(), 1..4);
        b.move_right(false);
        assert_eq!(b.cursor(), 4);
        b.select_all();
        assert_eq!(b.selected_text().as_deref(), Some("abcdef"));
        b.delete_selection();
        assert_eq!(b.text(), "");
    }

    #[test]
    fn vertical_moves_keep_display_column() {
        let mut b = buf("abcdef\nab\nabcdef");
        b.set_cursor(5, false);
        b.move_vertical(1, 4, false);
        assert_eq!(b.line_col(b.cursor()), (1, 2)); // clamped to the short line
        b.move_vertical(1, 4, false);
        assert_eq!(b.line_col(b.cursor()), (2, 5)); // desired column restored
        b.move_vertical(1, 4, false);
        assert_eq!(b.cursor(), b.len_chars()); // past the last line -> end
        b.set_cursor(12, false); // line 2, column 2
        b.move_vertical(-1, 4, false);
        assert_eq!(b.line_col(b.cursor()), (1, 2));
        b.move_vertical(-1, 4, false);
        assert_eq!(b.line_col(b.cursor()), (0, 2));
        b.move_vertical(-1, 4, false);
        assert_eq!(b.cursor(), 0);
    }

    #[test]
    fn paragraph_moves() {
        // 0:"日本語です" 1:"二行目" 2:"" 3:"  " 4:"abc" 5:"" 6:"end"
        let mut b = buf("日本語です\n二行目\n\n  \nabc\n\nend");
        b.move_paragraph_down(false);
        assert_eq!(b.line_col(b.cursor()), (2, 0));
        b.move_paragraph_down(false); // skips the blank run, stops at the next blank line
        assert_eq!(b.line_col(b.cursor()), (5, 0));
        b.move_paragraph_down(false); // no blank line left -> end
        assert_eq!(b.cursor(), b.len_chars());
        b.move_paragraph_up(false);
        assert_eq!(b.line_col(b.cursor()), (5, 0));
        b.move_paragraph_up(false);
        assert_eq!(b.line_col(b.cursor()), (3, 0)); // blank run: nearest blank above paragraph
        b.move_paragraph_up(false);
        assert_eq!(b.cursor(), 0);
        b.move_paragraph_down(true); // Shift extends the selection
        assert_eq!(b.sel_range(), 0..b.line_start(2));
    }

    #[test]
    fn vertical_move_with_wide_chars() {
        let mut b = buf("日本語\nabcdef");
        b.set_cursor(2, false); // column 4
        b.move_vertical(1, 4, false);
        assert_eq!(b.line_col(b.cursor()), (1, 4));
    }

    #[test]
    fn line_start_end_and_doc() {
        let mut b = buf("one\ntwo\n");
        b.set_cursor(5, false);
        b.move_line_start(false);
        assert_eq!(b.cursor(), 4);
        b.move_line_end(false);
        assert_eq!(b.cursor(), 7);
        b.move_doc_end(false);
        assert_eq!(b.line_col(b.cursor()), (2, 0));
        assert_eq!(b.line_count(), 3);
        b.move_doc_start(true);
        assert_eq!(b.sel_range(), 0..8);
    }

    #[test]
    fn word_movement_and_ranges() {
        let mut b = buf("foo bar_baz  +-  日本語");
        b.move_word_right(false);
        assert_eq!(b.cursor(), 3);
        b.move_word_right(false);
        assert_eq!(b.cursor(), 11);
        b.move_word_right(false);
        assert_eq!(b.cursor(), 15); // punctuation run
        b.move_word_right(false);
        assert_eq!(b.cursor(), 20);
        b.move_word_left(false);
        assert_eq!(b.cursor(), 17);
        assert_eq!(b.word_range_at(5), 4..11);
        assert_eq!(b.word_range_at(17), 17..20);
        assert_eq!(b.word_range_at(3), 3..4); // on the space run
    }

    #[test]
    fn word_range_does_not_cross_newline() {
        let b = buf("ab\ncd");
        assert_eq!(b.word_range_at(2), 0..2);
        assert_eq!(b.word_range_at(3), 3..5);
        assert_eq!(buf("").word_range_at(0), 0..0);
    }

    #[test]
    fn line_range_includes_newline() {
        let b = buf("ab\ncd");
        assert_eq!(b.line_range_at(1), 0..3);
        assert_eq!(b.line_range_at(4), 3..5);
    }

    #[test]
    fn undo_redo_groups_typing_and_breaks_at_words() {
        let mut b = buf("");
        for c in "hello world".chars() {
            b.insert_text(&c.to_string());
        }
        assert_eq!(b.text(), "hello world");
        assert!(b.undo());
        assert_eq!(b.text(), "hello");
        assert!(b.undo());
        assert_eq!(b.text(), "");
        assert!(!b.undo());
        assert!(b.redo());
        assert_eq!(b.text(), "hello");
        assert!(b.redo());
        assert_eq!(b.text(), "hello world");
        assert!(!b.redo());
        // a new edit after undo drops the redo history
        b.undo();
        b.insert_text("!");
        assert!(!b.redo());
    }

    #[test]
    fn newline_paste_and_moves_break_groups() {
        let mut b = buf("");
        b.insert_text("a");
        b.insert_text("b");
        b.insert_text("\n");
        b.insert_text("c");
        b.undo();
        assert_eq!(b.text(), "ab\n");
        b.undo();
        assert_eq!(b.text(), "ab");
        b.undo();
        assert_eq!(b.text(), "");
        b.redo();
        b.redo();
        b.redo();
        // moving the cursor splits the typing group
        b.set_cursor(0, false);
        b.insert_text("x");
        b.insert_text("y");
        b.set_cursor(b.len_chars(), false);
        b.insert_text("z");
        b.undo();
        assert_eq!(b.text(), "xyab\nc");
        b.undo();
        assert_eq!(b.text(), "ab\nc");
    }

    #[test]
    fn backspace_run_is_one_group_and_restores_cursor() {
        let mut b = buf("abcdef");
        b.set_cursor(6, false);
        b.backspace();
        b.backspace();
        b.backspace();
        assert_eq!(b.text(), "abc");
        b.undo();
        assert_eq!(b.text(), "abcdef");
        assert_eq!(b.cursor(), 6);
        b.redo();
        assert_eq!((b.text().as_str(), b.cursor()), ("abc", 3));
        // forward delete run
        let mut b = buf("abcdef");
        b.delete_forward();
        b.delete_forward();
        b.undo();
        assert_eq!(b.text(), "abcdef");
    }

    #[test]
    fn undo_restores_selection_replace() {
        let mut b = buf("hello world");
        b.select(6, 11);
        b.insert_text("rust");
        assert_eq!(b.text(), "hello rust");
        b.undo();
        assert_eq!(b.text(), "hello world");
        assert_eq!(b.sel_range(), 6..11);
        b.redo();
        assert_eq!(b.cursor(), 10);
    }

    #[test]
    fn word_and_line_deletes() {
        let mut b = buf("foo bar\nbaz");
        b.set_cursor(7, false);
        b.delete_word_back();
        assert_eq!(b.text(), "foo \nbaz");
        b.delete_to_line_start();
        assert_eq!(b.text(), "\nbaz");
        b.delete_to_line_start(); // already at line start: joins with the previous line
        assert_eq!(b.text(), "\nbaz");
        b.set_cursor(1, false);
        b.delete_to_line_start();
        assert_eq!(b.text(), "baz");
        b.delete_word_forward();
        assert_eq!(b.text(), "");
    }

    #[test]
    fn goto_line_is_one_based_and_clamped() {
        let mut b = Buffer::from_text("aa\nbbb\nc");
        b.goto_line(2);
        assert_eq!(b.line_col(b.cursor()), (1, 0));
        b.goto_line(1);
        assert_eq!(b.cursor(), 0);
        b.goto_line(0);
        assert_eq!(b.cursor(), 0);
        b.goto_line(999);
        assert_eq!(b.line_col(b.cursor()), (2, 0));
        assert!(!b.has_selection() && !b.is_dirty());
    }

    #[test]
    fn dirty_tracking() {
        let mut b = buf("x");
        assert!(!b.is_dirty());
        b.insert_text("a");
        assert!(b.is_dirty());
        b.undo();
        assert!(!b.is_dirty()); // back at the saved state
        b.redo();
        b.mark_saved();
        assert!(!b.is_dirty());
        b.insert_text("b");
        assert!(b.is_dirty());
        b.undo();
        assert!(!b.is_dirty());
        // typing continues in the saved group is not merged into it
        let mut b = buf("");
        b.insert_text("a");
        b.mark_saved();
        b.insert_text("b");
        assert!(b.is_dirty());
        b.undo();
        assert_eq!(b.text(), "a");
        assert!(!b.is_dirty());
        // undo past the save point, then a new edit: the saved state is unreachable
        b.undo();
        assert!(b.is_dirty());
        b.insert_text("z");
        assert!(b.is_dirty());
        b.undo();
        assert!(b.is_dirty());
    }

    #[test]
    fn crlf_is_detected_and_preserved() {
        let b = buf("a\r\nb\r\nc");
        assert_eq!(b.eol, Eol::Crlf);
        assert_eq!(b.text(), "a\nb\nc");
        assert_eq!(b.line_count(), 3);
        assert_eq!(b.to_file_string(), "a\r\nb\r\nc");
        let mut b = buf("a\r\nb\r\n");
        b.move_doc_end(false);
        b.insert_text("c\nd");
        assert_eq!(b.to_file_string(), "a\r\nb\r\nc\r\nd");
        // LF stays LF; mixed => majority
        assert_eq!(buf("a\nb\n").eol, Eol::Lf);
        assert_eq!(buf("a\nb\r\n").eol, Eol::Crlf); // tie => CRLF
        assert_eq!(buf("a\nb\nc\r\n").eol, Eol::Lf);
        assert_eq!(buf("a\nb\r\nc\r\n").eol, Eol::Crlf);
        assert_eq!(buf("a").eol, Eol::Lf);
        assert_eq!(Eol::Crlf.label(), "CRLF");
    }

    #[test]
    fn bom_is_stripped_and_restored() {
        let b = decode("\u{feff}hi".as_bytes()).unwrap();
        assert!(b.bom);
        assert_eq!(b.text(), "hi");
        assert_eq!(b.to_file_string(), "\u{feff}hi");
    }

    #[test]
    fn invalid_utf8_is_rejected() {
        let e = decode(&[b'a', b'b', 0xff, 0xfe]).err().expect("must fail");
        assert!(e.contains("UTF-8") && e.contains("offset 2"), "{e}");
        assert!(decode("日本語\n".as_bytes()).is_ok());
        assert_eq!(decode(b"").unwrap().line_count(), 1);
    }

    #[test]
    fn insert_tab_spaces_and_tabs() {
        let mut b = buf("");
        b.insert_tab(4, true);
        assert_eq!(b.text(), "    ");
        b.insert_text("ab");
        b.insert_tab(4, true);
        assert_eq!(b.text(), "    ab  ");
        let mut b = buf("");
        b.insert_tab(4, false);
        assert_eq!(b.text(), "\t");
        // wide chars count 2 columns
        let mut b = buf("日");
        b.move_doc_end(false);
        b.insert_tab(4, true);
        assert_eq!(b.text(), "日  ");
    }

    #[test]
    fn display_column_helpers() {
        assert_eq!(col_of("a\tb", 2, 4), 4);
        assert_eq!(col_of("a\tb", 3, 4), 5);
        assert_eq!(col_of("日本a", 2, 4), 4);
        assert_eq!(char_at_col("abc", 1.4, 4), 1);
        assert_eq!(char_at_col("abc", 1.6, 4), 2);
        assert_eq!(char_at_col("abc", 99.0, 4), 3);
        assert_eq!(char_at_col("日本", 1.2, 4), 1); // closer to the right edge of the first char
        assert_eq!(char_at_col("日本", 0.5, 4), 0);
        assert_eq!(char_at_col("", 3.0, 4), 0);
    }

    #[test]
    fn wrapping() {
        assert_eq!(wrap_chunks("", 5, 4), vec![0..0]);
        assert_eq!(wrap_chunks("abcdefgh", 3, 4), vec![0..3, 3..6, 6..8]);
        // a wide char never straddles the boundary
        assert_eq!(wrap_chunks("a日本", 3, 4), vec![0..2, 2..3]);
        assert_eq!(wrap_chunks("abc", 3, 4), vec![0..3]);
    }

    #[test]
    fn segments_merge_narrow_chars_and_isolate_wide() {
        let s = segments("ab日c\td", 4, 0, 100);
        assert_eq!(
            s,
            vec![
                Seg { col: 0, cols: 2, text: "ab".into(), key: 0 },
                Seg { col: 2, cols: 2, text: "日".into(), key: 0 },
                Seg { col: 4, cols: 5, text: "c   d".into(), key: 0 },
            ]
        );
        // horizontal window: skip what is left of col 3, stop at col 5
        let s = segments("abcdefgh", 4, 3, 5);
        assert_eq!(s, vec![Seg { col: 3, cols: 2, text: "de".into(), key: 0 }]);
        // a wide char straddling the left edge is kept (drawn partially clipped)
        let s = segments("日a", 4, 1, 10);
        assert_eq!(s[0], Seg { col: 0, cols: 2, text: "日".into(), key: 0 });
        assert_eq!(s[1].text, "a");
        assert_eq!(segments("\u{1}x", 4, 0, 9)[0].text, "·x");
    }

    // --- block indent / outdent ---------------------------------------------

    #[test]
    fn indent_selected_lines_keeps_selection_and_is_one_undo_group() {
        let mut b = buf("aa\nbb\n\ncc\ndd");
        b.select(1, 9); // from inside "aa" to the end of "cc"
        assert!(b.selection_spans_lines());
        assert!(b.indent_lines(4, true));
        assert_eq!(b.text(), "    aa\n    bb\n\n    cc\ndd", "blank line untouched");
        // selection still covers the same text
        assert_eq!(b.selected_text().unwrap(), "a\n    bb\n\n    cc");
        assert!(b.undo());
        assert_eq!(b.text(), "aa\nbb\n\ncc\ndd");
        assert_eq!(b.sel_range(), 1..9, "selection restored by undo");
        assert!(!b.undo(), "a single group");
        assert!(b.redo());
        assert_eq!(b.text(), "    aa\n    bb\n\n    cc\ndd");
        assert!(!b.redo());
    }

    #[test]
    fn indent_with_tabs_and_selection_ending_at_column_zero() {
        let mut b = buf("a\nb\nc");
        b.select(0, 4); // "a\nb\n" ends at the start of line 3
        assert!(b.indent_lines(4, false));
        assert_eq!(b.text(), "\ta\n\tb\nc", "the line the selection only touches at col 0 is skipped");
        assert_eq!(b.sel_range(), 0..6);
    }

    #[test]
    fn outdent_cursor_line_spaces_tab_and_partial() {
        let mut b = buf("        x\n  y\n\tz\nw");
        b.set_cursor(9, false); // end of line 0 ("        x"), col 9
        assert!(b.outdent_lines(4));
        assert_eq!(b.line_text(0), "    x");
        assert_eq!(b.cursor(), 5, "cursor moves with the text");
        // fewer spaces than a level: remove what is there
        b.set_cursor(b.line_start(1) + 2, false);
        assert!(b.outdent_lines(4));
        assert_eq!(b.line_text(1), "y");
        assert_eq!(b.cursor(), b.line_start(1));
        // a tab character is one level
        b.set_cursor(b.line_start(2), false);
        assert!(b.outdent_lines(4));
        assert_eq!(b.line_text(2), "z");
        // nothing to remove: no change, no undo group
        b.set_cursor(b.line_start(3), false);
        let depth = b.undo.len();
        assert!(!b.outdent_lines(4));
        assert_eq!(b.undo.len(), depth);
    }

    #[test]
    fn outdent_multi_line_selection_is_one_group_and_keeps_selection() {
        let mut b = buf("    a\n  b\n\tc\nd");
        b.select(2, b.line_start(3) + 1);
        assert!(b.outdent_lines(4));
        assert_eq!(b.text(), "a\nb\nc\nd");
        assert_eq!(b.sel_range(), 0..b.line_start(3) + 1);
        assert!(b.undo());
        assert_eq!(b.text(), "    a\n  b\n\tc\nd");
        assert!(!b.undo());
    }

    // --- toggle comment -------------------------------------------------------

    fn tc(text: &str, style: CommentStyle) -> String {
        let mut b = buf(text);
        b.select_all();
        b.toggle_comment_lines(&style);
        b.text()
    }

    #[test]
    fn comment_symbols_add_and_remove() {
        use crate::editing::syntax::Lang;
        for (lang, mark) in [
            (Lang::Rust, "//"), (Lang::JavaScript, "//"), (Lang::TypeScript, "//"), (Lang::Tsx, "//"),
            (Lang::Go, "//"), (Lang::C, "//"), (Lang::Cpp, "//"), (Lang::Java, "//"),
            (Lang::Python, "#"), (Lang::Ruby, "#"), (Lang::Bash, "#"), (Lang::Yaml, "#"),
            (Lang::Toml, "#"), (Lang::Dockerfile, "#"), (Lang::Hcl, "#"), (Lang::Sql, "--"),
        ] {
            let st = lang.comment_style().unwrap();
            assert_eq!(format!("{st:?}"), format!("Line({mark:?})"), "{lang:?}");
            let on = tc("a\n  b", st);
            assert_eq!(on, format!("{mark} a\n{mark}   b"), "{lang:?}");
            assert_eq!(tc(&on, st), "a\n  b", "{lang:?}");
        }
        assert_eq!(crate::editing::syntax::Lang::Html.comment_style(), Some(CommentStyle::Block("<!--", "-->")));
        assert_eq!(crate::editing::syntax::Lang::Markdown.comment_style(), Some(CommentStyle::Block("<!--", "-->")));
        assert_eq!(crate::editing::syntax::Lang::Css.comment_style(), Some(CommentStyle::Block("/*", "*/")));
        assert_eq!(crate::editing::syntax::Lang::Json.comment_style(), None);
    }

    #[test]
    fn comment_aligns_to_min_indent_and_skips_blank_lines() {
        let st = CommentStyle::Line("//");
        assert_eq!(tc("    a\n\n      b\n   \n    c", st), "    // a\n\n    //   b\n   \n    // c");
        assert_eq!(tc("    // a\n\n    //   b", st), "    a\n\n      b");
    }

    #[test]
    fn comment_mixed_adds_to_all_and_all_commented_removes() {
        let st = CommentStyle::Line("#");
        assert_eq!(tc("# a\nb\n# c", st), "# # a\n# b\n# # c");
        assert_eq!(tc("# a\n#b\n#", st), "a\nb\n");
        assert_eq!(tc("\n\n", st), "\n\n", "only blank lines: nothing to do");
    }

    #[test]
    fn comment_block_style_wraps_each_line() {
        let st = CommentStyle::Block("<!--", "-->");
        assert_eq!(tc("<p>a</p>\n  <b/>  ", st), "<!-- <p>a</p> -->\n<!--   <b/> -->  ");
        assert_eq!(tc("<!-- a -->\n  <!--b-->", st), "a\n  b");
        let css = CommentStyle::Block("/*", "*/");
        assert_eq!(tc("a{}", css), "/* a{} */");
        assert_eq!(tc("/* a{} */", css), "a{}");
        assert_eq!(tc("<!---->", st), "");
    }

    #[test]
    fn comment_selection_ending_at_column_zero_skips_that_line() {
        let mut b = buf("a\nb\nc");
        b.select(0, 4);
        assert!(b.toggle_comment_lines(&CommentStyle::Line("//")));
        assert_eq!(b.text(), "// a\n// b\nc");
        assert_eq!(b.sel_range(), 0..10);
    }

    #[test]
    fn comment_cursor_line_without_selection() {
        let mut b = buf("a\nb");
        b.set_cursor(b.line_start(1) + 1, false);
        assert!(b.toggle_comment_lines(&CommentStyle::Line("--")));
        assert_eq!(b.text(), "a\n-- b");
        assert_eq!(b.cursor(), b.len_chars());
    }

    #[test]
    fn comment_is_one_undo_group_and_keeps_selection() {
        let mut b = buf("aa\nbb\ncc");
        b.select(1, 7);
        b.toggle_comment_lines(&CommentStyle::Line("//"));
        assert_eq!(b.text(), "// aa\n// bb\n// cc");
        assert_eq!(b.selected_text().unwrap(), "a\n// bb\n// c");
        assert!(b.undo());
        assert_eq!(b.text(), "aa\nbb\ncc");
        assert_eq!(b.sel_range(), 1..7);
        assert!(!b.undo());
        assert!(b.redo());
        assert_eq!(b.text(), "// aa\n// bb\n// cc");
    }

    #[test]
    fn comment_tabs_japanese_and_crlf() {
        let st = CommentStyle::Line("//");
        assert_eq!(tc("\t日本語\n\t\tx", st), "\t// 日本語\n\t// \tx");
        assert_eq!(tc("\t// 日本語\n\t// \tx", st), "\t日本語\n\t\tx");
        let mut b = Buffer::from_text("a\r\n日本\r\n");
        b.select_all();
        assert!(b.toggle_comment_lines(&CommentStyle::Line("#")));
        assert_eq!(b.text(), "# a\n# 日本\n");
        assert!(b.toggle_comment_lines(&CommentStyle::Line("#")));
        assert_eq!(b.text(), "a\n日本\n");
    }

    #[test]
    fn comment_removal_without_space_and_unspaced_block() {
        assert_eq!(tc("//a\n//  b", CommentStyle::Line("//")), "a\n b");
    }

    #[test]
    fn indent_makes_dirty_and_undo_returns_to_saved() {
        let mut b = buf("a\nb");
        b.select_all();
        b.indent_lines(2, true);
        assert!(b.is_dirty());
        b.undo();
        assert!(!b.is_dirty());
    }

    #[test]
    fn reload_keeps_cursor_line_and_column_when_possible() {
        let mut b = buf("one\ntwo\nthree");
        b.set_cursor(b.line_start(2) + 3, false);
        b.insert_text("!");
        assert!(b.is_dirty());
        let rev = b.revision();
        b.reload_from(buf("1\n2\nthree plus\nfour"));
        assert!(!b.is_dirty());
        assert_eq!(b.line_col(b.cursor()), (2, 4), "line 3, column kept (was 4 after the edit)");
        assert!(b.revision() > rev, "caches keyed on the revision are invalidated");
        assert!(!b.undo(), "history is dropped");
        // the file shrank: clamp to the last line / line end
        b.reload_from(buf("x"));
        assert_eq!(b.line_col(b.cursor()), (0, 1));
    }
}
