//! Commands for notebooks and scripts with `# %%` cells.

use helix_core::{Range, Selection};
use helix_view::document::Mode;
use helix_view::notebook::parse_marker;

use super::{push_jump, Context};

pub fn goto_next_cell(cx: &mut Context) {
    goto_cell_impl(cx, true);
}

pub fn goto_prev_cell(cx: &mut Context) {
    goto_cell_impl(cx, false);
}

/// Moves to the first line of the `count`th next (or previous) cell: the line after its `# %%`
/// line, or the first line of the document for text before the first marker.
fn goto_cell_impl(cx: &mut Context, forward: bool) {
    let count = cx.count();
    let extend = cx.editor.mode == Mode::Select;
    let (view, doc) = current!(cx.editor);
    let text = doc.text().slice(..);
    let last_line = text.len_lines().saturating_sub(1);
    let range = doc.selection(view.id).primary();
    let cursor_line = range.cursor_line(text);

    let mut starts: Vec<usize> = (0..=last_line)
        .filter(|&line| parse_marker(text.line(line)).is_some())
        .map(|marker| (marker + 1).min(last_line))
        .collect();
    if parse_marker(text.line(0)).is_none() && starts.first() != Some(&0) {
        starts.insert(0, 0);
    }
    starts.dedup();
    let line = if forward {
        starts
            .iter()
            .filter(|&&start| start > cursor_line)
            .nth(count - 1)
    } else {
        starts
            .iter()
            .rev()
            .filter(|&&start| start < cursor_line)
            .nth(count - 1)
    };
    let Some(&line) = line else {
        return;
    };
    let pos = text.line_to_char(line);

    let range = if extend {
        range.put_cursor(text, pos, true)
    } else {
        Range::point(pos)
    };
    push_jump(view, doc);
    doc.set_selection(view.id, Selection::single(range.anchor, range.head));
}
