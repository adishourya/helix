//! Project search & replace: `space x` searches the workspace for a regex and puts the matching
//! lines in a buffer, one section per file:
//!
//! ```text
//! ── helix-term/src/commands.rs ──
//!   2626: fn global_search(cx: &mut Context) {
//! ```
//!
//! Edit the lines there (with multiple cursors, `s` and `c`, ...): `:w` writes the changed ones
//! back to their files, through their documents, so undo and language servers see the edits.
//! A line whose file line changed since the search is left alone.

use std::collections::HashMap;
use std::path::PathBuf;

use grep_regex::RegexMatcherBuilder;
use grep_searcher::{sinks, BinaryDetection, SearcherBuilder};
use helix_core::{Rope, Selection, Transaction};
use helix_view::{
    document::{BufferRole, SearchResults},
    editor::Action,
    DocumentId, Editor,
};
use ignore::WalkBuilder;

use super::Context;
use crate::{job, ui};

/// The most matching lines put in the buffer.
const MAX_LINES: usize = 10_000;

const HEADER_START: &str = "── ";
const HEADER_END: &str = " ──";

pub fn global_replace(cx: &mut Context) {
    ui::prompt(
        cx,
        "search & replace in workspace:".into(),
        Some('/'),
        ui::completers::none,
        move |cx, input: &str, event| {
            if event != ui::PromptEvent::Validate || input.is_empty() {
                return;
            }
            search(cx.editor, input.to_string());
        },
    );
}

/// A file's matching lines: (0-based line, text without its line ending).
pub struct FileLines {
    pub path: PathBuf,
    pub lines: Vec<(usize, String)>,
}

fn search(editor: &mut Editor, pattern: String) {
    let config = editor.config();
    let matcher = match RegexMatcherBuilder::new()
        .case_smart(config.search.smart_case)
        .build(&pattern)
    {
        Ok(matcher) => matcher,
        Err(err) => {
            editor.set_error(format!("Invalid regex: {err}"));
            return;
        }
    };
    let root = helix_stdx::env::current_working_dir();
    let picker = config.file_picker.clone();
    // Open buffers are searched as they are, saved or not.
    let documents: HashMap<PathBuf, Rope> = editor
        .documents()
        .filter_map(|doc| Some((doc.path()?.to_owned(), doc.text().clone())))
        .collect();
    editor.set_status(format!("Searching for {pattern}…"));

    tokio::task::spawn_blocking(move || {
        let mut searcher = SearcherBuilder::new()
            .binary_detection(BinaryDetection::quit(b'\x00'))
            .line_number(true)
            .build();
        let walker = WalkBuilder::new(&root)
            .hidden(picker.hidden)
            .parents(picker.parents)
            .ignore(picker.ignore)
            .follow_links(picker.follow_symlinks)
            .git_ignore(picker.git_ignore)
            .git_global(picker.git_global)
            .git_exclude(picker.git_exclude)
            .max_depth(picker.max_depth)
            .add_custom_ignore_filename(helix_loader::config_dir().join("ignore"))
            .add_custom_ignore_filename(".helix/ignore")
            .sort_by_file_path(|a, b| a.cmp(b))
            .build();

        let mut files = Vec::new();
        let mut total = 0;
        for entry in walker.flatten() {
            if total >= MAX_LINES {
                break;
            }
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let mut lines = Vec::new();
            let sink = sinks::UTF8(|line, text| {
                let text = text.trim_end_matches(['\n', '\r']).to_string();
                lines.push((line as usize - 1, text));
                Ok(total + lines.len() < MAX_LINES)
            });
            let result = match documents.get(path) {
                Some(text) => searcher.search_slice(&matcher, text.to_string().as_bytes(), sink),
                None => searcher.search_path(&matcher, path, sink),
            };
            if let Err(err) = result {
                log::debug!("search & replace: {}: {err}", path.display());
            }
            if !lines.is_empty() {
                total += lines.len();
                files.push(FileLines {
                    path: path.to_path_buf(),
                    lines,
                });
            }
        }
        job::dispatch_blocking(move |editor, _| {
            open_results(editor, &pattern, files, total >= MAX_LINES)
        });
    });
}

