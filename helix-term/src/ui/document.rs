use std::{borrow::Cow, cmp::min};

use helix_core::doc_formatter::{DocumentFormatter, FormattedGrapheme, GraphemeSource, TextFormat};
use helix_core::graphemes::{render_grapheme, Grapheme};
use helix_core::str_utils::char_to_byte_idx;
use helix_core::syntax::{self, HighlightEvent, Highlighter, OverlayHighlights};
use helix_core::text_annotations::TextAnnotations;
use helix_core::{visual_offset_from_block, Position, RopeSlice};
use helix_stdx::rope::RopeSliceExt;
use helix_view::editor::{WhitespaceConfig, WhitespaceRenderValue};
use helix_view::graphics::{Color, Rect};
use helix_view::theme::Style;
use helix_view::view::ViewPosition;
use helix_view::{Document, Theme};
use tui::buffer::Buffer as Surface;

use crate::ui::text_decorations::DecorationManager;

#[derive(Debug, PartialEq, Eq, Copy, Clone)]
pub struct LinePos {
    /// Indicates whether the given visual line
    /// is the first visual line of the given document line
    pub first_visual_line: bool,
    /// The line index of the document line that contains the given visual line
    pub doc_line: usize,
    /// Vertical offset from the top of the inner view area
    pub visual_line: u16,
    /// The given visual line is the last visual line of the document line
    pub is_last_visual_line: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn render_document(
    surface: &mut Surface,
    viewport: Rect,
    doc: &Document,
    offset: ViewPosition,
    doc_annotations: &TextAnnotations,
    syntax_highlighter: Option<Highlighter<'_>>,
    overlay_highlights: Vec<syntax::OverlayHighlights>,
    theme: &Theme,
    decorations: DecorationManager,
    trailing_whitespace_exempt_line: Option<usize>,
    active_indent_guide: Option<ActiveIndentGuide>,
) -> Vec<u16> {
    let mut renderer = TextRenderer::new(
        surface,
        doc,
        theme,
        Position::new(offset.vertical_offset, offset.horizontal_offset),
        viewport,
    );
    renderer.trailing_whitespace_exempt_line = trailing_whitespace_exempt_line;
    renderer.active_indent_guide = active_indent_guide;
    render_text(
        &mut renderer,
        doc.text().slice(..),
        offset.anchor,
        &doc.text_format(viewport.width, Some(theme)),
        doc_annotations,
        syntax_highlighter,
        overlay_highlights,
        theme,
        decorations,
    );
    renderer.inserted_rows
}

#[allow(clippy::too_many_arguments)]
pub fn render_text(
    renderer: &mut TextRenderer,
    text: RopeSlice<'_>,
    anchor: usize,
    text_fmt: &TextFormat,
    text_annotations: &TextAnnotations,
    syntax_highlighter: Option<Highlighter<'_>>,
    overlay_highlights: Vec<syntax::OverlayHighlights>,
    theme: &Theme,
    mut decorations: DecorationManager,
) {
    let row_off = visual_offset_from_block(text, anchor, anchor, text_fmt, text_annotations)
        .0
        .row;

    let mut formatter =
        DocumentFormatter::new_at_prev_checkpoint(text, text_fmt, text_annotations, anchor);
    let mut syntax_highlighter =
        SyntaxHighlighter::new(syntax_highlighter, text, theme, renderer.text_style);
    let mut overlay_highlighter = OverlayHighlighter::new(overlay_highlights, theme);

    let mut last_line_pos = LinePos {
        first_visual_line: false,
        doc_line: usize::MAX,
        visual_line: u16::MAX,
        is_last_visual_line: true,
    };
    let mut last_line_end = 0;
    let mut is_in_indent_area = true;
    let mut last_line_indent_level = 0;
    let mut reached_view_top = false;
    // Char index where the trailing whitespace of `trailing_whitespace_line` starts.
    let mut trailing_whitespace_line = usize::MAX;
    let mut trailing_whitespace_start = usize::MAX;

    loop {
        let Some(mut grapheme) = formatter.next() else {
            break;
        };

        // skip any graphemes on visual lines before the block start
        if grapheme.visual_pos.row < row_off {
            continue;
        }
        grapheme.visual_pos.row -= row_off;
        if !reached_view_top {
            decorations.prepare_for_rendering(grapheme.char_idx);
            reached_view_top = true;
        }

        // if the end of the viewport is reached stop rendering
        if grapheme.visual_pos.row as u16 >= renderer.viewport.height + renderer.offset.row as u16 {
            break;
        }

        // apply decorations before rendering a new line
        if grapheme.visual_pos.row as u16 != last_line_pos.visual_line {
            if last_line_pos.doc_line == grapheme.line_idx {
                last_line_pos.is_last_visual_line = false;
            }

            // we initiate doc_line with usize::MAX because no file
            // can reach that size (memory allocations are limited to isize::MAX)
            // initially there is no "previous" line (so doc_line is set to usize::MAX)
            // in that case we don't need to draw indent guides/virtual text
            if last_line_pos.doc_line != usize::MAX {
                // draw indent guides for the last line
                renderer.draw_indent_guides(
                    last_line_indent_level,
                    last_line_pos.visual_line,
                    last_line_pos.doc_line,
                );
                is_in_indent_area = true;
                decorations.render_virtual_lines(renderer, last_line_pos, last_line_end)
            }
            last_line_pos = LinePos {
                first_visual_line: grapheme.line_idx != last_line_pos.doc_line,
                doc_line: grapheme.line_idx,
                visual_line: grapheme.visual_pos.row as u16,
                is_last_visual_line: true,
            };
            decorations.decorate_line(renderer, last_line_pos);
        }

        // acquire the correct grapheme style
        while grapheme.char_idx >= syntax_highlighter.pos {
            syntax_highlighter.advance();
        }
        while grapheme.char_idx >= overlay_highlighter.pos {
            overlay_highlighter.advance();
        }

        let grapheme_style = if let GraphemeSource::VirtualText { highlight } = grapheme.source {
            let mut style = renderer.text_style;
            if let Some(highlight) = highlight {
                style = style.patch(theme.highlight(highlight));
            }
            GraphemeStyle {
                syntax_style: style,
                overlay_style: Style::default(),
            }
        } else {
            GraphemeStyle {
                syntax_style: syntax_highlighter.style,
                overlay_style: overlay_highlighter.style,
            }
        };
        decorations.decorate_grapheme(renderer, &grapheme);

        let virt = grapheme.is_virtual();
        if renderer.trailing_whitespace && !virt && grapheme.line_idx != trailing_whitespace_line {
            trailing_whitespace_line = grapheme.line_idx;
            trailing_whitespace_start =
                if renderer.trailing_whitespace_exempt_line == Some(grapheme.line_idx) {
                    usize::MAX
                } else {
                    trailing_whitespace_start_of_line(text, grapheme.line_idx)
                };
        }
        let is_trailing_whitespace = !virt
            && grapheme.char_idx >= trailing_whitespace_start
            && grapheme.is_whitespace()
            && !matches!(grapheme.raw, Grapheme::Newline);
        let grapheme_width = renderer.draw_grapheme(
            &grapheme,
            grapheme_style,
            virt,
            is_trailing_whitespace,
            &mut last_line_indent_level,
            &mut is_in_indent_area,
            grapheme.visual_pos,
        );
        last_line_end = grapheme.visual_pos.col + grapheme_width;
    }

    renderer.draw_indent_guides(
        last_line_indent_level,
        last_line_pos.visual_line,
        last_line_pos.doc_line,
    );
    decorations.render_virtual_lines(renderer, last_line_pos, last_line_end)
}

/// The indent guide of the block the cursor is in, emphasised over the block's lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveIndentGuide {
    /// The guide's index (0 is the leftmost guide).
    pub level: usize,
    /// The document lines it is emphasised on.
    pub lines: std::ops::Range<usize>,
}

