//! Jupyter notebooks as text: an `.ipynb` file is edited as a script in the "percent" format
//! used by jupytext and many editors, where each cell starts with a `# %%` line:
//!
//! ```text
//! # %%
//! import numpy as np
//!
//! # %% [markdown]
//! # # Title
//! # Some *markdown*
//! ```
//!
//! Markdown and raw cells are commented out. Everything the text can't represent (cell ids,
//! metadata, outputs, notebook metadata) is kept in a [`Notebook`] next to the document and put
//! back when saving. Cells are tracked through edits by an anchor on their `# %%` line.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

pub mod kernel;
pub mod latex;
pub mod output;
pub use output::{LayoutOptions, Placement};

/// A key identifying a cell while Helix runs, e.g. to send a kernel's outputs to it.
fn next_cell_key() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

use helix_core::{ChangeSet, Rope, RopeSlice};
use serde_json::{Map, Value};

/// The kind of a cell, written after the `# %%` marker for anything but code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    Code,
    Markdown,
    Raw,
}

impl CellKind {
    fn from_json(cell_type: &str) -> Self {
        match cell_type {
            "markdown" => Self::Markdown,
            "raw" => Self::Raw,
            _ => Self::Code,
        }
    }

    fn json_name(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Markdown => "markdown",
            Self::Raw => "raw",
        }
    }

    fn marker(self) -> &'static str {
        match self {
            Self::Code => "# %%",
            Self::Markdown => "# %% [markdown]",
            Self::Raw => "# %% [raw]",
        }
    }
}

/// A `# %%` line in the text, or the text before the first one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellRange {
    pub kind: CellKind,
    /// Line of the `# %%` marker, `None` for text before the first marker.
    pub marker_line: Option<usize>,
    /// Lines of the cell's body (after the marker, up to the next marker).
    pub body: std::ops::Range<usize>,
}

/// Returns the cell kind if `line` is a `# %%` cell marker (`#%%` also works).
pub fn parse_marker(line: RopeSlice) -> Option<CellKind> {
    let mut chars = line.chars().skip_while(|c| *c == ' ' || *c == '\t');
    if chars.next() != Some('#') {
        return None;
    }
    let mut chars = chars.skip_while(|c| *c == ' ').peekable();
    if chars.next() != Some('%') || chars.next() != Some('%') {
        return None;
    }
    // `# %%%` is not a marker.
    if chars.peek() == Some(&'%') {
        return None;
    }
    let rest: String = chars.collect();
    let rest = rest.trim();
    Some(if rest.contains("[markdown]") || rest.contains("[md]") {
        CellKind::Markdown
    } else if rest.contains("[raw]") {
        CellKind::Raw
    } else {
        CellKind::Code
    })
}

/// The fold of the code of the cell whose `# %%` marker is on `line`: from the marker (which
/// stays visible) to the cell's last non-blank line, so the blank line separating it from the
/// next cell stays. `None` if `line` is not a marker or the cell is empty.
pub fn cell_fold_range(text: RopeSlice, line: usize) -> Option<std::ops::Range<usize>> {
    if line >= text.len_lines() || parse_marker(text.line(line)).is_none() {
        return None;
    }
    let next_marker = (line + 1..text.len_lines())
        .find(|&l| parse_marker(text.line(l)).is_some())
        .unwrap_or(text.len_lines());
    let last = (line + 1..next_marker)
        .rev()
        .find(|&l| text.line(l).chars().any(|c| !c.is_whitespace()))?;
    helix_core::fold::fold_range_for_lines(text, line, last)
}

/// The folds of all cells of `text` with code, see [`cell_fold_range`].
pub fn all_cell_fold_ranges(text: RopeSlice) -> Vec<std::ops::Range<usize>> {
    cell_ranges(text)
        .iter()
        .filter_map(|range| cell_fold_range(text, range.marker_line?))
        .collect()
}

