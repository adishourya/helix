//! Draws code lenses in the rows reserved above their lines by
//! [`helix_view::code_lens::CodeLensAnnotations`] (at the end of the line for the first line).

use helix_core::{unicode::width::UnicodeWidthStr, Position, RopeSlice};
use helix_view::{code_lens::CodeLens, graphics::Style, Document, Theme, View};

use crate::ui::document::{LinePos, TextRenderer};
use crate::ui::text_decorations::Decoration;

pub const SEPARATOR: &str = " │ ";

/// One line's lenses as drawn.
pub struct LensRow {
    /// The line the lenses belong to.
    pub line: usize,
    /// The visible document line the row is drawn below (the line before, or the first line of
    /// the fold hiding it).
    below: Option<usize>,
    /// The column the row starts at: the line's indentation.
    pub indent: usize,
    /// The indices of the lenses in the document's list, in the order drawn.
    pub lenses: Vec<usize>,
    pub text: String,
}

/// The rows of the lenses of `doc`, by line.
pub fn lens_rows(doc: &Document, view: &View) -> Vec<LensRow> {
    let text = doc.text().slice(..);
    let folds = doc.folds(view.id);
    let tab_width = doc.tab_width();
    let mut rows: Vec<LensRow> = Vec::new();
    for (i, lens) in doc.code_lenses.iter().enumerate() {
        let line = lens.line(text);
        match rows.last_mut() {
            Some(row) if row.line == line => row.lenses.push(i),
            _ => rows.push(LensRow {
                line,
                below: below(text, folds, line),
                indent: indent_width(text.line(line), tab_width),
                lenses: vec![i],
                text: String::new(),
            }),
        }
    }
    for row in &mut rows {
        row.text = row
            .lenses
            .iter()
            .map(|&i| doc.code_lenses[i].title.as_str())
            .collect::<Vec<_>>()
            .join(SEPARATOR);
    }
    rows
}

fn below(text: RopeSlice, folds: &[std::ops::Range<usize>], line: usize) -> Option<usize> {
    let anchor = text.line_to_char(line).checked_sub(1)?;
    let fold = folds
        .iter()
        .find(|fold| fold.start <= anchor && anchor < fold.end);
    match fold {
        // The line itself is folded away.
        Some(fold) if fold.end > anchor + 1 => None,
        Some(fold) => Some(text.char_to_line(fold.start)),
        None => Some(line - 1),
    }
}

fn indent_width(line: RopeSlice, tab_width: usize) -> usize {
    let mut width = 0;
    for c in line.chars() {
        match c {
            ' ' => width += 1,
            '\t' => width += tab_width - width % tab_width,
            _ => break,
        }
    }
    width
}

/// Which lens of `row` column `col` (counted from the row's indentation) is on.
pub fn lens_at_column(row: &LensRow, lenses: &[CodeLens], col: usize) -> Option<usize> {
    let mut start = 0;
    for &i in &row.lenses {
        let width = lenses[i].title.width();
        if col < start + width {
            return Some(i);
        }
        start += width + SEPARATOR.width();
        if col < start {
            return None;
        }
    }
    None
}

pub fn lens_style(theme: &Theme) -> Style {
    ["ui.virtual.code-lens", "ui.virtual.inlay-hint", "comment"]
        .into_iter()
        .find_map(|scope| theme.try_get(scope))
        .unwrap_or_default()
}

pub struct CodeLenses {
    rows: Vec<LensRow>,
    style: Style,
}

impl CodeLenses {
    pub fn new(doc: &Document, view: &View, theme: &Theme) -> Option<Self> {
        if doc.code_lenses.is_empty() {
            return None;
        }
        Some(Self {
            rows: lens_rows(doc, view),
            style: lens_style(theme),
        })
    }
}

impl Decoration for CodeLenses {
    fn render_virt_lines(
        &mut self,
        renderer: &mut TextRenderer,
        pos: LinePos,
        virt_off: Position,
    ) -> Position {
        if !pos.is_last_visual_line {
            return Position::new(0, 0);
        }
        // The first line's lenses: at its end.
        if pos.doc_line == 0 {
            if let Some(row) = self.rows.first().filter(|row| row.line == 0) {
                let start = virt_off.col + 2;
                if !renderer.column_in_bounds(start, 1) {
                    return Position::new(0, 0);
                }
                let x = renderer.viewport.x + (start - renderer.offset.col) as u16;
                let width = renderer.viewport.right().saturating_sub(x) as usize;
                renderer.set_stringn(x, pos.visual_line, &row.text, width, self.style);
                return Position::new(0, 2 + row.text.width().min(width));
            }
        }
        let Some(row) = self
            .rows
            .iter()
            .find(|row| row.line > 0 && row.below == Some(pos.doc_line))
        else {
            return Position::new(0, 0);
        };
        let y = pos.visual_line + virt_off.row as u16;
        // Horizontal scrolling moves the row with the text.
        let skip = renderer.offset.col.saturating_sub(row.indent);
        let visible: String = row.text.chars().skip(skip).collect();
        let x = renderer.viewport.x + (row.indent + skip - renderer.offset.col) as u16;
        let width = renderer.viewport.right().saturating_sub(x) as usize;
        renderer.set_stringn(x, y, &visible, width, self.style);
        Position::new(1, 0)
    }
}