/// Opens a results buffer in the current view.
pub fn open_results(editor: &mut Editor, pattern: &str, files: Vec<FileLines>, truncated: bool) {
    if files.is_empty() {
        editor.set_status(format!("No matches for {pattern}"));
        return;
    }
    let count: usize = files.iter().map(|file| file.lines.len()).sum();
    let width = files
        .iter()
        .flat_map(|file| file.lines.last())
        .map(|(line, _)| (line + 1).to_string().len())
        .max()
        .unwrap_or(1);

    let mut text = format!(
        "{count}{} lines matching {pattern} in {} files. Edit them, then :w writes them back.\n",
        if truncated { "+ (the first)" } else { "" },
        files.len()
    );
    let mut results = SearchResults::default();
    for file in files {
        let shown = helix_stdx::path::get_relative_path(&file.path)
            .to_string_lossy()
            .into_owned();
        text.push_str(&format!("\n{HEADER_START}{shown}{HEADER_END}\n"));
        for (line, content) in file.lines {
            text.push_str(&format!(
                "{:>width$}: {content}\n",
                line + 1,
                width = width + 2
            ));
            results.lines.insert((file.path.clone(), line), content);
        }
        results.files.insert(shown, file.path);
    }

    let doc_id = editor.new_file(Action::Replace);
    let view_id = editor.tree.focus;
    let doc = doc_mut!(editor, &doc_id);
    let transaction = Transaction::insert(doc.text(), &Selection::point(0), text.into())
        .with_selection(Selection::point(0));
    doc.apply(&transaction, view_id);
    doc.append_changes_to_history(view_mut!(editor, view_id));
    doc.reset_modified();
    doc.role = Some(BufferRole::SearchResults(results));
    editor.set_status(format!("{count} matching lines"));
}

/// A line of a results buffer.
#[derive(Debug, PartialEq, Eq)]
enum Row<'a> {
    Header(&'a str),
    Line(usize, &'a str),
    Other,
}

fn parse_row(row: &str) -> Row<'_> {
    if let Some(path) = row
        .strip_prefix(HEADER_START)
        .and_then(|row| row.strip_suffix(HEADER_END))
    {
        return Row::Header(path);
    }
    let trimmed = row.trim_start();
    let Some((number, text)) = trimmed.split_once(": ") else {
        // An emptied line: `  12:`.
        return match trimmed.strip_suffix(':').map(str::parse::<usize>) {
            Some(Ok(number)) if number > 0 => Row::Line(number - 1, ""),
            _ => Row::Other,
        };
    };
    match number.parse::<usize>() {
        Ok(number) if number > 0 => Row::Line(number - 1, text),
        _ => Row::Other,
    }
}