/// The indentation level of `line`, or `None` for a blank line.
fn line_indent(
    text: RopeSlice,
    line: usize,
    tab_width: usize,
    indent_width: usize,
) -> Option<usize> {
    let slice = text.line(line);
    slice
        .chars()
        .any(|ch| !ch.is_whitespace())
        .then(|| helix_core::indent::indent_level_for_line(slice, tab_width, indent_width))
}

/// The block the cursor's line belongs to, by indentation: the lines around it indented at
/// least as much (blank lines included), looking at most `max_scan` lines each way. On a line
/// that opens a block (the next line is indented more), it is that block.
pub fn active_indent_guide(
    text: RopeSlice,
    cursor_line: usize,
    tab_width: usize,
    indent_width: usize,
    max_scan: usize,
) -> Option<ActiveIndentGuide> {
    let indent_width = indent_width.max(1);
    let lines = text.len_lines();
    let indent = |line| line_indent(text, line, tab_width, indent_width);
    let next_non_blank = |from: usize| {
        (from..lines.min(from + max_scan)).find_map(|line| indent(line).map(|i| (line, i)))
    };
    let (line, level) = match indent(cursor_line) {
        Some(level) => (cursor_line, level),
        // A blank line belongs to the block of the next line.
        None => next_non_blank(cursor_line + 1)?,
    };
    let level = match next_non_blank(line + 1) {
        Some((_, next)) if next > level => next,
        _ => level,
    };
    if level == 0 {
        return None;
    }
    let inside = |line: usize| indent(line).is_none_or(|i| i >= level);
    let low = cursor_line.saturating_sub(max_scan);
    let mut start = cursor_line;
    while start > low && inside(start - 1) {
        start -= 1;
    }
    let high = lines.min(cursor_line + max_scan);
    let mut end = cursor_line + 1;
    while end < high && inside(end) {
        end += 1;
    }
    // Blank lines at the edges are not part of the block.
    while start < end && indent(start).is_none() {
        start += 1;
    }
    while end > start && indent(end - 1).is_none() {
        end -= 1;
    }
    Some(ActiveIndentGuide {
        level: level - 1,
        lines: start..end,
    })
}

