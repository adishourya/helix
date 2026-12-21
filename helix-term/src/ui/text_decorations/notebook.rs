use std::collections::HashMap;
use std::sync::Arc;

use helix_core::{Position, RopeSlice};
use helix_view::graphics::{Modifier, Rect};
use helix_view::images::{self, ImageRegistry};
use helix_view::notebook::output::OutputKind;
use helix_view::notebook::{parse_marker, Placement};
use helix_view::theme::Style;
use helix_view::{Document, Theme, View};
use parking_lot::Mutex;

use crate::ui::document::{LinePos, TextRenderer};
use crate::ui::text_decorations::Decoration;

/// Draws the rest of each `# %%` line as a rule marking the start of a cell, ending in the
/// cell's execution count.
pub struct CellMarkers<'a> {
    text: RopeSlice<'a>,
    style: Style,
    /// Execution count (or other state) shown at the end of a marker line, by line.
    labels: HashMap<usize, String>,
}

impl<'a> CellMarkers<'a> {
    /// Cell markers are only shown in notebooks and in documents with `#` comments.
    pub fn new(doc: &'a Document, theme: &Theme) -> Option<Self> {
        let has_hash_comments = doc
            .language_config()
            .and_then(|config| config.comment_tokens.as_ref())
            .is_some_and(|tokens| tokens.iter().any(|token| token == "#"));
        if doc.notebook.is_none() && !has_hash_comments {
            return None;
        }
        let text = doc.text().slice(..);
        let labels = doc
            .notebook
            .iter()
            .flat_map(|notebook| notebook.cells())
            .filter_map(|cell| {
                let label = cell.label()?;
                Some((
                    text.char_to_line(cell.anchor().min(text.len_chars())),
                    label,
                ))
            })
            .collect();
        Some(Self {
            text,
            style: theme
                .try_get("ui.notebook.cell")
                .unwrap_or_else(|| theme.get("ui.virtual.indent-guide")),
            labels,
        })
    }
}

impl Decoration for CellMarkers<'_> {
    fn render_virt_lines(
        &mut self,
        renderer: &mut TextRenderer,
        pos: LinePos,
        virt_off: Position,
    ) -> Position {
        if parse_marker(self.text.line(pos.doc_line)).is_none() {
            return Position::new(0, 0);
        }
        // The line's width includes its line ending, which leaves a space before the rule.
        let start = virt_off.col;
        let end = renderer.offset.col + renderer.viewport.width as usize;
        if start >= end {
            return Position::new(0, 0);
        }
        let label = self
            .labels
            .get(&pos.doc_line)
            .map(|label| format!(" {label}"))
            .unwrap_or_default();
        let label_width = label.chars().count();
        let rule_width = (end - start).saturating_sub(label_width);
        let rule = "─".repeat(rule_width) + label.as_str();

        // Only the part right of the horizontal scroll position is visible.
        let skip = renderer.offset.col.saturating_sub(start);
        let visible: String = rule.chars().skip(skip).collect();
        let x = renderer.viewport.x + (start + skip - renderer.offset.col) as u16;
        renderer.set_string(x, pos.visual_line, &visible, self.style);
        Position::new(0, end - virt_off.col)
    }
}

/// Draws cell outputs into the rows reserved below their cells by
/// [`helix_view::notebook::output::OutputAnnotations`].
pub struct CellOutputs<'a> {
    placements: Arc<Vec<Placement>>,
    /// For each placement (by index), sorted: the document line it is drawn below. That is its
    /// own line, or the first line of the fold hiding it, since a folded cell keeps its
    /// outputs.
    shown_below: Vec<(usize, usize)>,
    images: &'a Mutex<ImageRegistry>,
    bar_style: Style,
    text_style: Style,
    stderr_style: Style,
    error_style: Style,
    /// Background of output rows, so outputs stand apart from code.
    row_style: Option<Style>,
}

