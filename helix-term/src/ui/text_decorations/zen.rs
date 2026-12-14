//! Zen mode: dims every line outside the paragraph of the cursor.

use std::ops::Range;

use helix_core::{Position, RopeSlice};
use helix_view::graphics::Rect;
use helix_view::theme::Style;
use helix_view::Theme;

use crate::ui::document::{LinePos, TextRenderer};
use crate::ui::text_decorations::rows::mixed_fg;
use crate::ui::text_decorations::Decoration;

/// How far the default dimmed text color is moved from `ui.text` towards the background.
pub const ZEN_DIM: f32 = 0.55;

pub struct ZenDim {
    focus: Range<usize>,
    style: Style,
}

impl ZenDim {
    pub fn new(text: RopeSlice, cursor_line: usize, theme: &Theme) -> Self {
        let style = theme
            .try_get_exact("ui.zen.dim")
            .unwrap_or_else(|| mixed_fg(theme, ZEN_DIM));
        Self {
            focus: paragraph(text, cursor_line),
            style,
        }
    }
}

fn is_blank(text: RopeSlice, line: usize) -> bool {
    text.line(line).chars().all(char::is_whitespace)
}

/// The lines of the paragraph (run of non-blank lines) containing `line`, or just `line` if it
/// is blank.
pub fn paragraph(text: RopeSlice, line: usize) -> Range<usize> {
    let len = text.len_lines();
    let line = line.min(len.saturating_sub(1));
    if is_blank(text, line) {
        return line..line + 1;
    }
    let mut start = line;
    while start > 0 && !is_blank(text, start - 1) {
        start -= 1;
    }
    let mut end = line + 1;
    while end < len && !is_blank(text, end) {
        end += 1;
    }
    start..end
}

impl Decoration for ZenDim {
    // After the line's text is drawn, so the foreground overrides syntax colors.
    fn render_virt_lines(
        &mut self,
        renderer: &mut TextRenderer,
        pos: LinePos,
        _virt_off: Position,
    ) -> Position {
        if !self.focus.contains(&pos.doc_line) {
            let viewport = renderer.viewport;
            renderer.set_style(
                Rect::new(viewport.x, pos.visual_line, viewport.width, 1),
                self.style,
            );
        }
        Position::new(0, 0)
    }
}

#[cfg(test)]
mod test {
    use super::paragraph;
    use helix_core::Rope;

    #[test]
    fn paragraphs() {
        let text = Rope::from_str("a\nb\n\n  c\n\td\n   \ne\n");
        let text = text.slice(..);
        assert_eq!(paragraph(text, 0), 0..2);
        assert_eq!(paragraph(text, 1), 0..2);
        assert_eq!(paragraph(text, 2), 2..3);
        assert_eq!(paragraph(text, 4), 3..5);
        // whitespace-only lines separate paragraphs too
        assert_eq!(paragraph(text, 5), 5..6);
        assert_eq!(paragraph(text, 6), 6..7);
        // the empty line after the final newline, and out of range lines
        assert_eq!(paragraph(text, 7), 7..8);
        assert_eq!(paragraph(text, 100), 7..8);
    }
}