/// Returns the char index at which the run of whitespace at the end of `line` starts, or
/// `usize::MAX` if the line doesn't end in whitespace.
fn trailing_whitespace_start_of_line(text: RopeSlice, line: usize) -> usize {
    let line_end = helix_core::line_ending::line_end_char_index(&text, line);
    let line_start = text.line_to_char(line);
    let mut start = line_end;
    for ch in text
        .slice(line_start..line_end)
        .chars_at(line_end - line_start)
        .reversed()
    {
        if !ch.is_whitespace() {
            break;
        }
        start -= 1;
    }
    if start == line_end {
        usize::MAX
    } else {
        start
    }
}

#[derive(Debug)]
pub struct TextRenderer<'a> {
    surface: &'a mut Surface,
    pub text_style: Style,
    pub whitespace_style: Style,
    pub indent_guide_char: String,
    pub indent_guide_style: Style,
    pub indent_guide_rainbow: bool,
    /// The indent guide to emphasise, and its style (unless rainbow).
    pub active_indent_guide: Option<ActiveIndentGuide>,
    pub indent_guide_active_style: Style,
    pub theme: &'a Theme,
    pub newline: String,
    pub nbsp: String,
    pub nnbsp: String,
    pub space: String,
    pub tab: String,
    pub virtual_tab: String,
    /// Render whitespace at the end of lines with `trailing_whitespace_style`.
    pub trailing_whitespace: bool,
    pub trailing_whitespace_style: Style,
    /// Document line whose trailing whitespace is not highlighted (the line being typed on).
    pub trailing_whitespace_exempt_line: Option<usize>,
    /// Whitespace symbols used for trailing whitespace, independent of `render`.
    pub trailing_space: String,
    pub trailing_tab: String,
    pub trailing_nbsp: String,
    pub trailing_nnbsp: String,
    /// Style for rendered non-breaking spaces, which are usually unintended.
    pub nbsp_style: Style,
    pub indent_width: u16,
    pub starting_indent: usize,
    pub draw_indent_guides: bool,
    pub viewport: Rect,
    pub offset: Position,
    /// The surface rows that annotations inserted between the lines (notebook output, code
    /// lenses, inline diagnostics): rows without a line number.
    pub inserted_rows: Vec<u16>,
}

pub struct GraphemeStyle {
    syntax_style: Style,
    overlay_style: Style,
}

impl<'a> TextRenderer<'a> {
    pub fn new(
        surface: &'a mut Surface,
        doc: &Document,
        theme: &'a Theme,
        offset: Position,
        viewport: Rect,
    ) -> TextRenderer<'a> {
        let editor_config = doc.config.load();
        let WhitespaceConfig {
            render: ws_render,
            characters: ws_chars,
        } = &editor_config.whitespace;

