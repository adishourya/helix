//! Draws the inline diff (`editor.inline-diff`): a hunk's removed lines on the rows
//! [`helix_view::annotations::diff::InlineDiffAnnotations`] reserves above it, on a red tint,
//! and its added lines on a green one.

use helix_core::{Position, Rope};
use helix_view::annotations::diff::{inline_hunks, InlineHunk};
use helix_view::graphics::{Color, Rect, Style};
use helix_view::{Document, Theme, View};

use crate::ui::document::{LinePos, TextRenderer};
use crate::ui::text_decorations::Decoration;

/// How much of `diff.plus` / `diff.minus` tints the background when the theme has no
/// `diff.plus.line` / `diff.minus.line`.
const TINT: f32 = 0.18;

fn blend(color: Color, background: Color, amount: f32) -> Option<Color> {
    match (color, background) {
        (Color::Rgb(r, g, b), Color::Rgb(br, bg, bb)) => {
            let mix = |c: u8, base: u8| {
                (f32::from(base) + (f32::from(c) - f32::from(base)) * amount).round() as u8
            };
            Some(Color::Rgb(mix(r, br), mix(g, bg), mix(b, bb)))
        }
        _ => None,
    }
}

/// `scope` (e.g. `diff.plus.line`), else the background `base` (`diff.plus`) tints, else
/// `base` as the text color.
pub fn line_style(theme: &Theme, scope: &str, base: &str) -> Style {
    if let Some(style) = theme.try_get_exact(scope) {
        return style;
    }
    let color = theme.get(base).fg;
    let background = theme.get("ui.background").bg;
    match color.zip(background).and_then(|(c, bg)| blend(c, bg, TINT)) {
        Some(tint) => Style::default().bg(tint),
        None => Style::default().fg(color.unwrap_or(Color::Red)),
    }
}

pub struct InlineDiff {
    hunks: Vec<InlineHunk>,
    base: Rope,
    plus: Style,
    minus: Style,
    text: Style,
    tab: String,
    /// Where the text starts, and how wide the rows are painted (to the view's right edge).
    left: u16,
    width: u16,
}

impl InlineDiff {
    pub fn new(doc: &Document, view: &View, theme: &Theme) -> Option<Self> {
        let hunks = inline_hunks(doc);
        if hunks.is_empty() {
            return None;
        }
        let base = doc.diff_handle()?.load().diff_base().clone();
        let left = view.inner_area(doc).x;
        Some(Self {
            hunks,
            base,
            plus: line_style(theme, "diff.plus.line", "diff.plus"),
            minus: line_style(theme, "diff.minus.line", "diff.minus"),
            text: theme.get("ui.text"),
            tab: " ".repeat(doc.tab_width()),
            left,
            width: view.area.right().saturating_sub(left),
        })
    }
}

impl InlineDiff {
    /// The added lines' background, as its own decoration: it goes before the cursorline,
    /// which is drawn over it, while the removed rows go after the diagnostics.
    pub fn added_lines(&self) -> impl Decoration {
        let added: Vec<_> = self.hunks.iter().map(|hunk| hunk.added.clone()).collect();
        let (left, width, plus) = (self.left, self.width, self.plus);
        move |renderer: &mut TextRenderer, pos: LinePos| {
            if added.iter().any(|lines| lines.contains(&pos.doc_line)) {
                renderer.set_style(Rect::new(left, pos.visual_line, width, 1), plus);
            }
        }
    }
}

impl Decoration for InlineDiff {
    fn render_virt_lines(
        &mut self,
        renderer: &mut TextRenderer,
        pos: LinePos,
        virt_off: Position,
    ) -> Position {
        if !pos.is_last_visual_line {
            return Position::new(0, 0);
        }
        let mut row = 0;
        let style = self.text.patch(self.minus);
        for hunk in self.hunks.iter().filter(|hunk| hunk.below == pos.doc_line) {
            for line in hunk.removed.clone() {
                if line >= self.base.len_lines() {
                    break;
                }
                let y = pos.visual_line + (virt_off.row + row) as u16;
                renderer.set_style(Rect::new(self.left, y, self.width, 1), self.minus);
                let text: String = self.base.line(line).chars().collect();
                let text = text.trim_end_matches(['\n', '\r']).replace('\t', &self.tab);
                // Horizontal scrolling moves the row with the text.
                let visible: String = text.chars().skip(renderer.offset.col).collect();
                let x = renderer.viewport.x;
                let width = renderer.viewport.width as usize;
                renderer.set_stringn(x, y, &visible, width, style);
                row += 1;
            }
        }
        Position::new(row, 0)
    }
}