impl<'a> CellOutputs<'a> {
    pub fn new(
        doc: &Document,
        view: &View,
        theme: &Theme,
        images: &'a Mutex<ImageRegistry>,
    ) -> Option<Self> {
        let notebook = doc.notebook.as_ref()?;
        let config = doc.config.load();
        let layout = view.notebook_layout(doc, &config.notebook);
        let placements = notebook.placements(doc.text().slice(..), layout);
        if placements.is_empty() {
            return None;
        }
        let text = doc.text().slice(..);
        let folds = doc.folds(view.id);
        let mut shown_below: Vec<(usize, usize)> = placements
            .iter()
            .enumerate()
            .map(|(i, placement)| {
                // Folds are sorted by start, outermost first.
                let line = folds
                    .iter()
                    .find(|fold| fold.start < placement.anchor && placement.anchor <= fold.end)
                    .map_or(placement.line, |fold| text.char_to_line(fold.start));
                (line, i)
            })
            .collect();
        shown_below.sort_unstable();
        let bar_style = theme
            .try_get("ui.notebook.output")
            .unwrap_or_else(|| theme.get("ui.virtual.inlay-hint"));
        let row_style = super::rows::output_row_style(theme, &config.notebook);
        // The row style's foreground, if any, colors output text.
        let text_style = match row_style.and_then(|style| style.fg) {
            Some(fg) => theme.get("ui.text").fg(fg),
            None => theme.get("ui.text"),
        };
        Some(Self {
            placements,
            shown_below,
            images,
            bar_style,
            row_style: row_style.map(|style| Style { fg: None, ..style }),
            text_style,
            stderr_style: theme.get("warning"),
            error_style: theme.get("error"),
        })
    }
}

impl Decoration for CellOutputs<'_> {
    fn render_virt_lines(
        &mut self,
        renderer: &mut TextRenderer,
        pos: LinePos,
        virt_off: Position,
    ) -> Position {
        let first = self
            .shown_below
            .partition_point(|&(line, _)| line < pos.doc_line);
        let mut height = 0;
        for &(line, i) in &self.shown_below[first..] {
            if line != pos.doc_line {
                break;
            }
            height += self.render_placement(
                renderer,
                &self.placements[i],
                pos.visual_line + (virt_off.row + height) as u16,
            );
        }
        Position::new(height, 0)
    }
}

impl CellOutputs<'_> {
    /// Draws the outputs of `placement` from screen row `row`, returning the rows they take.
    fn render_placement(
        &self,
        renderer: &mut TextRenderer,
        placement: &Placement,
        first: u16,
    ) -> usize {
        let dim = |style: Style| {
            if placement.stale {
                style.add_modifier(Modifier::DIM)
            } else {
                style
            }
        };
        let width = renderer.viewport.width as usize;
        let mut row = first;
        if let Some(row_style) = self.row_style {
            let viewport = renderer.viewport;
            // Rows below the view are left alone (they'd be the statusline's).
            let visible_end = (renderer.offset.row as u16).saturating_add(viewport.height);
            let height = (placement.height() as u16).min(visible_end.saturating_sub(first));
            renderer.set_style(
                Rect::new(viewport.x, first, viewport.width, height),
                row_style,
            );
        }
        for block in &placement.blocks {
            let style = dim(match block.kind {
                OutputKind::Text => self.text_style,
                OutputKind::Stderr => self.stderr_style,
                OutputKind::Error => self.error_style,
            });
            if let Some(image) = &block.image {
                let id = self
                    .images
                    .lock()
                    .id(&image.png_base64, image.cols, image.rows);
                let style = Style::default().fg(images::id_color(id));
                for image_row in 0..image.rows {
                    let x = renderer.viewport.x;
                    renderer.set_string(x, row, "│ ", dim(self.bar_style));
                    let cells: String = (0..image.cols)
                        .map(|col| images::placeholder(image_row, col))
                        .collect();
                    renderer.set_string(x + 2, row, &cells, style);
                    row += 1;
                }
                continue;
            }
            for line in &block.lines {
                let x = renderer.viewport.x;
                renderer.set_string(x, row, "│ ", dim(self.bar_style));
                renderer.set_string_truncated(
                    x + 2,
                    row,
                    line,
                    width.saturating_sub(2),
                    |_| style,
                    true,
                    false,
                );
                row += 1;
            }
        }
        placement.height()
    }
}