        let tab_width = doc.tab_width();
        let visible_tab: String = std::iter::once(ws_chars.tab)
            .chain(std::iter::repeat_n(ws_chars.tabpad, tab_width - 1))
            .collect();
        let tab = if ws_render.tab() == WhitespaceRenderValue::All {
            visible_tab.clone()
        } else {
            " ".repeat(tab_width)
        };
        let virtual_tab = " ".repeat(tab_width);
        let newline = if ws_render.newline() == WhitespaceRenderValue::All {
            ws_chars.newline.into()
        } else {
            " ".to_owned()
        };

        let space = if ws_render.space() == WhitespaceRenderValue::All {
            ws_chars.space.into()
        } else {
            " ".to_owned()
        };
        let nbsp = if ws_render.nbsp() == WhitespaceRenderValue::All {
            ws_chars.nbsp.into()
        } else {
            " ".to_owned()
        };
        let nnbsp = if ws_render.nnbsp() == WhitespaceRenderValue::All {
            ws_chars.nnbsp.into()
        } else {
            " ".to_owned()
        };

        let text_style = theme.get("ui.text");
        let indent_guide_style = text_style.patch(
            theme
                .try_get("ui.virtual.indent-guide")
                .unwrap_or_else(|| theme.get("ui.virtual.whitespace")),
        );

        let indent_width = doc.indent_style.indent_width(tab_width) as u16;

        let trailing_whitespace_style = theme
            .try_get_exact("ui.virtual.trailing-whitespace")
            .or_else(|| theme.try_get_exact("error"))
            .unwrap_or_else(|| Style::default().fg(Color::Red));
        let nbsp_style = theme
            .try_get_exact("ui.virtual.nbsp")
            .or_else(|| theme.try_get_exact("warning"))
            .unwrap_or_else(|| Style::default().fg(Color::Yellow));

