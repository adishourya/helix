//! Sticky scroll: the first lines of the definitions (functions, classes, impls, ...) enclosing
//! the top of the view stay pinned over its first rows, so you can see where you are.
//!
//! The definitions come from the language's `tags.scm` query, the one breadcrumbs and the symbol
//! picker use. For languages without it, any syntax node spanning several lines (an `if`, a
//! loop, a table, ...) counts. Only the few nodes around the top line are looked at, on render,
//! so this costs nothing while typing.

use helix_core::syntax::{Loader, QueryMatchIterEvent, Syntax};
use helix_core::RopeSlice;
use helix_view::{
    graphics::{Color, Rect, Style},
    view::ViewPosition,
    Document, Editor, Theme, View,
};
use tui::buffer::Buffer as Surface;

use super::{document::render_document, text_decorations::DecorationManager, EditorView};

/// The document lines pinned at the top of `view`, outermost first.
pub fn sticky_lines(doc: &Document, view: &View, loader: &Loader, max_lines: usize) -> Vec<usize> {
    // Never cover more than a quarter of the view.
    let max_lines = max_lines.min(view.inner_height() / 4);
    if max_lines == 0 {
        return Vec::new();
    }
    let Some(syntax) = doc.syntax() else {
        return Vec::new();
    };
    let text = doc.text().slice(..);
    let line_at_row = |row: usize| {
        view.pos_at_visual_coords(doc, row as u16, 0, true)
            .map(|pos| text.char_to_line(pos))
    };

    // The headers depend on the first line they don't cover, which depends on how many there
    // are: start from the top line and settle (in a round or two).
    let mut lines = Vec::new();
    for _ in 0..=max_lines {
        let Some(first_uncovered) = line_at_row(lines.len()) else {
            break;
        };
        let next = enclosing_headers(syntax, text, loader, first_uncovered, max_lines);
        if next == lines {
            break;
        }
        lines = next;
    }
    // A header must lie above the first line it leaves visible.
    if let Some(first_uncovered) = line_at_row(lines.len()) {
        lines.retain(|&line| line < first_uncovered);
    }

    // Don't hide the cursor.
    let cursor = doc.selection(view.id).primary().cursor(text);
    if let Some(pos) = view.screen_coords_at_pos(doc, text, cursor) {
        lines.truncate(pos.row);
    }
    lines
}

/// The first lines of the scopes that start above `line` and contain it, the `max` innermost
/// ones, outermost first.
fn enclosing_headers(
    syntax: &Syntax,
    text: RopeSlice,
    loader: &Loader,
    line: usize,
    max: usize,
) -> Vec<usize> {
    if line == 0 {
        return Vec::new();
    }
    let byte = text.line_to_byte(line) as u32;
    let mut starts: Vec<usize> = if loader.tag_query(syntax.root_language()).is_some() {
        tagged_definitions(syntax, text, loader, byte)
    } else {
        enclosing_nodes(syntax, byte)
    }
    .into_iter()
    .map(|start| text.byte_to_line(start as usize))
    .filter(|&start| start < line)
    .collect();
    starts.sort_unstable();
    starts.dedup();
    let skip = starts.len().saturating_sub(max);
    starts.split_off(skip)
}

/// The start bytes of the definitions in `tags.scm` that contain `byte`.
fn tagged_definitions(syntax: &Syntax, text: RopeSlice, loader: &Loader, byte: u32) -> Vec<u32> {
    let mut starts = Vec::new();
    let mut matches = syntax.tags(text, loader, byte..byte + 1);
    while let Some(event) = matches.next() {
        let QueryMatchIterEvent::Match(mat) = event else {
            continue;
        };
        let Some(query) = loader.tag_query(matches.current_language()) else {
            continue;
        };
        for node in mat.nodes.iter() {
            if !query
                .query
                .capture_name(node.capture)
                .starts_with("definition.")
            {
                continue;
            }
            let range = node.node.byte_range();
            if range.start <= byte && byte < range.end {
                starts.push(range.start);
            }
        }
    }
    starts
}