/// `:w` in a results buffer: writes its changed lines back.
pub fn write_back(editor: &mut Editor, results_doc: DocumentId) -> anyhow::Result<()> {
    // Taken out while other documents change, put back at the end.
    let Some(BufferRole::SearchResults(mut results)) = doc_mut!(editor, &results_doc).role.take()
    else {
        anyhow::bail!("not a search & replace buffer");
    };
    let text = doc!(editor, &results_doc).text().clone();

    // The changed lines, by file.
    let mut changes: HashMap<PathBuf, Vec<(usize, String, String)>> = HashMap::new();
    let mut file = None;
    for row in text.lines() {
        let row = row.to_string();
        let row = row.trim_end_matches(['\n', '\r']);
        match parse_row(row) {
            Row::Header(shown) => file = results.files.get(shown).cloned(),
            Row::Line(line, new) => {
                let Some(path) = &file else { continue };
                let Some(old) = results.lines.get(&(path.clone(), line)) else {
                    continue;
                };
                if old != new {
                    changes.entry(path.clone()).or_default().push((
                        line,
                        old.clone(),
                        new.to_string(),
                    ));
                }
            }
            Row::Other => {}
        }
    }
    if changes.is_empty() {
        let doc = doc_mut!(editor, &results_doc);
        doc.reset_modified();
        doc.role = Some(BufferRole::SearchResults(results));
        editor.set_status("No lines changed");
        return Ok(());
    }

    let mut written = 0;
    let mut files = 0;
    let mut skipped = 0;
    let mut unsaved = 0;
    let mut paths: Vec<_> = changes.keys().cloned().collect();
    paths.sort();
    let focus = editor.tree.focus;
    let mut saving = Vec::new();
    for path in paths {
        let lines = &changes[&path];
        let already_open = editor.document_by_path(&path).map(|doc| doc.id());
        let doc_id = match already_open {
            Some(id) => id,
            None => match editor.open(&path, Action::Load) {
                Ok(id) => id,
                Err(err) => {
                    editor.set_error(format!("{}: {err}", path.display()));
                    skipped += lines.len();
                    continue;
                }
            },
        };
        let had_unsaved_changes = doc!(editor, &doc_id).is_modified();
        let view_id = editor.get_synced_view_id(doc_id);
        let doc = doc_mut!(editor, &doc_id);
        let doc_text = doc.text().slice(..);
        let mut edits = Vec::new();
        for (line, old, new) in lines {
            if *line >= doc_text.len_lines() {
                skipped += 1;
                continue;
            }
            let current = doc_text.line(*line);
            let start = doc_text.line_to_char(*line);
            let line_ending = helix_core::line_ending::get_line_ending(&current)
                .map_or(0, |ending| ending.len_chars());
            let end = start + current.len_chars() - line_ending;
            if doc_text.slice(start..end) != old.as_str() {
                skipped += 1;
                continue;
            }
            edits.push((start, end, Some(new.as_str().into())));
        }
        if edits.is_empty() {
            continue;
        }
        let count = edits.len();
        edits.sort_by_key(|(start, _, _)| *start);
        let transaction = Transaction::change(doc.text(), edits.into_iter());
        doc.apply(&transaction, view_id);
        doc.append_changes_to_history(view_mut!(editor, view_id));
        for (line, _, new) in lines {
            results.lines.insert((path.clone(), *line), new.clone());
        }
        written += count;
        files += 1;
        // Save, unless it has the user's own unsaved changes.
        if had_unsaved_changes {
            unsaved += 1;
        } else if let Err(err) = editor.save::<PathBuf>(doc_id, None, false) {
            editor.set_error(format!("{}: {err}", path.display()));
        } else {
            saving.push(doc_id);
        }
    }
    editor.focus(focus);
    let doc = doc_mut!(editor, &results_doc);
    doc.reset_modified();
    doc.role = Some(BufferRole::SearchResults(results));

    let mut status = format!(
        "Wrote {written} line{} in {files} file{}",
        if written == 1 { "" } else { "s" },
        if files == 1 { "" } else { "s" }
    );
    if skipped > 0 {
        status.push_str(&format!(", skipped {skipped} changed since the search"));
    }
    if unsaved > 0 {
        status.push_str(&format!(", {unsaved} with unsaved changes left unsaved"));
    }
    // Shown once the files are saved, rather than a message for each.
    if saving.is_empty() {
        editor.set_status(status);
    } else {
        editor.status_after_saves = Some((saving, status));
    }
    Ok(())
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn rows_are_parsed() {
        assert_eq!(parse_row("── src/main.rs ──"), Row::Header("src/main.rs"));
        assert_eq!(
            parse_row("  12: let x = a: b;"),
            Row::Line(11, "let x = a: b;")
        );
        assert_eq!(
            parse_row("   3:     indented"),
            Row::Line(2, "    indented")
        );
        assert_eq!(parse_row("   3:"), Row::Line(2, ""));
        assert_eq!(parse_row("12 lines matching x"), Row::Other);
        assert_eq!(parse_row(""), Row::Other);
        assert_eq!(parse_row("  0: nope"), Row::Other);
    }
}