        TextRenderer {
            surface,
            trailing_whitespace: ws_render.trailing() == WhitespaceRenderValue::All,
            trailing_whitespace_style,
            trailing_whitespace_exempt_line: None,
            trailing_space: ws_chars.space.into(),
            trailing_tab: visible_tab,
            trailing_nbsp: ws_chars.nbsp.into(),
            trailing_nnbsp: ws_chars.nnbsp.into(),
            nbsp_style,
            indent_guide_char: editor_config.indent_guides.character.into(),
            indent_guide_rainbow: editor_config.indent_guides.rainbow,
            active_indent_guide: None,
            indent_guide_active_style: indent_guide_style.patch(
                theme
                    .try_get_exact("ui.virtual.indent-guide.active")
                    .or_else(|| theme.try_get_exact("ui.linenr"))
                    .unwrap_or_else(|| theme.get("ui.virtual.whitespace")),
            ),
            theme,
            newline,
            nbsp,
            nnbsp,
            space,
            tab,
            virtual_tab,
            whitespace_style: theme.get("ui.virtual.whitespace"),
            indent_width,
            starting_indent: offset.col / indent_width as usize
                + !offset.col.is_multiple_of(indent_width as usize) as usize
                + editor_config.indent_guides.skip_levels as usize,
            indent_guide_style,
            text_style,
            draw_indent_guides: editor_config.indent_guides.render,
            viewport,
            offset,
            inserted_rows: Vec::new(),
        }
    }
    /// Draws a single `grapheme` at the current render position with a specified `style`.
    pub fn draw_decoration_grapheme(
        &mut self,
        grapheme: Grapheme,
        mut style: Style,
        mut row: u16,
        col: u16,
    ) -> bool {
        if (row as usize) < self.offset.row
            || row >= self.viewport.height
            || col >= self.viewport.width
        {
            return false;
        }
        row -= self.offset.row as u16;
        // TODO is it correct to apply the whitspace style to all unicode white spaces?
        if grapheme.is_whitespace() {
            style = style.patch(self.whitespace_style);
        }

        let grapheme = match grapheme {
            Grapheme::Tab { width } => {
                let grapheme_tab_width = char_to_byte_idx(&self.virtual_tab, width);
                &self.virtual_tab[..grapheme_tab_width]
            }
            Grapheme::Other { ref g } if g == "\u{00A0}" => " ",
            Grapheme::Other { ref g } => g,
            Grapheme::Newline => " ",
        };

        self.surface.set_string(
            self.viewport.x + col,
            self.viewport.y + row,
            grapheme,
            style,
        );
        true
    }

    /// Draws a single `grapheme` at the current render position with a specified `style`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_grapheme(
        &mut self,
        grapheme: &FormattedGrapheme,
        grapheme_style: GraphemeStyle,
        is_virtual: bool,
        is_trailing_whitespace: bool,
        last_indent_level: &mut usize,
        is_in_indent_area: &mut bool,
        mut position: Position,
    ) -> usize {
        if position.row < self.offset.row {
            return 0;
        }
        position.row -= self.offset.row;
        let cut_off_start = self.offset.col.saturating_sub(position.col);
        let is_whitespace = grapheme.is_whitespace();

        // TODO is it correct to apply the whitespace style to all unicode white spaces?
        let mut style = grapheme_style.syntax_style;
        if is_whitespace {
            style = style.patch(self.whitespace_style);
        }
        let is_nbsp =
            matches!(grapheme.raw, Grapheme::Other { ref g } if g == "\u{00A0}" || g == "\u{202F}");
        if is_trailing_whitespace {
            style = style.patch(self.trailing_whitespace_style);
        } else if is_nbsp && !is_virtual && self.nbsp != " " {
            style = style.patch(self.nbsp_style);
        }
        style = style.patch(grapheme_style.overlay_style);

        let width = grapheme.width();
        let mut is_tab = false;
        let (space, nbsp, nnbsp, tab) = if is_virtual {
            (" ", " ", " ", self.virtual_tab.as_str())
        } else if is_trailing_whitespace {
            (
                self.trailing_space.as_str(),
                self.trailing_nbsp.as_str(),
                self.trailing_nnbsp.as_str(),
                self.trailing_tab.as_str(),
            )
        } else {
            (
                self.space.as_str(),
                self.nbsp.as_str(),
                self.nnbsp.as_str(),
                self.tab.as_str(),
            )
        };
        let grapheme = match grapheme.raw {
            Grapheme::Tab { width } => {
                is_tab = true;
                let grapheme_tab_width = char_to_byte_idx(tab, width);
                Cow::Borrowed(&tab[..grapheme_tab_width])
            }
            // TODO special rendering for other whitespaces?
            Grapheme::Other { ref g } if g == " " && !grapheme.source.is_eof() => {
                Cow::Borrowed(space)
            }
            Grapheme::Other { ref g } if g == "\u{00A0}" => Cow::Borrowed(nbsp),
            Grapheme::Other { ref g } if g == "\u{202F}" => Cow::Borrowed(nnbsp),
            Grapheme::Other { ref g } => render_grapheme(g),
            Grapheme::Newline => Cow::Borrowed(self.newline.as_str()),
        };

        let in_bounds = self.column_in_bounds(position.col, width);

        if in_bounds {
            let x = self.viewport.x + (position.col - self.offset.col) as u16;
            let y = self.viewport.y + position.row as u16;
            if is_tab {
                // A tab expands to `width` single-column cells; writing them
                // individually keeps background styles (selection, cursorline)
                // across the whole tab and avoids the redraw diff clipping
                // `render-whitespace` pads. A single `set_grapheme` would pack
                // them into one wide cell and leave the rest unstyled.
                self.surface.set_tab(x, y, &grapheme, style);
            } else if grapheme.len() > 3
                && helix_core::unicode::segmentation::UnicodeSegmentation::graphemes(
                    &*grapheme, true,
                )
                .nth(1)
                .is_some()
            {
                // A placeholder of several graphemes (a fold's `⋯ 12`): one cell each.
                self.surface.set_stringn(x, y, &grapheme, width, style);
            } else {
                self.surface.set_grapheme(x, y, &grapheme, width, style);
            }
        } else if cut_off_start != 0 && cut_off_start < width {
            // partially on screen
            let rect = Rect::new(
                self.viewport.x,
                self.viewport.y + position.row as u16,
                (width - cut_off_start) as u16,
                1,
            );
            self.surface.set_style(rect, style);
        }
        if *is_in_indent_area && !is_whitespace {
            *last_indent_level = position.col;
            *is_in_indent_area = false;
        }

        width
    }

    pub fn column_in_bounds(&self, colum: usize, width: usize) -> bool {
        self.offset.col <= colum && colum + width <= self.offset.col + self.viewport.width as usize
    }

    /// Overlay indentation guides ontop of a rendered line
    /// The indentation level is computed in `draw_lines`.
    /// Therefore this function must always be called afterwards.
    pub fn draw_indent_guides(&mut self, indent_level: usize, mut row: u16, doc_line: usize) {
        if !self.draw_indent_guides || self.offset.row > row as usize {
            return;
        }
        row -= self.offset.row as u16;

        // Don't draw indent guides outside of view
        let end_indent = min(
            indent_level,
            // Add indent_width - 1 to round up, since the first visible
            // indent might be a bit after offset.col
            self.offset.col + self.viewport.width as usize + (self.indent_width as usize - 1),
        ) / self.indent_width as usize;

        for i in self.starting_indent..end_indent {
            let x = (self.viewport.x as usize + (i * self.indent_width as usize) - self.offset.col)
                as u16;
            let y = self.viewport.y + row;
            debug_assert!(self.surface.in_bounds(x, y));
            let active = self
                .active_indent_guide
                .as_ref()
                .is_some_and(|guide| guide.level == i && guide.lines.contains(&doc_line));
            let indent_guide_style = match (active, self.indent_guide_rainbow) {
                (true, true) => self
                    .indent_guide_style
                    .patch(self.theme.get_bracket_rainbow(i)),
                (true, false) => self.indent_guide_active_style,
                (false, true) => self
                    .indent_guide_style
                    .patch(self.theme.get_indent_rainbow(i)),
                (false, false) => self.indent_guide_style,
            };
            self.surface
                .set_string(x, y, &self.indent_guide_char, indent_guide_style)
        }
    }

    /// The surface row of row `y` of the text area, or `None` if it is scrolled out of view.
    /// The screen row of the text's row `y`, if it is in the viewport: rows that decorations
    /// add below the last line (inline diff, diagnostics) can fall past its bottom.
    pub(crate) fn surface_row(&self, y: u16) -> Option<u16> {
        let row = (y as usize).checked_sub(self.offset.row)?;
        (row < self.viewport.height as usize).then(|| row as u16 + self.viewport.y)
    }

    pub fn set_string(&mut self, x: u16, y: u16, string: &str, style: Style) {
        if let Some(y) = self.surface_row(y) {
            self.surface.set_string(x, y, string, style)
        }
    }

    pub fn set_stringn(&mut self, x: u16, y: u16, string: &str, width: usize, style: Style) {
        if let Some(y) = self.surface_row(y) {
            self.surface.set_stringn(x, y, string, width, style);
        }
    }

    /// Sets the style of an area **within the text viewport* this accounts
    /// both for the renderers vertical offset and its viewport
    pub fn set_style(&mut self, mut area: Rect, style: Style) {
        let top = area.y.max(self.offset.row as u16);
        area.height = area.bottom().saturating_sub(top);
        let Some(y) = self.surface_row(top) else {
            return;
        };
        area.y = y;
        // Not past the viewport's bottom either.
        area.height = area.height.min(self.viewport.bottom() - y);
        self.surface.set_style(area, style);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_string_truncated(
        &mut self,
        x: u16,
        y: u16,
        string: &str,
        width: usize,
        style: impl Fn(usize) -> Style, // Map a grapheme's string offset to a style
        ellipsis: bool,
        truncate_start: bool,
    ) -> (u16, u16) {
        let Some(surface_y) = self.surface_row(y) else {
            return (x, y);
        };
        self.surface.set_string_truncated(
            x,
            surface_y,
            string,
            width,
            style,
            ellipsis,
            truncate_start,
        )
    }
}

