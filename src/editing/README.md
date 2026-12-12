# src/editing/

English | [日本語](README.ja.md)

The built-in editor. Everything except `editor.rs` and `markdown_view.rs` is GUI-free and unit tested.

| File | Role |
|---|---|
| `editor.rs` | Editor pane: drawing, keys/mouse/IME, file I/O |
| `buffer.rs` | Text buffer: rope, cursor/selection, undo/redo |
| `syntax.rs` | Syntax highlighting (tree-sitter) |
| `sqllex.rs` | Hand-written SQL lexer (with dbt Jinja) |
| `search.rs` | Find / replace model of the search bar |
| `diskwatch.rs` | Detects external changes to the open file |
| `filetabs.rs` | Bookkeeping of file tabs inside one editor pane |
| `largefile.rs` | Size check before opening a large file |
| `markdown_preview.rs` | Markdown preview as a tree of blocks |
| `markdown_view.rs` | Draws the preview blocks as gpui elements |