/// The start bytes of the multi-line syntax nodes that contain `byte`, but for the whole file,
/// comments and strings.
fn enclosing_nodes(syntax: &Syntax, byte: u32) -> Vec<u32> {
    let mut starts = Vec::new();
    let mut node = syntax.descendant_for_byte_range(byte, byte);
    while let Some(current) = node {
        node = current.parent();
        if node.is_none() {
            // The root.
            break;
        }
        let kind = current.kind();
        if current.start_byte() < byte
            && byte < current.end_byte()
            && !kind.contains("comment")
            && !kind.contains("string")
        {
            starts.push(current.start_byte());
        }
    }
    starts
}

/// The background of the pinned lines: `ui.sticky-scroll`, or the editor's background a little
/// lighter.
fn sticky_style(theme: &Theme) -> Style {
    if let Some(style) = theme.try_get("ui.sticky-scroll") {
        return style;
    }
    let background = theme.get("ui.background");
    match background.bg {
        Some(Color::Rgb(r, g, b)) => {
            let lift = |c: u8| c + ((255 - c) as u16 * 8 / 100) as u8;
            Style::default().bg(Color::Rgb(lift(r), lift(g), lift(b)))
        }
        _ => theme
            .try_get("ui.cursorline.secondary")
            .or_else(|| theme.try_get("ui.cursorline.primary"))
            .unwrap_or(background),
    }
}

/// Draws the pinned lines over the first rows of `inner`, the text area of `view`; their
/// gutters get the same marks (line numbers, diagnostics, ...) as their lines.
#[allow(clippy::too_many_arguments)]
pub fn render(
    editor: &Editor,
    doc: &Document,
    view: &View,
    inner: Rect,
    theme: &Theme,
    loader: &Loader,
    max_lines: usize,
    surface: &mut Surface,
) {
    let lines = sticky_lines(doc, view, loader, max_lines);
    if lines.is_empty() {
        return;
    }
    let text = doc.text().slice(..);
    let style = sticky_style(theme);
    let gutter_style = theme.get("ui.gutter");
    let view_offset = doc.view_offset(view.id);
    let annotations = view.text_annotations(doc, Some(theme));
    // The gutter starts where the text area does.
    let left = inner.x - view.gutter_offset(doc);

    for (row, &line) in lines.iter().enumerate() {
        let y = inner.y + row as u16;
        let full_row = Rect::new(left, y, inner.right() - left, 1);
        surface.clear_with(full_row, theme.get("ui.background"));

        let mut x = left;
        for gutter_type in view.gutters() {
            let width = gutter_type.width(view, doc);
            let mut gutter = gutter_type.style(editor, doc, view, theme, false);
            let mut marks = String::with_capacity(width);
            if let Some(mark_style) = gutter(line, false, true, &mut marks) {
                // Right-aligned, as in the view's gutter.
                let marks_width =
                    helix_core::unicode::width::UnicodeWidthStr::width(marks.as_str()).min(width);
                let x = x + (width - marks_width) as u16;
                surface.set_stringn(x, y, &marks, marks_width, gutter_style.patch(mark_style));
            }
            x += width as u16;
        }

        let anchor = text.line_to_char(line);
        let offset = ViewPosition {
            anchor,
            horizontal_offset: view_offset.horizontal_offset,
            vertical_offset: 0,
        };
        let highlighter = EditorView::doc_syntax_highlighter(doc, anchor, 1, loader);
        let overlays = vec![EditorView::overlay_syntax_highlights(
            doc,
            anchor,
            1,
            &annotations,
        )];
        render_document(
            surface,
            Rect::new(inner.x, y, inner.width, 1),
            doc,
            offset,
            &annotations,
            highlighter,
            overlays,
            theme,
            DecorationManager::default(),
            None,
            None,
        );
        surface.set_style(full_row, style);
    }
}

/// The line of the pinned header at screen row `row` of `view`, if there is one: clicking it
/// jumps there.
pub fn line_at(
    doc: &Document,
    view: &View,
    loader: &Loader,
    max_lines: usize,
    row: u16,
) -> Option<usize> {
    let inner = view.inner_area(doc);
    let row = row.checked_sub(inner.y)? as usize;
    sticky_lines(doc, view, loader, max_lines).get(row).copied()
}
