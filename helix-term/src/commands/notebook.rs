//! Commands for notebooks and scripts with `# %%` cells.

use helix_core::{Range, Selection, Transaction};
use helix_view::document::Mode;
use helix_view::notebook::{
    cell_ranges, cell_source, parse_marker, CellKind, CellStatus, Notebook,
};
use helix_view::Editor;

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

/// Which cells of a document to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellsToRun {
    Current,
    All,
    /// The cells before the current one.
    Above,
}

/// Runs cells of the current document in its kernel, starting it if needed. Documents without
/// a notebook (scripts with `# %%` cells) get one, whose outputs are only kept in memory.
pub fn run_cells(editor: &mut Editor, which: CellsToRun) -> anyhow::Result<()> {
    let (view, doc) = current!(editor);
    let doc_id = doc.id();
    if doc.notebook.is_none() {
        doc.notebook = Some(Notebook::script(doc.text().slice(..)));
    }
    let text = doc.text().slice(..);
    let cursor_line = doc.selection(view.id).primary().cursor_line(text);
    let notebook = doc.notebook.as_ref().expect("created above");
    let ranges = cell_ranges(text);
    let current = notebook
        .cell_at_line(text, cursor_line)
        .ok_or_else(|| anyhow::anyhow!("no cell to run"))?;
    let indices = match which {
        CellsToRun::Current => current..current + 1,
        CellsToRun::All => 0..ranges.len(),
        CellsToRun::Above => 0..current,
    };
    let last = ranges.len().saturating_sub(1);
    let runs: Vec<(usize, String, u64)> = indices
        .filter(|&i| ranges[i].kind == CellKind::Code)
        .map(|i| {
            let source = cell_source(text, &ranges[i], i == last);
            (i, source, notebook.cells()[i].key)
        })
        .collect();
    if runs.is_empty() {
        return Ok(());
    }

    let kernel = editor.kernel(doc_id)?;
    let queued: Vec<(usize, String)> = runs
        .into_iter()
        .map(|(i, source, key)| {
            kernel.execute(&source, key);
            (i, source)
        })
        .collect();
    let notebook = doc_mut!(editor, &doc_id)
        .notebook
        .as_mut()
        .expect("created above");
    for (i, source) in queued {
        let cell = &mut notebook.cells_mut()[i];
        cell.start_execution(&source);
        cell.status = CellStatus::Queued;
    }
    Ok(())
}

pub fn notebook_run_cell(cx: &mut Context) {
    if let Err(err) = run_cells(cx.editor, CellsToRun::Current) {
        cx.editor.set_error(err.to_string());
    }
}

pub fn notebook_run_all(cx: &mut Context) {
    if let Err(err) = run_cells(cx.editor, CellsToRun::All) {
        cx.editor.set_error(err.to_string());
    }
}

pub fn notebook_run_above(cx: &mut Context) {
    if let Err(err) = run_cells(cx.editor, CellsToRun::Above) {
        cx.editor.set_error(err.to_string());
    }
}

/// Runs the current cell and moves to the next one, adding an empty cell at the end of the
/// document if there is none, like Shift-Enter in Jupyter.
pub fn notebook_run_cell_and_next(cx: &mut Context) {
    if let Err(err) = run_cells(cx.editor, CellsToRun::Current) {
        cx.editor.set_error(err.to_string());
        return;
    }
    let (view, doc) = current!(cx.editor);
    let text = doc.text().slice(..);
    let cursor_line = doc.selection(view.id).primary().cursor_line(text);
    let has_next =
        (cursor_line + 1..text.len_lines()).any(|line| parse_marker(text.line(line)).is_some());
    if !has_next {
        let end = text.len_chars();
        let ending = doc.line_ending.as_str();
        let needs_newline = end > 0 && text.char(end - 1) != '\n';
        let insert = format!(
            "{}{ending}# %%{ending}",
            if needs_newline { ending } else { "" }
        );
        let transaction = Transaction::insert(doc.text(), &Selection::point(end), insert.into());
        doc.apply(&transaction, view.id);
        doc.append_changes_to_history(view);
    }
    goto_cell_impl(cx, true);
}

pub fn notebook_interrupt(cx: &mut Context) {
    let doc_id = doc!(cx.editor).id();
    match cx.editor.kernels.get(&doc_id) {
        Some(kernel) => kernel.interrupt(),
        None => cx.editor.set_error("no kernel is running"),
    }
}

pub fn notebook_restart(cx: &mut Context) {
    let doc_id = doc!(cx.editor).id();
    match cx.editor.kernels.get_mut(&doc_id) {
        Some(kernel) => {
            kernel.restart();
            cx.editor.stop_cells(doc_id);
            cx.editor.set_status("restarting kernel");
        }
        None => cx.editor.set_error("no kernel is running"),
    }
}

pub fn notebook_clear_outputs(cx: &mut Context) {
    let doc = doc_mut!(cx.editor);
    if let Some(notebook) = doc.notebook.as_mut() {
        for cell in notebook.cells_mut() {
            cell.clear_outputs();
        }
        doc.outputs_modified = true;
    }
}
