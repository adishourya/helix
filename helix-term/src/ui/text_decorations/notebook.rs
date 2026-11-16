use std::collections::HashMap;

use helix_core::{Position, RopeSlice};
use helix_view::notebook::parse_marker;
use helix_view::theme::Style;
use helix_view::{Document, Theme};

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