struct SyntaxHighlighter<'h, 'r, 't> {
    inner: Option<Highlighter<'h>>,
    text: RopeSlice<'r>,
    /// The character index of the next highlight event, or `usize::MAX` if the highlighter is
    /// finished.
    pos: usize,
    theme: &'t Theme,
    text_style: Style,
    style: Style,
}

impl<'h, 'r, 't> SyntaxHighlighter<'h, 'r, 't> {
    fn new(
        inner: Option<Highlighter<'h>>,
        text: RopeSlice<'r>,
        theme: &'t Theme,
        text_style: Style,
    ) -> Self {
        let mut highlighter = Self {
            inner,
            text,
            pos: 0,
            theme,
            style: text_style,
            text_style,
        };
        highlighter.update_pos();
        highlighter
    }

    fn update_pos(&mut self) {
        self.pos = self
            .inner
            .as_ref()
            .and_then(|highlighter| {
                let next_byte_idx = highlighter.next_event_offset();
                (next_byte_idx != u32::MAX).then(|| {
                    // Move the byte index to the nearest character boundary (rounding up) and
                    // convert it to a character index.
                    self.text
                        .byte_to_char(self.text.ceil_char_boundary(next_byte_idx as usize))
                })
            })
            .unwrap_or(usize::MAX);
    }