/// Lines of `text`, without line endings. A final line ending doesn't start another line.
fn lines(text: RopeSlice<'_>) -> impl Iterator<Item = RopeSlice<'_>> {
    let len = text.len_lines();
    let len = if len > 1 && text.line(len - 1).len_chars() == 0 {
        len - 1
    } else {
        len
    };
    text.lines().take(len).map(|line| {
        let end = line.len_chars()
            - helix_core::line_ending::get_line_ending(&line)
                .map_or(0, |ending| ending.len_chars());
        line.slice(..end)
    })
}

/// Splits the text into cells at `# %%` markers.
pub fn cell_ranges(text: RopeSlice) -> Vec<CellRange> {
    let mut cells: Vec<CellRange> = Vec::new();
    let mut line_count = 0;
    for (line_idx, line) in lines(text).enumerate() {
        line_count = line_idx + 1;
        if let Some(kind) = parse_marker(line) {
            if let Some(last) = cells.last_mut() {
                last.body.end = line_idx;
            } else if line_idx > 0 {
                cells.push(CellRange {
                    kind: CellKind::Code,
                    marker_line: None,
                    body: 0..line_idx,
                });
            }
            cells.push(CellRange {
                kind,
                marker_line: Some(line_idx),
                body: line_idx + 1..line_idx + 1,
            });
        }
    }
    match cells.last_mut() {
        Some(last) => last.body.end = line_count,
        None if line_count > 0 => cells.push(CellRange {
            kind: CellKind::Code,
            marker_line: None,
            body: 0..line_count,
        }),
        None => {}
    }
    cells
}

/// The source of a cell as stored in the notebook: the body without the blank line separating
/// it from the next cell, and without the comment prefix of markdown and raw cells.
pub fn cell_source(text: RopeSlice, range: &CellRange, is_last: bool) -> String {
    let mut body: Vec<RopeSlice> = lines(text)
        .skip(range.body.start)
        .take(range.body.len())
        .collect();
    if !is_last && body.last().is_some_and(|line| line.len_chars() == 0) {
        body.pop();
    }
    let body = body.into_iter().map(|line| {
        let line = String::from(line);
        if range.kind == CellKind::Code {
            return line;
        }
        match line.strip_prefix("# ") {
            Some(line) => line.to_string(),
            None => line.strip_prefix('#').unwrap_or(&line).to_string(),
        }
    });
    body.collect::<Vec<_>>().join("\n")
}

fn hash_source(source: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

/// Whether a cell is waiting for or being run by the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CellStatus {
    #[default]
    Idle,
    Queued,
    Running,
}

#[derive(Debug, Clone)]
pub struct Cell {
    pub kind: CellKind,
    pub status: CellStatus,
    /// Identifies the cell while Helix runs (cell ids are optional in older notebooks).
    pub key: u64,
    pub id: Option<String>,
    /// Everything else in the cell's JSON (metadata, attachments, ...).
    extra: Map<String, Value>,
    /// nbformat output objects.
    pub outputs: Vec<Value>,
    pub execution_count: Option<u64>,
    /// Char index at the end of the `# %%` line (before its line ending), or at the start of
    /// the text for a cell without a marker. Kept on the marker line through edits: the end
    /// rather than the start keeps it there when lines are inserted above or below.
    anchor: usize,
    /// Hash of the source the outputs were produced from, to tell if they are out of date.
    outputs_source: Option<u64>,
}

impl Cell {
    fn new(kind: CellKind, anchor: usize) -> Self {
        Self {
            kind,
            status: CellStatus::Idle,
            key: next_cell_key(),
            id: Some(new_cell_id()),
            extra: Map::new(),
            outputs: Vec::new(),
            execution_count: None,
            anchor,
            outputs_source: None,
        }
    }

    /// Char index on the cell's `# %%` line (0 for text before the first marker).
    pub fn anchor(&self) -> usize {
        self.anchor
    }

    /// Shown at the end of the marker line: `[*]` while queued or running, otherwise the
    /// execution count like Jupyter.
    pub fn label(&self) -> Option<String> {
        match self.status {
            CellStatus::Queued | CellStatus::Running => Some("[*]".to_string()),
            CellStatus::Idle => self.execution_count.map(|count| format!("[{count}]")),
        }
    }

    /// Whether the outputs were produced by a different source than `source`.
    pub fn is_stale(&self, source: &str) -> bool {
        self.outputs_source
            .is_some_and(|hash| hash != hash_source(source))
    }

    /// Clears the outputs, which will be produced by `source`.
    pub fn start_execution(&mut self, source: &str) {
        self.outputs.clear();
        self.execution_count = None;
        self.outputs_source = Some(hash_source(source));
    }

    /// Adds an output from the kernel, appending to the previous output if both are text of
    /// the same stream, like Jupyter does.
    pub fn push_output(&mut self, output: Value) {
        let stream_name = |output: &Value| {
            (output.get("output_type")? == "stream")
                .then(|| output.get("name")?.as_str().map(str::to_string))
                .flatten()
        };
        if let (Some(last), Some(name)) = (self.outputs.last_mut(), stream_name(&output)) {
            if stream_name(last).as_deref() == Some(name.as_str()) {
                let text =
                    output::multiline(&last["text"]) + output::multiline(&output["text"]).as_str();
                last["text"] = text.into();
                return;
            }
        }
        self.outputs.push(output);
    }

    /// Whether the outputs are folded into one line: JupyterLab's
    /// `metadata.jupyter.outputs_hidden`, so it is kept in the `.ipynb` file.
    pub fn outputs_hidden(&self) -> bool {
        self.extra
            .get("metadata")
            .and_then(|metadata| metadata.pointer("/jupyter/outputs_hidden"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_outputs_hidden(&mut self, hidden: bool) {
        let metadata = self
            .extra
            .entry("metadata")
            .or_insert_with(|| Map::new().into());
        let Some(metadata) = metadata.as_object_mut() else {
            return;
        };
        if hidden {
            let jupyter = metadata
                .entry("jupyter")
                .or_insert_with(|| Map::new().into());
            if let Some(jupyter) = jupyter.as_object_mut() {
                jupyter.insert("outputs_hidden".into(), true.into());
            }
        } else if let Some(jupyter) = metadata.get_mut("jupyter").and_then(Value::as_object_mut) {
            jupyter.remove("outputs_hidden");
            // Leave the file as it was before the outputs were hidden.
            if jupyter.is_empty() {
                metadata.remove("jupyter");
            }
        }
    }

    /// Removes the outputs and the execution count.
    pub fn clear_outputs(&mut self) {
        self.outputs.clear();
        self.execution_count = None;
        self.outputs_source = None;
    }
}

/// A random cell id like nbformat's (8 hex digits are plenty within a notebook).
fn new_cell_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (nanos, std::process::id(), &nanos as *const _ as usize).hash(&mut hasher);
    format!("{:08x}", hasher.finish() as u32)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotebookKind {
    /// Backed by an `.ipynb` file.
    Ipynb,
    /// A script with `# %%` cells: outputs only live in memory.
    Script,
}

#[derive(Debug, Clone)]
pub struct Notebook {
    pub kind: NotebookKind,
    /// The notebook's JSON without `cells`.
    json: Map<String, Value>,
    /// One cell per `# %%` marker in the text, in order.
    cells: Vec<Cell>,
    /// Cells whose marker was deleted, kept so that undoing the deletion brings back their
    /// outputs. Never saved.
    orphans: Vec<Cell>,
    /// Where outputs are shown, computed with some options. Cleared whenever the text or the
    /// cells change.
    placements: RefCell<Option<(LayoutOptions, Arc<Vec<Placement>>)>>,
}

impl Notebook {
    /// Parses an `.ipynb` file into the text to edit and the rest of the notebook.
    pub fn parse(json: &str) -> anyhow::Result<(String, Notebook)> {
        let Value::Object(mut json) = serde_json::from_str(json)? else {
            anyhow::bail!("a notebook must be a JSON object");
        };
        let Some(Value::Array(cells_json)) = json.remove("cells") else {
            anyhow::bail!("a notebook must have a list of cells");
        };

        let mut text = String::new();
        // Length of `text` in chars.
        let mut chars = 0;
        let mut push = |text: &mut String, s: &str| {
            text.push_str(s);
            chars += s.chars().count();
            chars
        };
        let mut cells = Vec::with_capacity(cells_json.len());
        for (i, cell) in cells_json.into_iter().enumerate() {
            let Value::Object(mut cell) = cell else {
                anyhow::bail!("cell {i} is not a JSON object");
            };
            let kind = CellKind::from_json(
                cell.get("cell_type")
                    .and_then(Value::as_str)
                    .unwrap_or("code"),
            );
            let source = match cell.remove("source") {
                Some(Value::String(source)) => source,
                Some(Value::Array(lines)) => lines
                    .iter()
                    .map(|line| line.as_str().unwrap_or_default())
                    .collect(),
                _ => String::new(),
            };
            let outputs = match cell.remove("outputs") {
                Some(Value::Array(outputs)) => outputs,
                _ => Vec::new(),
            };
            let execution_count = cell.remove("execution_count").and_then(|n| n.as_u64());
            let id = match cell.remove("id") {
                Some(Value::String(id)) => Some(id),
                _ => None,
            };
            cell.remove("cell_type");

            if i > 0 {
                push(&mut text, "\n");
            }
            let anchor = push(&mut text, kind.marker());
            push(&mut text, "\n");
            let body = match kind {
                CellKind::Code => source.clone(),
                _ => source
                    .split('\n')
                    .map(|line| {
                        if line.is_empty() {
                            "#".to_string()
                        } else {
                            format!("# {line}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            if !source.is_empty() {
                push(&mut text, &body);
                push(&mut text, "\n");
            }

            cells.push(Cell {
                kind,
                status: CellStatus::Idle,
                key: next_cell_key(),
                id,
                extra: cell,
                outputs_source: (!outputs.is_empty() || execution_count.is_some())
                    .then(|| hash_source(&source)),
                outputs,
                execution_count,
                anchor,
            });
        }

        let notebook = Notebook {
            kind: NotebookKind::Ipynb,
            json,
            cells,
            orphans: Vec::new(),
            placements: RefCell::default(),
        };
        Ok((text, notebook))
    }

    /// A notebook for a script with `# %%` cells, whose outputs are never saved.
    pub fn script(text: RopeSlice) -> Notebook {
        let mut notebook = Notebook {
            kind: NotebookKind::Script,
            json: Map::new(),
            cells: Vec::new(),
            orphans: Vec::new(),
            placements: RefCell::default(),
        };
        notebook.sync(text);
        notebook
    }

    /// The language of the notebook's code cells.
    pub fn language(&self) -> Option<&str> {
        let metadata = self.json.get("metadata")?;
        metadata
            .pointer("/kernelspec/language")
            .or_else(|| metadata.pointer("/language_info/name"))
            .and_then(Value::as_str)
    }

    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    pub fn cells_mut(&mut self) -> &mut [Cell] {
        self.placements.take();
        &mut self.cells
    }

    /// Where the outputs of each cell with outputs are shown in `text`.
    pub fn placements(&self, text: RopeSlice, options: LayoutOptions) -> Arc<Vec<Placement>> {
        if let Some((cached_options, placements)) = &*self.placements.borrow() {
            if *cached_options == options {
                return placements.clone();
            }
        }
        let ranges = cell_ranges(text);
        let last = ranges.len().saturating_sub(1);
        let placements: Vec<Placement> = self
            .cells
            .iter()
            .zip(&ranges)
            .enumerate()
            .filter(|(_, (cell, _))| cell.kind == CellKind::Code && !cell.outputs.is_empty())
            .filter_map(|(i, (cell, range))| {
                let mut blocks = output::blocks(&cell.outputs, options);
                if blocks.is_empty() {
                    return None;
                }
                if cell.outputs_hidden() {
                    blocks = vec![output::folded(&blocks)];
                }
                // Below the last non-blank line, so the blank line separating cells stays
                // between the outputs and the next cell.
                let line = range
                    .body
                    .clone()
                    .rev()
                    .find(|&line| text.line(line).chars().any(|c| !c.is_whitespace()))
                    .or(range.marker_line)?;
                let line_slice = text.line(line);
                let ending = helix_core::line_ending::get_line_ending(&line_slice)
                    .map_or(0, |ending| ending.len_chars());
                let source = cell_source(text, range, i == last);
                Some(Placement {
                    line,
                    anchor: text.line_to_char(line) + line_slice.len_chars() - ending,
                    stale: cell.is_stale(&source),
                    blocks,
                })
            })
            .collect();
        let placements = Arc::new(placements);
        *self.placements.borrow_mut() = Some((options, placements.clone()));
        placements
    }

    /// Moves the cell anchors through `changes`, then matches the cells to the `# %%` markers in
    /// the changed `text`.
    pub fn apply(&mut self, changes: &ChangeSet, text: RopeSlice) {
        use helix_core::Assoc;
        // Orphans are interleaved with the cells: sort so that all anchors map the same way.
        let mut anchors: Vec<&mut usize> = self
            .cells
            .iter_mut()
            .chain(self.orphans.iter_mut())
            .map(|cell| &mut cell.anchor)
            .collect();
        anchors.sort_by_key(|anchor| **anchor);
        changes.update_positions(anchors.into_iter().map(|anchor| (anchor, Assoc::Before)));
        self.sync(text);
    }

    /// Matches the cells to the `# %%` markers in `text`: a cell whose anchor is on a marker's
    /// line belongs to it, markers without one get a new cell and cells without a marker become
    /// orphans.
    pub fn sync(&mut self, text: RopeSlice) {
        self.placements.take();
        let mut available: Vec<Cell> = self.cells.drain(..).chain(self.orphans.drain(..)).collect();
        let anchor_line = |anchor: usize| text.char_to_line(anchor.min(text.len_chars()));

        for range in cell_ranges(text) {
            let (line, anchor) = match range.marker_line {
                Some(line) => {
                    let line_slice = text.line(line);
                    let ending = helix_core::line_ending::get_line_ending(&line_slice)
                        .map_or(0, |ending| ending.len_chars());
                    (
                        Some(line),
                        text.line_to_char(line) + line_slice.len_chars() - ending,
                    )
                }
                None => (None, 0),
            };
            let found = available.iter().position(|cell| match line {
                Some(line) => anchor_line(cell.anchor) == line,
                // Markers are at least 3 chars long, so only a cell without one has anchor 0.
                None => cell.anchor == 0,
            });
            let mut cell = match found {
                Some(i) => available.remove(i),
                None => Cell::new(range.kind, anchor),
            };
            cell.kind = range.kind;
            cell.anchor = anchor;
            self.cells.push(cell);
        }
        self.orphans = available;
    }

    /// The current cells of `text` with their ranges, in order.
    pub fn cells_with_ranges<'a>(
        &'a self,
        text: RopeSlice<'a>,
    ) -> impl Iterator<Item = (&'a Cell, CellRange)> + 'a {
        self.cells.iter().zip(cell_ranges(text))
    }

    /// Index of the cell containing `line`.
    pub fn cell_at_line(&self, text: RopeSlice, line: usize) -> Option<usize> {
        cell_ranges(text)
            .iter()
            .rposition(|range| range.marker_line.unwrap_or(range.body.start) <= line)
    }

    /// The `.ipynb` JSON for `text`, formatted like Jupyter does to keep diffs small.
    pub fn serialize(&self, text: &Rope) -> String {
        let text = text.slice(..);
        let ranges = cell_ranges(text);
        let last = ranges.len().saturating_sub(1);
        let cells: Vec<Value> = ranges
            .iter()
            .enumerate()
            .zip(&self.cells)
            .map(|((i, range), cell)| {
                let source = cell_source(text, range, i == last);
                let mut json = cell.extra.clone();
                json.insert("cell_type".into(), cell.kind.json_name().into());
                if let Some(id) = &cell.id {
                    json.insert("id".into(), id.clone().into());
                }
                json.entry("metadata").or_insert_with(|| Map::new().into());
                json.insert("source".into(), source_lines(&source));
                if cell.kind == CellKind::Code {
                    json.insert(
                        "execution_count".into(),
                        cell.execution_count.map_or(Value::Null, Value::from),
                    );
                    let outputs: Vec<Value> = cell
                        .outputs
                        .iter()
                        .cloned()
                        .map(split_output_lines)
                        .collect();
                    json.insert("outputs".into(), outputs.into());
                }
                Value::Object(json)
            })
            .collect();

        let mut json = self.json.clone();
        json.insert("cells".into(), cells.into());
        let mut out = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(b" ");
        let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
        serde::Serialize::serialize(&Value::Object(json), &mut serializer)
            .expect("serializing JSON values can't fail");
        let mut out = String::from_utf8(out).expect("serde_json writes UTF-8");
        out.push('\n');
        out
    }
}

/// Stores the multiline strings of an output as lists of lines, like nbformat does when
/// writing: stream text and text-like data (images stay strings).
fn split_output_lines(mut output: Value) -> Value {
    let split = |value: &mut Value| {
        if let Value::String(text) = value {
            *value = source_lines(text);
        }
    };
    if output.get("output_type").and_then(Value::as_str) == Some("stream") {
        if let Some(text) = output.get_mut("text") {
            split(text);
        }
    }
    if let Some(Value::Object(data)) = output.get_mut("data") {
        for (mime, value) in data.iter_mut() {
            if mime.starts_with("text/")
                || mime == "application/javascript"
                || mime == "image/svg+xml"
            {
                split(value);
            }
        }
    }
    output
}

/// nbformat stores sources as a list of lines that keep their line endings.
fn source_lines(source: &str) -> Value {
    source
        .split_inclusive('\n')
        .map(|line| Value::from(line.to_string()))
        .collect::<Vec<_>>()
        .into()
}

#[cfg(test)]
mod test;