    fn advance(&mut self) {
        let Some(highlighter) = self.inner.as_mut() else {
            return;
        };

        let (event, highlights) = highlighter.advance();
        let base = match event {
            HighlightEvent::Refresh => self.text_style,
            HighlightEvent::Push => self.style,
        };

        self.style = highlights.fold(base, |acc, highlight| {
            acc.patch(self.theme.highlight(highlight))
        });
        self.update_pos();
    }
}

struct OverlayHighlighter<'t> {
    inner: syntax::OverlayHighlighter,
    pos: usize,
    theme: &'t Theme,
    style: Style,
}

impl<'t> OverlayHighlighter<'t> {
    fn new(overlays: Vec<OverlayHighlights>, theme: &'t Theme) -> Self {
        let inner = syntax::OverlayHighlighter::new(overlays);
        let mut highlighter = Self {
            inner,
            pos: 0,
            theme,
            style: Style::default(),
        };
        highlighter.update_pos();
        highlighter
    }

    fn update_pos(&mut self) {
        self.pos = self.inner.next_event_offset();
    }

    fn advance(&mut self) {
        let (event, highlights) = self.inner.advance();
        let base = match event {
            HighlightEvent::Refresh => Style::default(),
            HighlightEvent::Push => self.style,
        };

        self.style = highlights.fold(base, |acc, highlight| {
            acc.patch(self.theme.highlight(highlight))
        });
        self.update_pos();
    }
}

#[cfg(test)]
mod tests {
    use helix_core::Rope;

    use super::trailing_whitespace_start_of_line;

    #[test]
    fn trailing_whitespace_start() {
        let text = Rope::from("no trailing\nab  \n\t \u{00A0}\n\nend \t");
        let text = text.slice(..);
        assert_eq!(usize::MAX, trailing_whitespace_start_of_line(text, 0));
        // "ab  " starts at char 12
        assert_eq!(14, trailing_whitespace_start_of_line(text, 1));
        // whitespace-only line
        assert_eq!(17, trailing_whitespace_start_of_line(text, 2));
        // empty line
        assert_eq!(usize::MAX, trailing_whitespace_start_of_line(text, 3));
        // last line without a line ending
        assert_eq!(25, trailing_whitespace_start_of_line(text, 4));
    }
}

#[cfg(test)]
mod active_indent_guide_test {
    use super::{active_indent_guide, ActiveIndentGuide};
    use helix_core::Rope;

    const PY: &str = "\
class Shape:
    def area(self):
        w = self.w

        return w * self.h

    def name(self):
        return 'shape'
print(1)
";

    fn guide(cursor_line: usize) -> Option<ActiveIndentGuide> {
        let text = Rope::from(PY);
        active_indent_guide(text.slice(..), cursor_line, 4, 4, 100)
    }

    #[test]
    fn inside_a_function_body() {
        // On `w = self.w`: the body of `area`, across its blank line.
        assert_eq!(
            guide(2),
            Some(ActiveIndentGuide {
                level: 1,
                lines: 2..5
            })
        );
        // On the blank line in it: the same block.
        assert_eq!(guide(3), guide(2));
    }

    #[test]
    fn on_a_line_that_opens_a_block() {
        // On `def area(self):`: its body.
        assert_eq!(
            guide(1),
            Some(ActiveIndentGuide {
                level: 1,
                lines: 1..5
            })
        );
        // On `class Shape:`: the class body, without the blank line after `area`.
        assert_eq!(
            guide(0),
            Some(ActiveIndentGuide {
                level: 0,
                lines: 0..8
            })
        );
    }

    #[test]
    fn top_level_code_has_no_guide() {
        assert_eq!(guide(8), None);
    }
}
