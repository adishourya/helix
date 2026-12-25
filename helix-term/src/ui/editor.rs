use crate::{
    commands::{self, OnKeyCallback, OnKeyCallbackKind},
    compositor::{Component, Context, Event, EventResult},
    events::{OnModeSwitch, PostCommand},
    handlers::completion::CompletionItem,
    key,
    keymap::{KeymapResult, Keymaps},
    ui::{
        breadcrumbs,
        document::{render_document, LinePos, TextRenderer},
        statusline, sticky,
        text_decorations::{self, Decoration, DecorationManager, InlineDiagnostics},
        Completion, ProgressSpinners,
    },
};

use helix_core::{
    diagnostic::{NumberOrString, Severity},
    graphemes::{next_grapheme_boundary, prev_grapheme_boundary},
    movement::Direction,
    syntax::{self, OverlayHighlights},
    text_annotations::TextAnnotations,
    unicode::width::UnicodeWidthStr,
    visual_offset_from_block, Change, Position, Range, Selection, Transaction,
};
use helix_view::{
    annotations::diagnostics::DiagnosticFilter,
    document::{Mode, SCRATCH_BUFFER_NAME},
    editor::{CompleteAction, CursorShapeConfig, InlineBlameConfig, InlineBlameShow},
    graphics::{Color, CursorKind, Modifier, Rect, Style},
    input::{KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    keyboard::{KeyCode, KeyModifiers},
    Document, Editor, Theme, View, ViewId,
};
use std::{mem::take, num::NonZeroUsize, ops, path::PathBuf, rc::Rc};

use tui::{buffer::Buffer as Surface, text::Span};

use super::text_decorations::blame::InlineBlame;

pub struct EditorView {
    pub keymaps: Keymaps,
    on_next_key: Option<(OnKeyCallback, OnKeyCallbackKind)>,
    pseudo_pending: Vec<KeyEvent>,
    pub(crate) last_insert: (commands::MappableCommand, Vec<InsertEvent>),
    pub(crate) completion: Option<Completion>,
    spinners: ProgressSpinners,
    /// Tracks if the terminal window is focused by reaction to terminal focus events
    terminal_focused: bool,
    /// The view whose scrollbar is being dragged with the mouse.
    scrollbar_drag: Option<ViewId>,
    /// The columns the statuslines of the views at the bottom may reach, left and right: past
    /// the explorer beside them.
    statusline_reach: (u16, u16),
    /// The split divider being dragged with the mouse, to resize the splits beside it.
    divider_drag: Option<helix_view::tree::Divider>,
    /// The word under the mouse that a hover popup is for (or pending for): view, char range.
    mouse_hover_word: Option<(ViewId, ops::Range<usize>)>,
    /// Where the bufferline's buffers are, for clicks: (row, columns, buffer).
    bufferline_buffers: Vec<(u16, ops::Range<u16>, helix_view::DocumentId)>,
    /// The file explorer sidebar (yazi), while it runs: kept while hidden, gone when yazi quits.
    explorer: Option<super::explorer::Explorer>,
}

#[derive(Debug, Clone)]
pub enum InsertEvent {
    Key(KeyEvent),
    CompletionApply {
        trigger_offset: usize,
        changes: Vec<Change>,
    },
    TriggerCompletion,
    RequestCompletion,
}

impl EditorView {
    pub fn new(keymaps: Keymaps) -> Self {
        Self {
            keymaps,
            on_next_key: None,
            pseudo_pending: Vec::new(),
            last_insert: (commands::MappableCommand::normal_mode, Vec::new()),
            completion: None,
            spinners: ProgressSpinners::default(),
            terminal_focused: true,
            scrollbar_drag: None,
            statusline_reach: (0, 0),
            divider_drag: None,
            mouse_hover_word: None,
            bufferline_buffers: Vec::new(),
            explorer: None,
        }
    }

    pub fn spinners_mut(&mut self) -> &mut ProgressSpinners {
        &mut self.spinners
    }

    pub fn render_view(
        &self,
        editor: &Editor,
        doc: &Document,
        view: &View,
        viewport: Rect,
        surface: &mut Surface,
        is_focused: bool,
    ) {
        let inner = view.inner_area(doc);
        let area = view.area;
        let theme = &editor.theme;
        let config = editor.config();
        let loader = editor.syn_loader.load();

        let view_offset = doc.view_offset(view.id);

        if doc.notebook.is_some() {
            // LaTeX outputs are drawn in the color of output text, against output rows.
            let rows = text_decorations::output_row_style(theme, &config.notebook);
            helix_view::notebook::latex::set_foreground(
                rows.and_then(|style| style.fg).or(theme.get("ui.text").fg),
                rows.and_then(|style| style.bg)
                    .or(theme.get("ui.background").bg),
            );
        }
        let text_annotations = view.text_annotations(doc, Some(theme));
        let mut decorations = DecorationManager::default();

        // Before the cursorline, which is drawn over it.
        if config.shade_comment_rows {
            if let Some(comment_rows) = text_decorations::CommentRows::new(doc, theme) {
                decorations.add_decoration(comment_rows);
            }
        }

        // The inline diff's backgrounds: before the cursorline too.
        let inline_diff = if config.inline_diff {
            text_decorations::InlineDiff::new(doc, view, theme)
        } else {
            None
        };
        if let Some(inline_diff) = &inline_diff {
            decorations.add_decoration(inline_diff.added_lines());
        }
        if is_focused && config.cursorline {
            decorations.add_decoration(Self::cursorline(doc, view, theme));
        }

        if is_focused && config.cursorcolumn {
            Self::highlight_cursorcolumn(doc, view, surface, theme, inner, &text_annotations);
        }

        // Set DAP highlights, if needed.
        if let Some(frame) = editor.current_stack_frame() {
            let dap_line = frame.line.saturating_sub(1);
            let style = theme.get("ui.highlight.frameline");
            let line_decoration = move |renderer: &mut TextRenderer, pos: LinePos| {
                if pos.doc_line != dap_line {
                    return;
                }
                renderer.set_style(Rect::new(inner.x, pos.visual_line, inner.width, 1), style);
            };

            decorations.add_decoration(line_decoration);
        }

        // folded lines don't take up any rows so more document lines than
        // `inner.height` can be visible: highlight all of them
        let highlight_lines = Self::viewport_doc_lines(
            doc.text().slice(..),
            view_offset.anchor,
            inner.height,
            doc.folds(view.id),
        );
        let syntax_highlighter =
            Self::doc_syntax_highlighter(doc, view_offset.anchor, highlight_lines, &loader);
        let mut overlays = Vec::new();

        overlays.push(Self::overlay_syntax_highlights(
            doc,
            view_offset.anchor,
            highlight_lines,
            &text_annotations,
        ));

        if let Some(fold_highlight) = ["ui.virtual.fold", "ui.virtual.inlay-hint", "comment"]
            .into_iter()
            .find_map(|scope| theme.find_highlight(scope))
        {
            // only the outermost folds are visible (and the ranges must not overlap)
            let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
            for fold in doc.folds(view.id) {
                if ranges.last().is_none_or(|last| last.end <= fold.start) {
                    ranges.push(fold.clone());
                }
            }
            if !ranges.is_empty() {
                overlays.push(OverlayHighlights::Homogeneous {
                    highlight: fold_highlight,
                    ranges,
                });
            }
        }

        if doc
            .language_config()
            .and_then(|config| config.rainbow_brackets)
            .unwrap_or(config.rainbow_brackets)
        {
            if let Some(overlay) = Self::doc_rainbow_highlights(
                doc,
                view_offset.anchor,
                highlight_lines,
                theme,
                &loader,
            ) {
                overlays.push(overlay);
            }
        }

        if let Some(overlay) = Self::doc_document_link_highlights(doc, theme) {
            overlays.push(overlay);
        }

        if config.search.highlight_all {
            if let Some(overlay) =
                Self::search_match_highlights(doc, view, view_offset.anchor, highlight_lines, theme)
            {
                overlays.push(overlay);
            }
        }

        Self::doc_diagnostics_highlights_into(doc, theme, &mut overlays);

        if is_focused {
            if config.lsp.auto_document_highlight {
                if let Some(overlay) = Self::doc_document_highlights(doc, view, theme) {
                    overlays.push(overlay);
                }
            }
            if let Some(tabstops) = Self::tabstop_highlights(doc, theme) {
                overlays.push(tabstops);
            }
            overlays.push(Self::doc_selection_highlights(
                editor.mode(),
                doc,
                view,
                theme,
                &config.cursor_shape,
                self.terminal_focused && !config.terminal_block_cursor,
            ));
            if let Some(overlay) = Self::highlight_focused_view_elements(view, doc, theme) {
                overlays.push(overlay);
            }
        }

        let gutter_overflow = view.gutter_offset(doc) == 0;
        if !gutter_overflow {
            Self::render_gutter(
                editor,
                doc,
                view,
                view.area.clip_top(view.header_height()),
                theme,
                is_focused & self.terminal_focused,
                &mut decorations,
            );
        }

        Self::render_rulers(editor, doc, view, inner, surface, theme);
        Self::render_inline_blame(&config.inline_blame, doc, view, &mut decorations, theme);

        let primary_cursor = doc
            .selection(view.id)
            .primary()
            .cursor(doc.text().slice(..));
        if is_focused {
            decorations.add_decoration(text_decorations::Cursor {
                cache: &editor.cursor_cache,
                primary_cursor,
            });
        }
        if let Some(markers) = text_decorations::CellMarkers::new(doc, theme) {
            decorations.add_decoration(markers);
        }
        let config = doc.config.load();
        if config.enable_diagnostics && config.enable_diagnostics_messages {
            let width = view.inner_width(doc);
            // With `fancy`, the cursor's line has a card instead of rows (ui::diagnostic_card).
            let enable_cursor_line = view
                .diagnostics_handler
                .show_cursorline_diagnostics(doc, view.id)
                && !config.fancy;
            let inline_diagnostic_config =
                config.inline_diagnostics.prepare(width, enable_cursor_line);
            decorations.add_decoration(InlineDiagnostics::new(
                doc,
                theme,
                primary_cursor,
                inline_diagnostic_config,
                config.end_of_line_diagnostics,
            ));
        }
        // After diagnostics, which belong to the line rather than the whole cell.
        if let Some(outputs) = text_decorations::CellOutputs::new(doc, view, theme, &editor.images)
        {
            decorations.add_decoration(outputs);
        }
        // The removed lines: below what the line before the hunk has, above a lens row.
        if let Some(inline_diff) = inline_diff {
            decorations.add_decoration(inline_diff);
        }
        // Last: a lens row goes right above its line, after what the line before has below it.
        if config.code_lens.enable {
            if let Some(lenses) = text_decorations::code_lens::CodeLenses::new(doc, view, theme) {
                decorations.add_decoration(lenses);
            }
        }
        // Don't flag the whitespace the user is typing as trailing.
        let trailing_whitespace_exempt_line = (is_focused && editor.mode() == Mode::Insert)
            .then(|| doc.text().char_to_line(primary_cursor));
        let active_indent_guide =
            (is_focused && config.indent_guides.render && config.indent_guides.highlight_scope)
                .then(|| {
                    let text = doc.text().slice(..);
                    crate::ui::document::active_indent_guide(
                        text,
                        text.char_to_line(primary_cursor),
                        doc.tab_width(),
                        doc.indent_width(),
                        inner.height as usize * 2,
                    )
                })
                .flatten();
        let inserted_rows = render_document(
            surface,
            inner,
            doc,
            view_offset,
            &text_annotations,
            syntax_highlighter,
            overlays,
            theme,
            decorations,
            trailing_whitespace_exempt_line,
            active_indent_guide,
        );

        // The rows annotations inserted have no line number: mark them, as wrapped rows are.
        if let Some(marker) = &config.ghost_linenr_marker {
            if !gutter_overflow {
                let mut x = inner.x - view.gutter_offset(doc);
                for gutter in view.gutters() {
                    let width = gutter.width(view, doc);
                    if *gutter == helix_view::editor::GutterType::LineNumbers {
                        let style = theme.get("ui.gutter").patch(theme.get("ui.linenr"));
                        let text = format!("{:>1$}", marker.as_str(), width);
                        for &y in &inserted_rows {
                            surface.set_stringn(x, y, &text, width, style);
                        }
                        break;
                    }
                    x += width as u16;
                }
            }
        }

        // Gutter lines run the whole height, past the end and over virtual rows.
        if !gutter_overflow {
            let mut x = inner.x - view.gutter_offset(doc);
            for gutter in view.gutters() {
                let width = gutter.width(view, doc) as u16;
                if *gutter == helix_view::editor::GutterType::GutterLine {
                    let style = helix_view::gutter::separator_style(theme, "gutter");
                    for y in inner.top()..inner.bottom() {
                        surface.set_string(x, y, helix_view::gutter::SEPARATOR, style);
                    }
                }
                x += width;
            }
        }

        if config.sticky_scroll.enable {
            sticky::render(
                editor,
                doc,
                view,
                inner,
                theme,
                &loader,
                config.sticky_scroll.max_lines,
                surface,
            );
        }

        // if we're not at the right edge of the views, draw a right border
        if viewport.right() != view.area.right() {
            let x = area.right();
            let border_style = theme.get("ui.window");
            for y in area.top()..area.bottom() {
                surface[(x, y)]
                    .set_symbol(tui::symbols::line::VERTICAL)
                    //.set_symbol(" ")
                    .set_style(border_style);
            }
        }

        // if config.inline_diagnostics.disabled()
        if config.enable_diagnostics
            && config.enable_diagnostics_messages
            && config.inline_diagnostics.disabled()
            && config.end_of_line_diagnostics == DiagnosticFilter::Disable
        {
            Self::render_diagnostics(doc, view, inner, surface, theme);
        }

        if view.header_height() > 0 {
            breadcrumbs::render(doc, view, &loader, theme, view.area, surface);
        }

        if let Some(bar) = view.scrollbar_area() {
            Self::render_scrollbar(doc, view, bar, theme, config.enable_diagnostics, surface);
        }

        let mut statusline_area = view
            .area
            .clip_top(view.area.height.saturating_sub(1))
            .clip_bottom(1); // -1 from bottom to remove commandline
                             // At the bottom beside the explorer: on under it, to the screen's edge.
        let tree = editor.tree.area();
        if view.area.bottom() == tree.bottom() {
            let (reach_left, reach_right) = self.statusline_reach;
            if view.area.left() == tree.left() && reach_left < statusline_area.left() {
                statusline_area.width += statusline_area.left() - reach_left;
                statusline_area.x = reach_left;
            }
            if view.area.right() == tree.right() && reach_right > statusline_area.right() {
                statusline_area.width = reach_right - statusline_area.x;
            }
        }

        let mut context =
            statusline::RenderContext::new(editor, doc, view, is_focused, &self.spinners);

        statusline::render(&mut context, statusline_area, surface)
    }

    /// Draws the rest of the highlighted completion after the cursor, in grey. Only at the end
    /// of a line, so it never covers text.
    fn render_ghost_text(completion: &Completion, editor: &Editor, surface: &mut Surface) {
        let config = editor.config();
        if !config.completion_menu.ghost_text {
            return;
        }
        let Some(ghost) = completion.ghost_text(config.preview_completion_insert) else {
            return;
        };
        let (view, doc) = current_ref!(editor);
        let text = doc.text().slice(..);
        let cursor = doc.selection(view.id).primary().cursor(text);
        let line = text.char_to_line(cursor);
        let line_end = text.line_to_char(line) + text.line(line).len_chars();
        if !text
            .slice(cursor..line_end)
            .chars()
            .all(char::is_whitespace)
        {
            return;
        }
        let Some(pos) = view.screen_coords_at_pos(doc, text, cursor) else {
            return;
        };
        // Relative to the text area.
        let inner = view.inner_area(doc);
        let x = inner.x + pos.col as u16;
        if x >= inner.right() {
            return;
        }
        let theme = &editor.theme;
        let style = theme
            .try_get_exact("ui.virtual.completion-preview")
            .or_else(|| theme.try_get("ui.virtual.inlay-hint"))
            .unwrap_or_else(|| theme.get("comment"));
        let y = inner.y + pos.row as u16;
        let (end, _) = surface.set_stringn(x, y, &ghost, (inner.right() - x) as usize, style);
        // Clear what follows (e.g. an end-of-line diagnostic), so it doesn't run into the ghost.
        for x in end..inner.right() {
            surface[(x, y)].set_symbol(" ");
        }
    }

    /// Like the scrollbar of menus: `fg` colors the thumb, `bg` the track. Diagnostics are
    /// marked on top, in the color of their severity (`ui.scrollbar.<severity>`, else the
    /// `<severity>` scope).
    fn render_scrollbar(
        doc: &Document,
        view: &View,
        bar: Rect,
        theme: &Theme,
        diagnostics: bool,
        surface: &mut Surface,
    ) {
        let style = theme
            .try_get("ui.scrollbar")
            .unwrap_or_else(|| theme.get("ui.menu.scroll"));
        let thumb = view.scrollbar_thumb(doc).unwrap_or_default();
        for row in 0..bar.height {
            let color = if thumb.contains(&row) {
                style.fg.unwrap_or(Color::Reset)
            } else if let Some(track) = style.bg {
                track
            } else {
                // Without a track color, leave the track blank rather than drawing it in the
                // terminal's text color, which would make it indistinguishable from the thumb.
                continue;
            };
            let cell = &mut surface[(bar.x, bar.y + row)];
            cell.set_symbol("▐");
            cell.set_fg(color);
        }

        if !diagnostics || doc.diagnostics().is_empty() {
            return;
        }
        // The most severe diagnostic of each row.
        let mut marks: Vec<Option<Severity>> = vec![None; bar.height as usize];
        for diagnostic in doc.diagnostics() {
            if let Some(row) = view.scrollbar_row_of_line(doc, diagnostic.line) {
                let mark = &mut marks[row as usize];
                *mark = (*mark).max(Some(diagnostic.severity()));
            }
        }
        let severity_color = |severity: Severity| {
            let name = match severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Info => "info",
                Severity::Hint => "hint",
            };
            theme
                .try_get_exact(&format!("ui.scrollbar.{name}"))
                .unwrap_or_else(|| theme.get(name))
                .fg
        };
        let colors = [
            Severity::Hint,
            Severity::Info,
            Severity::Warning,
            Severity::Error,
        ]
        .map(severity_color);
        for (row, mark) in marks.into_iter().enumerate() {
            let Some(color) = mark.and_then(|severity| colors[severity as usize]) else {
                continue;
            };
            let cell = &mut surface[(bar.x, bar.y + row as u16)];
            cell.set_symbol("▐");
            cell.set_fg(color);
        }
    }

    fn render_inline_blame(
        inline_blame: &InlineBlameConfig,
        doc: &Document,
        view: &View,
        decorations: &mut DecorationManager,
        theme: &Theme,
    ) {
        const INLINE_BLAME_SCOPE: &str = "ui.virtual.inline-blame";
        let text = doc.text();
        match inline_blame.show {
            InlineBlameShow::Never => (),
            InlineBlameShow::CursorLine => {
                let cursor_line_idx = doc.cursor_line(view.id);

                // do not render inline blame for empty lines to reduce visual noise
                if text.line(cursor_line_idx) != doc.line_ending.as_str() {
                    if let Ok(line_blame) =
                        doc.line_blame(cursor_line_idx as u32, &inline_blame.format)
                    {
                        decorations.add_decoration(InlineBlame::new(
                            theme.get(INLINE_BLAME_SCOPE),
                            text_decorations::blame::LineBlame::OneLine((
                                cursor_line_idx,
                                line_blame,
                            )),
                        ));
                    };
                }
            }
            InlineBlameShow::AllLines => {
                let mut blame_lines = vec![None; text.len_lines()];

                let blame_for_all_lines = view.line_range(doc).filter_map(|line_idx| {
                    // do not render inline blame for empty lines to reduce visual noise
                    if text.line(line_idx) != doc.line_ending.as_str() {
                        doc.line_blame(line_idx as u32, &inline_blame.format)
                            .ok()
                            .map(|blame| (line_idx, blame))
                    } else {
                        None
                    }
                });

                for (line_idx, blame) in blame_for_all_lines {
                    blame_lines[line_idx] = Some(blame);
                }

                decorations.add_decoration(InlineBlame::new(
                    theme.get(INLINE_BLAME_SCOPE),
                    text_decorations::blame::LineBlame::ManyLines(blame_lines),
                ));
            }
        }
    }

    pub fn render_rulers(
        editor: &Editor,
        doc: &Document,
        view: &View,
        viewport: Rect,
        surface: &mut Surface,
        theme: &Theme,
    ) {
        let editor_rulers = &editor.config().rulers;
        let ruler_theme = theme
            .try_get("ui.virtual.ruler")
            .unwrap_or_else(|| Style::default().bg(Color::Red));

        let rulers = doc
            .language_config()
            .and_then(|config| config.rulers.as_ref())
            .unwrap_or(editor_rulers);

        let view_offset = doc.view_offset(view.id);

        rulers
            .iter()
            // View might be horizontally scrolled, convert from absolute distance
            // from the 1st column to relative distance from left of viewport
            .filter_map(|ruler| ruler.checked_sub(1 + view_offset.horizontal_offset as u16))
            .filter(|ruler| ruler < &viewport.width)
            .map(|ruler| viewport.clip_left(ruler).with_width(1))
            .for_each(|area| surface.set_style(area, ruler_theme))
    }

    /// Returns how many document lines (starting at the line containing `anchor`)
    /// are needed to fill `height` rows when the lines inside `folds` are hidden.
    /// `folds` must be sorted by their start, see [`TextAnnotations::add_folds`].
    fn viewport_doc_lines(
        text: helix_core::RopeSlice,
        anchor: usize,
        height: u16,
        folds: &[std::ops::Range<usize>],
    ) -> usize {
        let len_chars = text.len_chars();
        let row = text.char_to_line(anchor.min(len_chars));
        let row_start = text.line_to_char(row);
        // the next document line that has not been accounted for yet
        let mut doc_line = row;
        // rows of the viewport that are still left to fill
        let mut remaining = height as usize;

        for fold in folds.iter().filter(|fold| fold.end > row_start) {
            let start_line = text.char_to_line(fold.start.min(len_chars)).max(row);
            let end_line = text.char_to_line(fold.end.min(len_chars));
            // the lines up to (and including) the fold start are displayed normally,
            // the text after the fold end continues on the row of the fold start
            let visible = (start_line + 1).saturating_sub(doc_line);
            if visible > remaining {
                break;
            }
            remaining -= visible;
            doc_line = doc_line.max(end_line + 1);
        }

        doc_line + remaining - row
    }

    fn viewport_byte_range(
        text: helix_core::RopeSlice,
        row: usize,
        height: usize,
    ) -> std::ops::Range<usize> {
        // Calculate viewport byte ranges:
        // Saturating subs to make it inclusive zero indexing.
        let last_line = text.len_lines().saturating_sub(1);
        let last_visible_line = (row + height).saturating_sub(1).min(last_line);
        let start = text.line_to_byte(row.min(last_line));
        let end = text.line_to_byte(last_visible_line + 1);

        start..end
    }

    /// Get the syntax highlighter for a document in a view represented by the first line
    /// and column (`offset`) and the last line. This is done instead of using a view
    /// directly to enable rendering syntax highlighted docs anywhere (eg. picker preview)
    pub fn doc_syntax_highlighter<'editor>(
        doc: &'editor Document,
        anchor: usize,
        height: usize,
        loader: &'editor syntax::Loader,
    ) -> Option<syntax::Highlighter<'editor>> {
        let syntax = doc.syntax()?;
        let text = doc.text().slice(..);
        let row = text.char_to_line(anchor.min(text.len_chars()));
        let range = Self::viewport_byte_range(text, row, height);
        let range = range.start as u32..range.end as u32;

        let highlighter = syntax.highlighter(text, loader, range);
        Some(highlighter)
    }

    pub fn overlay_syntax_highlights(
        doc: &Document,
        anchor: usize,
        height: usize,
        text_annotations: &TextAnnotations,
    ) -> OverlayHighlights {
        let text = doc.text().slice(..);
        let row = text.char_to_line(anchor.min(text.len_chars()));

        let mut range = Self::viewport_byte_range(text, row, height);
        range = text.byte_to_char(range.start)..text.byte_to_char(range.end);

        text_annotations.collect_overlay_highlights(range)
    }

    pub fn doc_rainbow_highlights(
        doc: &Document,
        anchor: usize,
        height: usize,
        theme: &Theme,
        loader: &syntax::Loader,
    ) -> Option<OverlayHighlights> {
        let syntax = doc.syntax()?;
        let text = doc.text().slice(..);
        let row = text.char_to_line(anchor.min(text.len_chars()));
        let visible_range = Self::viewport_byte_range(text, row, height);
        let start = syntax::child_for_byte_range(
            &syntax.tree().root_node(),
            visible_range.start as u32..visible_range.end as u32,
        )
        .map_or(visible_range.start as u32, |node| node.start_byte());
        let range = start..visible_range.end as u32;

        Some(syntax.rainbow_highlights(text, theme.rainbow_bracket_length(), loader, range))
    }

    /// Get highlight spans for document diagnostics
    pub fn doc_diagnostics_highlights_into(
        doc: &Document,
        theme: &Theme,
        overlay_highlights: &mut Vec<OverlayHighlights>,
    ) {
        // Skip redundant work if no diagnostics.
        if doc.diagnostics().is_empty() {
            return;
        }

        use helix_core::diagnostic::{DiagnosticTag, Range, Severity};
        let get_scope_of = |scope| {
            theme
                .find_highlight_exact(scope)
                // get one of the themes below as fallback values
                .or_else(|| theme.find_highlight_exact("diagnostic"))
                .or_else(|| theme.find_highlight_exact("ui.cursor"))
                .or_else(|| theme.find_highlight_exact("ui.selection"))
                .expect(
                    "at least one of the following scopes must be defined in the theme: `diagnostic`, `ui.cursor`, or `ui.selection`",
                )
        };

        // Diagnostic tags
        let unnecessary = theme.find_highlight_exact("diagnostic.unnecessary");
        let deprecated = theme.find_highlight_exact("diagnostic.deprecated");

        let mut default_vec = Vec::new();
        let mut info_vec = Vec::new();
        let mut hint_vec = Vec::new();
        let mut warning_vec = Vec::new();
        let mut error_vec = Vec::new();
        let mut unnecessary_vec = Vec::new();
        let mut deprecated_vec = Vec::new();

        let push_diagnostic = |vec: &mut Vec<ops::Range<usize>>, range: Range| {
            // If any diagnostic overlaps ranges with the prior diagnostic,
            // merge the two together. Otherwise push a new span.
            match vec.last_mut() {
                Some(existing_range) if range.start <= existing_range.end => {
                    // This branch merges overlapping diagnostics, assuming that the current
                    // diagnostic starts on range.start or later. If this assertion fails,
                    // we will discard some part of `diagnostic`. This implies that
                    // `doc.diagnostics()` is not sorted by `diagnostic.range`.
                    debug_assert!(existing_range.start <= range.start);
                    existing_range.end = range.end.max(existing_range.end)
                }
                _ => vec.push(range.start..range.end),
            }
        };

        for diagnostic in doc.diagnostics() {
            // Separate diagnostics into different Vecs by severity.
            let vec = match diagnostic.severity {
                Some(Severity::Info) => &mut info_vec,
                Some(Severity::Hint) => &mut hint_vec,
                Some(Severity::Warning) => &mut warning_vec,
                Some(Severity::Error) => &mut error_vec,
                _ => &mut default_vec,
            };

            // If the diagnostic has tags and a non-warning/error severity, skip rendering
            // the diagnostic as info/hint/default and only render it as unnecessary/deprecated
            // instead. For warning/error diagnostics, render both the severity highlight and
            // the tag highlight.
            if diagnostic.tags.is_empty()
                || matches!(
                    diagnostic.severity,
                    Some(Severity::Warning | Severity::Error)
                )
            {
                push_diagnostic(vec, diagnostic.range);
            }

            for tag in &diagnostic.tags {
                match tag {
                    DiagnosticTag::Unnecessary => {
                        if unnecessary.is_some() {
                            push_diagnostic(&mut unnecessary_vec, diagnostic.range)
                        }
                    }
                    DiagnosticTag::Deprecated => {
                        if deprecated.is_some() {
                            push_diagnostic(&mut deprecated_vec, diagnostic.range)
                        }
                    }
                }
            }
        }

        overlay_highlights.push(OverlayHighlights::Homogeneous {
            highlight: get_scope_of("diagnostic"),
            ranges: default_vec,
        });
        if let Some(highlight) = unnecessary {
            overlay_highlights.push(OverlayHighlights::Homogeneous {
                highlight,
                ranges: unnecessary_vec,
            });
        }
        if let Some(highlight) = deprecated {
            overlay_highlights.push(OverlayHighlights::Homogeneous {
                highlight,
                ranges: deprecated_vec,
            });
        }
        overlay_highlights.extend([
            OverlayHighlights::Homogeneous {
                highlight: get_scope_of("diagnostic.info"),
                ranges: info_vec,
            },
            OverlayHighlights::Homogeneous {
                highlight: get_scope_of("diagnostic.hint"),
                ranges: hint_vec,
            },
            OverlayHighlights::Homogeneous {
                highlight: get_scope_of("diagnostic.warning"),
                ranges: warning_vec,
            },
            OverlayHighlights::Homogeneous {
                highlight: get_scope_of("diagnostic.error"),
                ranges: error_vec,
            },
        ]);
    }

    pub fn doc_document_highlights(
        doc: &Document,
        view: &View,
        theme: &Theme,
    ) -> Option<OverlayHighlights> {
        let ranges = doc.document_highlights(view.id)?;
        if ranges.is_empty() {
            return None;
        }

        let highlight = theme
            .find_highlight_exact("ui.highlight")
            .or_else(|| theme.find_highlight_exact("ui.selection"))
            .or_else(|| theme.find_highlight_exact("ui.cursor"))?;

        Some(OverlayHighlights::Homogeneous {
            highlight,
            ranges: ranges.to_vec(),
        })
    }

    /// Matches of the view's last search in the `doc_lines` document lines from `anchor` (the
    /// lines on screen). Only the visible text is searched, so this costs the same on any
    /// document size.
    pub fn search_match_highlights(
        doc: &Document,
        view: &View,
        anchor: usize,
        doc_lines: usize,
        theme: &Theme,
    ) -> Option<OverlayHighlights> {
        use helix_stdx::rope::RopeSliceExt;

        let (regex, version) = view.search_highlight.as_ref()?;
        if *version != doc.version() {
            return None;
        }
        let highlight = theme
            .find_highlight_exact("ui.highlight.search")
            .or_else(|| theme.find_highlight_exact("ui.selection"))?;

        let text = doc.text().slice(..);
        let row = text.char_to_line(anchor.min(text.len_chars()));
        let visible = Self::viewport_byte_range(text, row, doc_lines);
        let ranges: Vec<_> = regex
            .find_iter(text.regex_input_at_bytes(visible))
            .filter(|mat| !mat.is_empty())
            .map(|mat| text.byte_to_char(mat.start())..text.byte_to_char(mat.end()))
            .collect();
        if ranges.is_empty() {
            return None;
        }
        Some(OverlayHighlights::Homogeneous { highlight, ranges })
    }

    pub fn doc_document_link_highlights(
        doc: &Document,
        theme: &Theme,
    ) -> Option<OverlayHighlights> {
        let highlight = theme
            .find_highlight_exact("markup.link.url")
            .or_else(|| theme.find_highlight_exact("markup.link"))?;

        if doc.document_links.is_empty() {
            return None;
        }

        let mut ranges: Vec<ops::Range<usize>> = Vec::new();
        for link in &doc.document_links {
            if link.start >= link.end {
                continue;
            }

            match ranges.last_mut() {
                Some(existing_range) if link.start <= existing_range.end => {
                    existing_range.end = existing_range.end.max(link.end);
                }
                _ => ranges.push(link.start..link.end),
            }
        }

        if ranges.is_empty() {
            return None;
        }

        Some(OverlayHighlights::Homogeneous { highlight, ranges })
    }

    /// Get highlight spans for selections in a document view.
    pub fn doc_selection_highlights(
        mode: Mode,
        doc: &Document,
        view: &View,
        theme: &Theme,
        cursor_shape_config: &CursorShapeConfig,
        paint_primary_block: bool,
    ) -> OverlayHighlights {
        let text = doc.text().slice(..);
        let selection = doc.selection(view.id);
        let primary_idx = selection.primary_index();

        let cursorkind = cursor_shape_config.from_mode(mode);
        let cursor_is_block = cursorkind == CursorKind::Block;

        let selection_scope = theme
            .find_highlight_exact("ui.selection")
            .expect("could not find `ui.selection` scope in the theme!");
        let primary_selection_scope = theme
            .find_highlight_exact("ui.selection.primary")
            .unwrap_or(selection_scope);

        let base_cursor_scope = theme
            .find_highlight_exact("ui.cursor")
            .unwrap_or(selection_scope);
        let base_primary_cursor_scope = theme
            .find_highlight("ui.cursor.primary")
            .unwrap_or(base_cursor_scope);

        let cursor_scope = match mode {
            Mode::Insert => theme.find_highlight_exact("ui.cursor.insert"),
            Mode::Select => theme.find_highlight_exact("ui.cursor.select"),
            Mode::Normal => theme.find_highlight_exact("ui.cursor.normal"),
        }
        .unwrap_or(base_cursor_scope);

        let primary_cursor_scope = match mode {
            Mode::Insert => theme.find_highlight_exact("ui.cursor.primary.insert"),
            Mode::Select => theme.find_highlight_exact("ui.cursor.primary.select"),
            Mode::Normal => theme.find_highlight_exact("ui.cursor.primary.normal"),
        }
        .unwrap_or(base_primary_cursor_scope);

        let mut spans = Vec::new();
        for (i, range) in selection.iter().enumerate() {
            let selection_is_primary = i == primary_idx;
            let (cursor_scope, selection_scope) = if selection_is_primary {
                (primary_cursor_scope, primary_selection_scope)
            } else {
                (cursor_scope, selection_scope)
            };

            // Special-case: cursor at end of the rope.
            if range.head == range.anchor && range.head == text.len_chars() {
                if !selection_is_primary || (cursor_is_block && paint_primary_block) {
                    // Bar and underline cursors are drawn by the terminal
                    // BUG: If the editor area loses focus while having a bar or
                    // underline cursor (eg. when a regex prompt has focus) then
                    // the primary cursor will be invisible. This doesn't happen
                    // with block cursors since we manually draw *all* cursors.
                    spans.push((cursor_scope, range.head..range.head + 1));
                }
                continue;
            }

            let range = range.min_width_1(text);
            if range.head > range.anchor {
                // Standard case.
                let cursor_start = prev_grapheme_boundary(text, range.head);
                // non block cursors look like they exclude the cursor
                let selection_end =
                    if selection_is_primary && !cursor_is_block && mode != Mode::Insert {
                        range.head
                    } else {
                        cursor_start
                    };
                spans.push((selection_scope, range.anchor..selection_end));
                // add block cursors
                // skip primary cursor if the terminal draws it: when unfocused, or by config
                if !selection_is_primary || (cursor_is_block && paint_primary_block) {
                    spans.push((cursor_scope, cursor_start..range.head));
                }
            } else {
                // Reverse case.
                let cursor_end = next_grapheme_boundary(text, range.head);
                // add block cursors
                // skip primary cursor if the terminal draws it: when unfocused, or by config
                if !selection_is_primary || (cursor_is_block && paint_primary_block) {
                    spans.push((cursor_scope, range.head..cursor_end));
                }
                // non block cursors look like they exclude the cursor
                let selection_start = if selection_is_primary
                    && !cursor_is_block
                    && !(mode == Mode::Insert && cursor_end == range.anchor)
                {
                    range.head
                } else {
                    cursor_end
                };
                spans.push((selection_scope, selection_start..range.anchor));
            }
        }

        OverlayHighlights::Heterogenous { highlights: spans }
    }

    /// Render brace match, etc (meant for the focused view only)
    pub fn highlight_focused_view_elements(
        view: &View,
        doc: &Document,
        theme: &Theme,
    ) -> Option<OverlayHighlights> {
        // Highlight matching braces
        let syntax = doc.syntax()?;
        let highlight = theme.find_highlight_exact("ui.cursor.match")?;
        let text = doc.text().slice(..);
        let pos = doc.selection(view.id).primary().cursor(text);
        let pos = helix_core::match_brackets::find_matching_bracket(syntax, text, pos)?;
        Some(OverlayHighlights::single(highlight, pos..pos + 1))
    }

    pub fn tabstop_highlights(doc: &Document, theme: &Theme) -> Option<OverlayHighlights> {
        let snippet = doc.active_snippet.as_ref()?;
        let highlight = theme.find_highlight_exact("tabstop")?;
        let mut ranges = Vec::new();
        for tabstop in snippet.tabstops() {
            ranges.extend(tabstop.ranges.iter().map(|range| range.start..range.end));
        }
        Some(OverlayHighlights::Homogeneous { highlight, ranges })
    }

    fn bufferline_background(editor: &Editor) -> Style {
        editor
            .theme
            .try_get("ui.bufferline.background")
            .unwrap_or_else(|| editor.theme.get("ui.statusline"))
    }

    /// Renders the open buffers into `viewport`, a list of names or (`tabs`) tabs sharing its
    /// width. Gives each buffer's columns, and whether it is the current one.
    pub fn render_bufferline(
        editor: &Editor,
        viewport: Rect,
        surface: &mut Surface,
        tabs: bool,
    ) -> Vec<(ops::Range<u16>, helix_view::DocumentId, bool)> {
        let numbered = editor.config().bufferline_tab_numbers;
        let scratch = PathBuf::from(SCRATCH_BUFFER_NAME); // default filename to use for scratch buffer
        surface.clear_with(viewport, Self::bufferline_background(editor));

        let bufferline_active = editor
            .theme
            .try_get("ui.bufferline.active")
            .unwrap_or_else(|| editor.theme.get("ui.statusline.active"));

        let bufferline_inactive = editor
            .theme
            .try_get("ui.bufferline")
            .unwrap_or_else(|| editor.theme.get("ui.statusline.inactive"));

        let current_doc = view!(editor).doc;
        let name = |doc: &Document| {
            doc.path()
                .unwrap_or(&scratch)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        let mut placed = Vec::new();

        if tabs {
            let docs: Vec<&Document> = editor.documents().collect();
            let Some(active) = docs.iter().position(|doc| doc.id() == current_doc) else {
                return placed;
            };
            // Equal shares of the width; with too many tabs to fit, the ones around the current.
            const MIN_TAB: u16 = 14;
            let fit = (viewport.width / MIN_TAB).max(1) as usize;
            let count = docs.len().min(fit);
            let first = active.saturating_sub(count / 2).min(docs.len() - count);
            let base = viewport.width / count as u16;
            let extra = viewport.width % count as u16;
            let separator = helix_view::gutter::separator_style(&editor.theme, "bufferline");
            let mut x = viewport.x;
            for (i, doc) in docs[first..first + count].iter().enumerate() {
                let index = first + i;
                let width = base + u16::from((i as u16) < extra);
                let is_active = index == active;
                let style = if is_active {
                    bufferline_active
                } else {
                    bufferline_inactive
                };
                let tab = Rect::new(x, viewport.y, width, 1);
                surface.clear_with(tab, style);
                // A thin line between two tabs that aren't current.
                if i > 0 && !is_active && index - 1 != active {
                    surface.set_stringn(
                        x,
                        viewport.y,
                        "▏",
                        1,
                        style.fg(separator.fg.unwrap_or(Color::Reset)),
                    );
                }
                // More tabs than fit: say so at the ends.
                let mut label = name(doc);
                // Its number, as `:buffer-goto` counts.
                let number = if numbered {
                    format!("{} ", index + 1)
                } else {
                    String::new()
                };
                label.insert_str(0, &number);
                if doc.is_modified() {
                    label.push_str(" ●");
                }
                let arrow = if i == 0 && first > 0 { "‹ " } else { "" };
                label.insert_str(0, arrow);
                if i + 1 == count && first + count < docs.len() {
                    label.push_str(" ›");
                }
                let room = width.saturating_sub(2) as usize;
                let label = truncate_label(&label, room);
                let label_width =
                    helix_core::unicode::width::UnicodeWidthStr::width(label.as_str()) as u16;
                let left = x + (width.saturating_sub(label_width)) / 2;
                surface.set_stringn(left, viewport.y, &label, room, style);
                // The number dimmed (without its space), where it fits.
                let digits = number.len().saturating_sub(1) as u16;
                let start = left + arrow.chars().count() as u16;
                if digits > 0 && start + digits <= left + label_width {
                    let number_style = editor
                        .theme
                        .try_get_exact("ui.bufferline.number")
                        .map(|number| style.patch(number))
                        .unwrap_or_else(|| style.add_modifier(Modifier::DIM));
                    surface.set_style(Rect::new(start, viewport.y, digits, 1), number_style);
                }
                placed.push((x..x + width, doc.id(), is_active));
                x += width;
            }
            return placed;
        }

        let mut x = viewport.x;
        for doc in editor.documents() {
            let is_active = current_doc == doc.id();
            let style = if is_active {
                bufferline_active
            } else {
                bufferline_inactive
            };

            let text = format!(
                " {}{} ",
                name(doc),
                if doc.is_modified() { "[+]" } else { "" }
            );
            let rem_width = viewport.right().saturating_sub(x);

            let start = x;
            x = surface
                .set_stringn(x, viewport.y, &text, rem_width as usize, style)
                .0;
            placed.push((start..x, doc.id(), is_active));

            if x >= viewport.right() {
                break;
            }
        }
        placed
    }

    /// The code lens drawn at a screen position.
    fn code_lens_at(
        editor: &Editor,
        row: u16,
        column: u16,
    ) -> Option<helix_view::code_lens::CodeLens> {
        use text_decorations::code_lens::{lens_at_column, lens_rows};
        if !editor.config().code_lens.enable {
            return None;
        }
        let (view, _) = editor.tree.views().find(|(view, _)| {
            let area = view.area;
            (area.left()..area.right()).contains(&column)
                && (area.top()..area.bottom()).contains(&row)
        })?;
        let doc = &editor.documents[&view.doc];
        if doc.code_lenses.is_empty() {
            return None;
        }
        let inner = view.inner_area(doc);
        if !(inner.left()..inner.right()).contains(&column)
            || !(inner.top()..inner.bottom()).contains(&row)
        {
            return None;
        }
        let text = doc.text().slice(..);
        let horizontal_offset = doc.view_offset(view.id).horizontal_offset;
        // A lens row is right above the first row of its line.
        let row_below = row - inner.top() + 1;
        let lens_row = lens_rows(doc, view).into_iter().find(|lens_row| {
            lens_row.line > 0
                && view
                    .screen_coords_at_pos(doc, text, text.line_to_char(lens_row.line))
                    .is_some_and(|pos| pos.row == row_below as usize)
        })?;
        let col =
            ((column - inner.left()) as usize + horizontal_offset).checked_sub(lens_row.indent)?;
        lens_at_column(&lens_row, &doc.code_lenses, col).map(|i| doc.code_lenses[i].clone())
    }

    pub fn render_gutter<'d>(
        editor: &'d Editor,
        doc: &'d Document,
        view: &View,
        viewport: Rect,
        theme: &Theme,
        is_focused: bool,
        decoration_manager: &mut DecorationManager<'d>,
    ) {
        let text = doc.text().slice(..);
        let cursors: Rc<[_]> = doc
            .selection(view.id)
            .iter()
            .map(|range| range.cursor_line(text))
            .collect();

        let mut offset = 0;

        let gutter_style = theme.get("ui.gutter");
        let gutter_selected_style = theme.get("ui.gutter.selected");
        let gutter_style_virtual = theme.get("ui.gutter.virtual");
        let gutter_selected_style_virtual = theme.get("ui.gutter.selected.virtual");

        for gutter_type in view.gutters() {
            let mut gutter = gutter_type.style(editor, doc, view, theme, is_focused);
            let width = gutter_type.width(view, doc);
            // avoid lots of small allocations by reusing a text buffer for each line
            let mut text = String::with_capacity(width);
            let cursors = cursors.clone();
            let gutter_decoration = move |renderer: &mut TextRenderer, pos: LinePos| {
                // TODO handle softwrap in gutters
                let selected = cursors.contains(&pos.doc_line);
                let x = viewport.x + offset;
                let y = pos.visual_line;

                let gutter_style = match (selected, pos.first_visual_line) {
                    (false, true) => gutter_style,
                    (true, true) => gutter_selected_style,
                    (false, false) => gutter_style_virtual,
                    (true, false) => gutter_selected_style_virtual,
                };

                if let Some(style) =
                    gutter(pos.doc_line, selected, pos.first_visual_line, &mut text)
                {
                    // Text narrower than the gutter is right-aligned, the rest left plain (a
                    // boxed line number is just the number).
                    let text_width = text.width().min(width);
                    if text_width < width {
                        renderer.set_style(
                            Rect::new(x, y, (width - text_width) as u16, 1),
                            gutter_style,
                        );
                    }
                    let x = x + (width - text_width) as u16;
                    renderer.set_stringn(x, y, &text, text_width, gutter_style.patch(style));
                } else {
                    renderer.set_style(
                        Rect {
                            x,
                            y,
                            width: width as u16,
                            height: 1,
                        },
                        gutter_style,
                    );
                }
                text.clear();
            };
            decoration_manager.add_decoration(gutter_decoration);

            offset += width as u16;
        }
    }

    pub fn render_diagnostics(
        doc: &Document,
        view: &View,
        viewport: Rect,
        surface: &mut Surface,
        theme: &Theme,
    ) {
        use helix_core::diagnostic::Severity;
        use tui::{
            layout::Alignment,
            text::Text,
            widgets::{Paragraph, Widget, Wrap},
        };

        let cursor = doc
            .selection(view.id)
            .primary()
            .cursor(doc.text().slice(..));

        let diagnostics = doc.diagnostics().iter().filter(|diagnostic| {
            diagnostic.range.start <= cursor && diagnostic.range.end >= cursor
        });

        let warning = theme.get("warning");
        let error = theme.get("error");
        let info = theme.get("info");
        let hint = theme.get("hint");

        let mut lines = Vec::new();
        let background_style = theme.get("ui.background");
        for diagnostic in diagnostics {
            let style = Style::reset()
                .patch(background_style)
                .patch(match diagnostic.severity {
                    Some(Severity::Error) => error,
                    Some(Severity::Warning) | None => warning,
                    Some(Severity::Info) => info,
                    Some(Severity::Hint) => hint,
                });
            let text = Text::styled(&diagnostic.message, style);
            lines.extend(text.lines);
            let code = diagnostic.code.as_ref().map(|x| match x {
                NumberOrString::Number(n) => format!("({n})"),
                NumberOrString::String(s) => format!("({s})"),
            });
            if let Some(code) = code {
                let span = Span::styled(code, style);
                lines.push(span.into());
            }
        }

        let text = Text::from(lines);
        let paragraph = Paragraph::new(&text)
            .alignment(Alignment::Right)
            .wrap(Wrap { trim: true });
        let width = 100.min(viewport.width);
        let height = 15.min(viewport.height);
        paragraph.render(
            Rect::new(viewport.right() - width, viewport.y + 1, width, height),
            surface,
        );
    }

    /// Apply the highlighting on the lines where a cursor is active
    pub fn cursorline(doc: &Document, view: &View, theme: &Theme) -> impl Decoration {
        let text = doc.text().slice(..);
        // TODO only highlight the visual line that contains the cursor instead of the full visual line
        let primary_line = doc.selection(view.id).primary().cursor_line(text);

        // The secondary_lines do contain the primary_line, it doesn't matter
        // as the else-if clause in the loop later won't test for the
        // secondary_lines if primary_line == line.
        // It's used inside a loop so the collect isn't needless:
        // https://github.com/rust-lang/rust-clippy/issues/6164
        #[allow(clippy::needless_collect)]
        let secondary_lines: Vec<_> = doc
            .selection(view.id)
            .iter()
            .map(|range| range.cursor_line(text))
            .collect();

        let primary_style = theme.get("ui.cursorline.primary");
        let secondary_style = theme.get("ui.cursorline.secondary");
        // From where the text starts: the gutter keeps its own background.
        let left = view.inner_area(doc).x;
        let width = view.area.right().saturating_sub(left);

        move |renderer: &mut TextRenderer, pos: LinePos| {
            let area = Rect::new(left, pos.visual_line, width, 1);
            if primary_line == pos.doc_line {
                renderer.set_style(area, primary_style);
            } else if secondary_lines.binary_search(&pos.doc_line).is_ok() {
                renderer.set_style(area, secondary_style);
            }
        }
    }

    /// Apply the highlighting on the columns where a cursor is active
    pub fn highlight_cursorcolumn(
        doc: &Document,
        view: &View,
        surface: &mut Surface,
        theme: &Theme,
        viewport: Rect,
        text_annotations: &TextAnnotations,
    ) {
        let text = doc.text().slice(..);

        // Manual fallback behaviour:
        // ui.cursorcolumn.{p/s} -> ui.cursorcolumn -> ui.cursorline.{p/s}
        let primary_style = theme
            .try_get_exact("ui.cursorcolumn.primary")
            .or_else(|| theme.try_get_exact("ui.cursorcolumn"))
            .unwrap_or_else(|| theme.get("ui.cursorline.primary"));
        let secondary_style = theme
            .try_get_exact("ui.cursorcolumn.secondary")
            .or_else(|| theme.try_get_exact("ui.cursorcolumn"))
            .unwrap_or_else(|| theme.get("ui.cursorline.secondary"));

        let inner_area = view.inner_area(doc);

        let selection = doc.selection(view.id);
        let view_offset = doc.view_offset(view.id);
        let primary = selection.primary();
        let text_format = doc.text_format(viewport.width, None);
        for range in selection.iter() {
            let is_primary = primary == *range;
            let cursor = range.cursor(text);

            let Position { col, .. } =
                visual_offset_from_block(text, cursor, cursor, &text_format, text_annotations).0;

            // if the cursor is horizontally in the view
            if col >= view_offset.horizontal_offset
                && inner_area.width > (col - view_offset.horizontal_offset) as u16
            {
                let area = Rect::new(
                    inner_area.x + (col - view_offset.horizontal_offset) as u16,
                    inner_area.y,
                    1,
                    inner_area.height,
                );
                if is_primary {
                    surface.set_style(area, primary_style)
                } else {
                    surface.set_style(area, secondary_style)
                }
            }
        }
    }

    /// Handle events by looking them up in `self.keymaps`. Returns None
    /// if event was handled (a command was executed or a subkeymap was
    /// activated). Only KeymapResult::{NotFound, Cancelled} is returned
    /// otherwise.
    fn handle_keymap_event(
        &mut self,
        mode: Mode,
        cxt: &mut commands::Context,
        event: KeyEvent,
    ) -> Option<KeymapResult> {
        let mut last_mode = mode;
        self.pseudo_pending.extend(self.keymaps.pending());
        let key_result = self.keymaps.get(mode, event);
        cxt.editor.autoinfo = self.keymaps.sticky().map(|node| node.infobox());

        let mut execute_command = |command: &commands::MappableCommand| {
            command.execute(cxt);
            helix_event::dispatch(PostCommand { command, cx: cxt });

            let current_mode = cxt.editor.mode();
            if current_mode != last_mode {
                helix_event::dispatch(OnModeSwitch {
                    old_mode: last_mode,
                    new_mode: current_mode,
                    cx: cxt,
                });

                // HAXX: if we just entered insert mode from normal, clear key buf
                // and record the command that got us into this mode.
                if current_mode == Mode::Insert {
                    // how we entered insert mode is important, and we should track that so
                    // we can repeat the side effect.
                    self.last_insert.0 = command.clone();
                    self.last_insert.1.clear();
                }
            }

            last_mode = current_mode;
        };

        match &key_result {
            KeymapResult::Matched(command) => {
                execute_command(command);
            }
            KeymapResult::Pending(node) => {
                let mut info = node.infobox();
                info.breadcrumb = self
                    .keymaps
                    .pending()
                    .iter()
                    .map(ToString::to_string)
                    .collect();
                cxt.editor.autoinfo = Some(info);
            }
            KeymapResult::MatchedSequence(commands) => {
                for command in commands {
                    execute_command(command);
                }
            }
            KeymapResult::NotFound | KeymapResult::Cancelled(_) => return Some(key_result),
        }
        None
    }

    fn insert_mode(&mut self, cx: &mut commands::Context, event: KeyEvent) {
        if let Some(keyresult) = self.handle_keymap_event(Mode::Insert, cx, event) {
            match keyresult {
                KeymapResult::NotFound => {
                    if !self.on_next_key(OnKeyCallbackKind::Fallback, cx, event) {
                        if let Some(ch) = event.char() {
                            commands::insert::insert_char(cx, ch)
                        }
                    }
                }
                KeymapResult::Cancelled(pending) => {
                    for ev in pending {
                        match ev.char() {
                            Some(ch) => commands::insert::insert_char(cx, ch),
                            None => {
                                if let KeymapResult::Matched(command) =
                                    self.keymaps.get(Mode::Insert, ev)
                                {
                                    command.execute(cx);
                                }
                            }
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
    }

    fn command_mode(&mut self, mode: Mode, cxt: &mut commands::Context, event: KeyEvent) {
        match (event, cxt.editor.count) {
            // If the count is already started and the input is a number, always continue the count.
            (key!(i @ '0'..='9'), Some(count)) => {
                let i = i.to_digit(10).unwrap() as usize;
                let count = count.get() * 10 + i;
                if count > 100_000_000 {
                    return;
                }
                cxt.editor.count = NonZeroUsize::new(count);
            }
            // A non-zero digit will start the count if that number isn't used by a keymap.
            (key!(i @ '1'..='9'), None) if !self.keymaps.contains_key(mode, event) => {
                let i = i.to_digit(10).unwrap() as usize;
                cxt.editor.count = NonZeroUsize::new(i);
            }
            // special handling for repeat operator
            (key!('.'), _) if self.keymaps.pending().is_empty() => {
                for _ in 0..cxt.editor.count.map_or(1, NonZeroUsize::into) {
                    // first execute whatever put us into insert mode
                    self.last_insert.0.execute(cxt);
                    let mut last_savepoint = None;
                    let mut last_request_savepoint = None;
                    // then replay the inputs
                    for key in self.last_insert.1.clone() {
                        match key {
                            InsertEvent::Key(key) => self.insert_mode(cxt, key),
                            InsertEvent::CompletionApply {
                                trigger_offset,
                                changes,
                            } => {
                                let (view, doc) = current!(cxt.editor);

                                if let Some(last_savepoint) = last_savepoint.as_deref() {
                                    doc.restore(view, last_savepoint, true);
                                }

                                let text = doc.text().slice(..);
                                let cursor = doc.selection(view.id).primary().cursor(text);

                                let shift_position = |pos: usize| -> usize {
                                    (pos + cursor).saturating_sub(trigger_offset)
                                };

                                let tx = Transaction::change(
                                    doc.text(),
                                    changes.iter().cloned().map(|(start, end, t)| {
                                        (shift_position(start), shift_position(end), t)
                                    }),
                                );
                                doc.apply(&tx, view.id);
                            }
                            InsertEvent::TriggerCompletion => {
                                last_savepoint = take(&mut last_request_savepoint);
                            }
                            InsertEvent::RequestCompletion => {
                                let (view, doc) = current!(cxt.editor);
                                last_request_savepoint = Some(doc.savepoint(view));
                            }
                        }
                    }
                }
                cxt.editor.count = None;
            }
            _ => {
                // set the count
                cxt.count = cxt.editor.count;
                // TODO: edge case: 0j -> reset to 1
                // if this fails, count was Some(0)
                // debug_assert!(cxt.count != 0);

                // set the register
                cxt.register = cxt.editor.selected_register.take();

                let res = self.handle_keymap_event(mode, cxt, event);
                if matches!(&res, Some(KeymapResult::NotFound)) {
                    self.on_next_key(OnKeyCallbackKind::Fallback, cxt, event);
                }
                if self.keymaps.pending().is_empty() {
                    cxt.editor.count = None
                } else {
                    cxt.editor.selected_register = cxt.register.take();
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_completion(
        &mut self,
        editor: &mut Editor,
        items: Vec<CompletionItem>,
        trigger_offset: usize,
        size: Rect,
    ) -> Option<Rect> {
        let mut completion = Completion::new(editor, items, trigger_offset);

        if completion.is_empty() {
            // skip if we got no completion results
            return None;
        }

        let area = completion.area(size, editor);
        editor.last_completion = Some(CompleteAction::Triggered);
        self.last_insert.1.push(InsertEvent::TriggerCompletion);

        // TODO : propagate required size on resize to completion too
        self.completion = Some(completion);
        Some(area)
    }

    pub fn clear_completion(&mut self, editor: &mut Editor) -> Option<OnKeyCallback> {
        self.completion = None;
        let mut on_next_key: Option<OnKeyCallback> = None;
        editor.handlers.completions.request_controller.restart();
        editor.handlers.completions.active_completions.clear();
        if let Some(last_completion) = editor.last_completion.take() {
            match last_completion {
                CompleteAction::Triggered => (),
                CompleteAction::Applied {
                    trigger_offset,
                    changes,
                    placeholder,
                } => {
                    self.last_insert.1.push(InsertEvent::CompletionApply {
                        trigger_offset,
                        changes,
                    });
                    on_next_key = placeholder.then_some(Box::new(|cx, key| {
                        if let Some(c) = key.unmodified_char() {
                            let (view, doc) = current!(cx.editor);
                            if let Some(snippet) = &doc.active_snippet {
                                doc.apply(&snippet.delete_placeholder(doc.text()), view.id);
                            }
                            commands::insert::insert_char(cx, c);
                        }
                    }))
                }
                CompleteAction::Selected { savepoint } => {
                    let (view, doc) = current!(editor);
                    doc.restore(view, &savepoint, false);
                }
            }
        }
        on_next_key
    }

    fn focus_view(&mut self, editor: &mut Editor, view_id: ViewId) {
        // Clear the completion first: `focus` commits the old view's changes, which
        // invalidates the completion's savepoint.
        if editor.tree.focus != view_id {
            self.clear_completion(editor);
        }
        editor.focus(view_id);
    }

    pub fn handle_idle_timeout(&mut self, cx: &mut commands::Context) -> EventResult {
        commands::compute_inlay_hints_for_all_views(cx.editor, cx.jobs);

        EventResult::Ignored(None)
    }
}

/// Whether the focused doc's workspace is in restricted mode and running `trust` would
/// change something visible at the workspace level.
fn workspace_trust_indicator_visible(editor: &Editor) -> bool {
    let (_, doc) = helix_view::current_ref!(editor);
    editor
        .workspace_trust
        .restricted_for_doc(doc.workspace_root(), doc.servers_to_load())
}

impl EditorView {
    /// must be called whenever the editor processed input that
    /// is not a `KeyEvent`. In these cases any pending keys/on next
    /// key callbacks must be canceled.
    fn handle_non_key_input(&mut self, cxt: &mut commands::Context) {
        cxt.editor.status_msg = None;
        cxt.editor.reset_idle_timer();
        // HACKS: create a fake key event that will never trigger any actual map
        // and therefore simply acts as "dismiss"
        let null_key_event = KeyEvent {
            code: KeyCode::Null,
            modifiers: KeyModifiers::empty(),
        };
        // dismiss any pending keys
        if let Some((on_next_key, _)) = self.on_next_key.take() {
            on_next_key(cxt, null_key_event);
        }
        self.handle_keymap_event(cxt.editor.mode, cxt, null_key_event);
        self.pseudo_pending.clear();
    }

    /// Scrolls the view so that its scrollbar thumb is centered on the screen row `row`, moving
    /// the cursor into the view like scrolling with the mouse wheel does.
    /// Starts the hover popup timer when the mouse moves onto a word, and drops the popup when
    /// it moves off it (with the returned callback).
    fn mouse_hover(
        &mut self,
        cxt: &mut commands::Context,
        row: u16,
        column: u16,
    ) -> Option<crate::compositor::Callback> {
        let editor = &*cxt.editor;
        let config = editor.config();
        let word = (config.lsp.mouse_hover && self.completion.is_none())
            .then(|| {
                editor.tree.views().find_map(|(view, _focus)| {
                    let doc = &editor.documents[&view.doc];
                    let pos = view.pos_at_screen_coords(doc, row, column, true)?;
                    Some((view.id, doc, pos))
                })
            })
            .flatten()
            .and_then(|(view, doc, pos)| {
                let text = doc.text().slice(..);
                if pos >= text.len_chars() || !helix_core::chars::char_is_word(text.char(pos)) {
                    return None;
                }
                doc.language_servers_with_feature(syntax::config::LanguageServerFeature::Hover)
                    .next()?;
                let range = helix_core::textobject::textobject_word(
                    text,
                    Range::point(pos),
                    helix_core::textobject::TextObject::Inside,
                    1,
                    false,
                );
                Some((view, doc.id(), pos, range.from()..range.to()))
            });
        match word {
            // Still on the same word: let the timer (or popup) be.
            Some((view, _, _, ref range))
                if self.mouse_hover_word.as_ref() == Some(&(view, range.clone())) =>
            {
                None
            }
            Some((view, doc, pos, range)) => {
                let close = self.end_mouse_hover(cxt);
                crate::handlers::mouse_hover::hover(cxt.editor, doc, view, pos, row, column);
                self.mouse_hover_word = Some((view, range));
                close
            }
            None => self.end_mouse_hover(cxt),
        }
    }

    /// Cancels a pending hover popup; the returned callback closes a shown one.
    fn end_mouse_hover(
        &mut self,
        cxt: &mut commands::Context,
    ) -> Option<crate::compositor::Callback> {
        self.mouse_hover_word.take()?;
        crate::handlers::mouse_hover::cancel(cxt.editor);
        Some(Box::new(|compositor, _| {
            compositor.remove(crate::handlers::mouse_hover::ID);
        }))
    }

    fn scroll_to_scrollbar_row(cxt: &mut commands::Context, view_id: ViewId, row: u16) {
        cxt.editor.focus(view_id);
        let (view, doc) = current!(cxt.editor);
        let Some(bar) = view.scrollbar_area() else {
            return;
        };
        let line = view.scrollbar_line_at(doc, row.saturating_sub(bar.y).min(bar.height - 1));
        let mut offset = doc.view_offset(view_id);
        let top = doc
            .text()
            .char_to_line(offset.anchor.min(doc.text().len_chars()));
        if line == top && offset.vertical_offset == 0 {
            return;
        }
        let direction = if line > top {
            Direction::Forward
        } else {
            Direction::Backward
        };
        offset.anchor = doc.text().line_to_char(line);
        offset.vertical_offset = 0;
        doc.set_view_offset(view_id, offset);
        // Scrolling by 0 lines only pulls the cursor back into the view.
        commands::scroll(cxt, 0, direction, false);
    }

    fn handle_mouse_event(
        &mut self,
        event: &MouseEvent,
        cxt: &mut commands::Context,
    ) -> EventResult {
        if event.kind == MouseEventKind::Moved {
            // Consumed when closing a popup, so that the editor is redrawn without it.
            return match self.mouse_hover(cxt, event.row, event.column) {
                Some(close) => EventResult::Consumed(Some(close)),
                None => EventResult::Ignored(None),
            };
        }
        if cxt.editor.explorer.open {
            if let Some(explorer) = &mut self.explorer {
                if explorer.handle_mouse(event, cxt) {
                    return EventResult::Consumed(None);
                }
            }
        }
        // Clicks and scrolls end hovering.
        let close_hover = self.end_mouse_hover(cxt);
        match (self.handle_mouse_action(event, cxt), close_hover) {
            (result, None) => result,
            (EventResult::Consumed(callback), Some(close)) => {
                EventResult::Consumed(Some(chain_callbacks(close, callback)))
            }
            (EventResult::Ignored(callback), Some(close)) => {
                EventResult::Ignored(Some(chain_callbacks(close, callback)))
            }
        }
    }

    fn handle_mouse_action(
        &mut self,
        event: &MouseEvent,
        cxt: &mut commands::Context,
    ) -> EventResult {
        self.handle_non_key_input(cxt);
        if matches!(
            event.kind,
            MouseEventKind::Down(MouseButton::Left)
                | MouseEventKind::Up(MouseButton::Right | MouseButton::Middle)
        ) {
            self.clear_completion(cxt.editor);
        }

        let config = cxt.editor.config();
        let MouseEvent {
            kind,
            row,
            column,
            modifiers,
            ..
        } = *event;

        let pos_and_view = |editor: &Editor, row, column, ignore_virtual_text| {
            editor.tree.views().find_map(|(view, _focus)| {
                view.pos_at_screen_coords(
                    &editor.documents[&view.doc],
                    row,
                    column,
                    ignore_virtual_text,
                )
                .map(|pos| (pos, view.id))
            })
        };

        let gutter_coords_and_view = |editor: &Editor, row, column| {
            editor.tree.views().find_map(|(view, _focus)| {
                view.gutter_coords_at_screen_coords(row, column)
                    .map(|coords| (coords, view.id))
            })
        };

        match kind {
            MouseEventKind::Down(MouseButton::Left)
                if self
                    .bufferline_buffers
                    .iter()
                    .any(|(y, columns, _)| *y == row && columns.contains(&column)) =>
            {
                let doc = self
                    .bufferline_buffers
                    .iter()
                    .find(|(y, columns, _)| *y == row && columns.contains(&column))
                    .map(|(.., doc)| *doc);
                if let Some(doc) = doc {
                    cxt.editor.switch(doc, helix_view::editor::Action::Replace);
                }
                return EventResult::Consumed(None);
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.divider_drag = cxt.editor.tree.divider_at(column, row);
                if self.divider_drag.is_some() {
                    return EventResult::Consumed(None);
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(divider) = self.divider_drag {
                    cxt.editor.tree.drag_divider(divider, column, row);
                    let ids: Vec<_> = cxt.editor.tree.views().map(|(view, _)| view.id).collect();
                    for id in ids {
                        cxt.editor.ensure_cursor_in_view(id);
                    }
                    return EventResult::Consumed(None);
                }
            }
            MouseEventKind::Up(MouseButton::Left) if self.divider_drag.take().is_some() => {
                return EventResult::Consumed(None);
            }
            _ => {}
        }

        match kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.scrollbar_drag = cxt.editor.tree.views().find_map(|(view, _focus)| {
                    let bar = view.scrollbar_area()?;
                    (column == bar.x && row >= bar.y && row < bar.bottom()).then_some(view.id)
                });
            }
            MouseEventKind::Up(MouseButton::Left) if self.scrollbar_drag.take().is_some() => {
                return EventResult::Consumed(None);
            }
            _ => {}
        }
        if let Some(view_id) = self.scrollbar_drag {
            if matches!(
                kind,
                MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Drag(MouseButton::Left)
            ) && cxt.editor.tree.contains(view_id)
            {
                Self::scroll_to_scrollbar_row(cxt, view_id, row);
                return EventResult::Consumed(None);
            }
        }

        match kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let editor = &mut cxt.editor;

                if modifiers.is_empty() {
                    if let Some(lens) = Self::code_lens_at(editor, row, column) {
                        commands::code_lens::run_lens(editor, lens);
                        return EventResult::Consumed(None);
                    }
                }

                if let Some((pos, view_id)) = pos_and_view(editor, row, column, true) {
                    self.focus_view(editor, view_id);

                    // A pinned header: go to it.
                    let config = editor.config();
                    if config.sticky_scroll.enable && modifiers.is_empty() {
                        let loader = editor.syn_loader.load();
                        let view = view!(editor, view_id);
                        let doc = doc!(editor, &view.doc);
                        if let Some(line) =
                            sticky::line_at(doc, view, &loader, config.sticky_scroll.max_lines, row)
                        {
                            let text = doc.text().slice(..);
                            let start = text.line_to_char(line);
                            let indent = helix_stdx::rope::RopeSliceExt::first_non_whitespace_char(
                                text.line(line),
                            )
                            .unwrap_or(0);
                            let doc = doc_mut!(editor, &view!(editor, view_id).doc);
                            doc.set_selection(view_id, Selection::point(start + indent));
                            editor.ensure_cursor_in_view(view_id);
                            return EventResult::Consumed(None);
                        }
                    }

                    let doc = doc_mut!(editor, &view!(editor, view_id).doc);

                    if modifiers == KeyModifiers::ALT {
                        let selection = doc.selection(view_id).clone();
                        doc.set_selection(view_id, selection.push(Range::point(pos)));
                    } else if editor.mode == Mode::Select {
                        // Discards non-primary selections for consistent UX with normal mode
                        let primary = doc.selection(view_id).primary().put_cursor(
                            doc.text().slice(..),
                            pos,
                            true,
                        );
                        editor.mouse_down_range = Some(primary);
                        doc.set_selection(view_id, Selection::single(primary.anchor, primary.head));
                    } else {
                        doc.set_selection(view_id, Selection::point(pos));
                    }

                    editor.ensure_cursor_in_view(view_id);

                    return EventResult::Consumed(None);
                }

                if let Some((coords, view_id)) = gutter_coords_and_view(editor, row, column) {
                    self.focus_view(editor, view_id);

                    let (view, doc) = current!(cxt.editor);

                    // find out which gutter column was clicked
                    let mut gutter_start = 0;
                    let clicked_gutter = view.gutters().iter().copied().find(|gutter| {
                        let width = gutter.width(view, doc);
                        let hit = (gutter_start..gutter_start + width).contains(&coords.col);
                        gutter_start += width;
                        hit
                    });
                    if clicked_gutter == Some(helix_view::editor::GutterType::Fold) {
                        if let Some(char_idx) =
                            view.pos_at_visual_coords(doc, coords.row as u16, 0, true)
                        {
                            let line = doc.text().char_to_line(char_idx);
                            let view_id = view.id;
                            commands::toggle_fold_at_line(doc, view_id, line);
                            return EventResult::Consumed(None);
                        }
                        return EventResult::Ignored(None);
                    }

                    let Some(path) = doc.path().map(ToOwned::to_owned) else {
                        return EventResult::Ignored(None);
                    };

                    if let Some(char_idx) =
                        view.pos_at_visual_coords(doc, coords.row as u16, coords.col as u16, true)
                    {
                        let line = doc.text().char_to_line(char_idx);
                        commands::dap_toggle_breakpoint_impl(cxt, path, line);
                        return EventResult::Consumed(None);
                    }
                }

                EventResult::Ignored(None)
            }

            MouseEventKind::Drag(MouseButton::Left) => {
                let (view, doc) = current!(cxt.editor);

                let pos = match view.pos_at_screen_coords(doc, row, column, true) {
                    Some(pos) => pos,
                    None => return EventResult::Ignored(None),
                };

                let mut selection = doc.selection(view.id).clone();
                let primary = selection.primary_mut();
                *primary = primary.put_cursor(doc.text().slice(..), pos, true);
                doc.set_selection(view.id, selection);
                let view_id = view.id;
                cxt.editor.ensure_cursor_in_view(view_id);
                EventResult::Consumed(None)
            }

            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let current_view = cxt.editor.tree.focus;

                let direction = match event.kind {
                    MouseEventKind::ScrollUp => Direction::Backward,
                    MouseEventKind::ScrollDown => Direction::Forward,
                    _ => unreachable!(),
                };

                match pos_and_view(cxt.editor, row, column, false) {
                    Some((_, view_id)) => cxt.editor.tree.focus = view_id,
                    None => return EventResult::Ignored(None),
                }

                let offset = config.scroll_lines.unsigned_abs();
                commands::scroll(cxt, offset, direction, false);

                cxt.editor.tree.focus = current_view;
                cxt.editor.ensure_cursor_in_view(current_view);

                EventResult::Consumed(None)
            }

            MouseEventKind::Up(MouseButton::Left) => {
                if !config.middle_click_paste {
                    return EventResult::Ignored(None);
                }

                let (view, doc) = current!(cxt.editor);

                let should_yank = match cxt.editor.mouse_down_range.take() {
                    Some(down_range) => doc.selection(view.id).primary() != down_range,
                    None => {
                        // This should not happen under normal cases. We fall back to the original
                        // behavior of yanking on non-single-char selections.
                        doc.selection(view.id)
                            .primary()
                            .slice(doc.text().slice(..))
                            .len_chars()
                            > 1
                    }
                };

                if should_yank {
                    commands::yank_main_selection_to_register(
                        cxt.editor,
                        config.mouse_yank_register,
                    );
                    EventResult::Consumed(None)
                } else {
                    EventResult::Ignored(None)
                }
            }

            MouseEventKind::Up(MouseButton::Right) => {
                if let Some((pos, view_id)) = gutter_coords_and_view(cxt.editor, row, column) {
                    self.focus_view(cxt.editor, view_id);

                    if let Some((pos, _)) = pos_and_view(cxt.editor, row, column, true) {
                        doc_mut!(cxt.editor).set_selection(view_id, Selection::point(pos));
                    } else {
                        let (view, doc) = current!(cxt.editor);

                        if let Some(pos) = view.pos_at_visual_coords(doc, pos.row as u16, 0, true) {
                            doc.set_selection(view_id, Selection::point(pos));
                            match modifiers {
                                KeyModifiers::ALT => {
                                    commands::MappableCommand::dap_edit_log.execute(cxt)
                                }
                                _ => commands::MappableCommand::dap_edit_condition.execute(cxt),
                            };
                        }
                    }

                    cxt.editor.ensure_cursor_in_view(view_id);
                    return EventResult::Consumed(None);
                }
                EventResult::Ignored(None)
            }

            MouseEventKind::Up(MouseButton::Middle) => {
                let editor = &mut cxt.editor;
                if !config.middle_click_paste {
                    return EventResult::Ignored(None);
                }

                if modifiers == KeyModifiers::ALT {
                    commands::replace_selections_with_register(
                        cxt.editor,
                        config.mouse_yank_register,
                        cxt.count(),
                    );

                    return EventResult::Consumed(None);
                }

                if let Some((pos, view_id)) = pos_and_view(editor, row, column, true) {
                    let doc = doc_mut!(editor, &view!(editor, view_id).doc);
                    doc.set_selection(view_id, Selection::point(pos));
                    self.focus_view(cxt.editor, view_id);

                    commands::paste(
                        cxt.editor,
                        config.mouse_yank_register,
                        commands::Paste::Before,
                        cxt.count(),
                    );

                    return EventResult::Consumed(None);
                }

                EventResult::Ignored(None)
            }

            _ => EventResult::Ignored(None),
        }
    }
    fn on_next_key(
        &mut self,
        kind: OnKeyCallbackKind,
        ctx: &mut commands::Context,
        event: KeyEvent,
    ) -> bool {
        if let Some((on_next_key, kind_)) = self.on_next_key.take() {
            if kind == kind_ {
                on_next_key(ctx, event);
                true
            } else {
                self.on_next_key = Some((on_next_key, kind_));
                false
            }
        } else {
            false
        }
    }
}

impl Component for EditorView {
    fn handle_event(
        &mut self,
        event: &Event,
        context: &mut crate::compositor::Context,
    ) -> EventResult {
        let mut cx = commands::Context {
            editor: context.editor,
            count: None,
            register: None,
            callback: Vec::new(),
            on_next_key_callback: None,
            jobs: context.jobs,
        };

        match event {
            Event::Paste(contents) => {
                if cx.editor.explorer.open && cx.editor.explorer.focused {
                    if let Some(explorer) = &mut self.explorer {
                        explorer.handle_paste(contents);
                        return EventResult::Consumed(None);
                    }
                }
                self.handle_non_key_input(&mut cx);
                cx.count = cx.editor.count;
                commands::paste_bracketed_value(&mut cx, contents.clone());
                cx.editor.count = None;

                let config = cx.editor.config();
                let mode = cx.editor.mode();
                let (view, doc) = current!(cx.editor);
                view.ensure_cursor_in_view(doc, config.scrolloff);

                // Store a history state if not in insert mode. Otherwise wait till we exit insert
                // to include any edits to the paste in the history state.
                if mode != Mode::Insert {
                    doc.append_changes_to_history(view);
                }

                EventResult::Consumed(None)
            }
            Event::Resize(_width, _height) => {
                // Ignore this event, we handle resizing just before rendering to screen.
                // Handling it here but not re-rendering will cause flashing
                EventResult::Consumed(None)
            }
            Event::Key(mut key) => {
                // Keys close the hover popup (it auto-closes); hovering the same word should
                // show it again.
                if self.mouse_hover_word.take().is_some() {
                    crate::handlers::mouse_hover::cancel(cx.editor);
                }
                cx.editor.reset_idle_timer();
                canonicalize_key(&mut key);

                // clear status
                cx.editor.status_msg = None;

                let mode = cx.editor.mode();

                // The explorer has the keys: it takes those it uses.
                let explorer_took = cx.editor.explorer.focused
                    && mode == Mode::Normal
                    && self.keymaps.pending().is_empty()
                    && self.on_next_key.is_none()
                    && self
                        .explorer
                        .as_mut()
                        .is_some_and(|explorer| explorer.handle_key(key, &mut cx));
                if explorer_took {
                } else if !self.on_next_key(OnKeyCallbackKind::PseudoPending, &mut cx, key) {
                    match mode {
                        Mode::Insert => {
                            // let completion swallow the event if necessary
                            let mut consumed = false;
                            if let Some(completion) = &mut self.completion {
                                let res = {
                                    // use a fake context here
                                    let mut cx = Context {
                                        editor: cx.editor,
                                        jobs: cx.jobs,
                                        scroll: None,
                                    };

                                    if let EventResult::Consumed(callback) =
                                        completion.handle_event(event, &mut cx)
                                    {
                                        consumed = true;
                                        Some(callback)
                                    } else if let EventResult::Consumed(callback) =
                                        // Helix keys: typing on accepts a selected item. With
                                        // VS Code keys only a real enter does.
                                        if completion.vscode_keys() {
                                                EventResult::Ignored(None)
                                            } else {
                                                completion
                                                    .handle_event(&Event::Key(key!(Enter)), &mut cx)
                                            }
                                    {
                                        Some(callback)
                                    } else {
                                        None
                                    }
                                };

                                if let Some(callback) = res {
                                    if callback.is_some() {
                                        // assume close_fn
                                        if let Some(cb) = self.clear_completion(cx.editor) {
                                            if consumed {
                                                cx.on_next_key_callback =
                                                    Some((cb, OnKeyCallbackKind::Fallback))
                                            } else {
                                                self.on_next_key =
                                                    Some((cb, OnKeyCallbackKind::Fallback));
                                            }
                                        }
                                    }
                                }
                            }

                            // if completion didn't take the event, we pass it onto commands
                            if !consumed {
                                self.insert_mode(&mut cx, key);

                                // record last_insert key
                                self.last_insert.1.push(InsertEvent::Key(key));
                            }
                        }
                        mode => self.command_mode(mode, &mut cx, key),
                    }
                }

                self.on_next_key = cx.on_next_key_callback.take();
                match self.on_next_key {
                    Some((_, OnKeyCallbackKind::PseudoPending)) => self.pseudo_pending.push(key),
                    _ => self.pseudo_pending.clear(),
                }

                // appease borrowck
                let callbacks = take(&mut cx.callback);

                // if the command consumed the last view, skip the render.
                // on the next loop cycle the Application will then terminate.
                if cx.editor.should_close() {
                    return EventResult::Ignored(None);
                }

                let config = cx.editor.config();
                let mode = cx.editor.mode();
                let (view, doc) = current!(cx.editor);

                view.ensure_cursor_in_view(doc, config.scrolloff);

                // Store a history state if not in insert mode. This also takes care of
                // committing changes when leaving insert mode.
                if mode != Mode::Insert {
                    doc.append_changes_to_history(view);
                }
                let callback = if callbacks.is_empty() {
                    None
                } else {
                    let callback: crate::compositor::Callback = Box::new(move |compositor, cx| {
                        for callback in callbacks {
                            callback(compositor, cx)
                        }
                    });
                    Some(callback)
                };

                EventResult::Consumed(callback)
            }

            Event::Mouse(event) => self.handle_mouse_event(event, &mut cx),
            Event::IdleTimeout => self.handle_idle_timeout(&mut cx),
            Event::FocusGained => {
                self.terminal_focused = true;
                if context.editor.config().auto_reload.focus_gained {
                    crate::handlers::auto_reload::reload_externally_modified(context.editor);
                }
                EventResult::Consumed(None)
            }
            Event::FocusLost => {
                if context.editor.config().auto_save.focus_lost {
                    let options = commands::WriteAllOptions {
                        force: false,
                        write_scratch: false,
                        auto_format: false,
                        code_actions: false,
                    };
                    if let Err(e) = commands::typed::write_all_impl(context, options) {
                        context.editor.set_error(format!("{}", e));
                    }
                }
                self.terminal_focused = false;
                EventResult::Consumed(None)
            }
        }
    }

    fn render(&mut self, area: Rect, surface: &mut Surface, cx: &mut Context) {
        // clear with background color
        surface.set_style(area, cx.editor.theme.get("ui.background"));
        let config = cx.editor.config();
        super::frame::set_fancy(config.fancy);

        // check if bufferline should be rendered
        use helix_view::editor::BufferLine;
        let use_bufferline = match config.bufferline {
            BufferLine::Always => true,
            BufferLine::Multiple if cx.editor.documents.len() > 1 => true,
            _ => false,
        };

        // -1 for commandline and -1 for bufferline
        // taken from https://github.com/helix-editor/helix/pull/12204/files by nik-rev
        // let mut editor_area = area.clip_bottom(1);

        // If merge_with_commandline option is set, then status message renders on top of the statusline, in which case we will not show the statusline
        // Otherwise, status message renders in a separate line, so we give it 1 line of vertical space
        let mut editor_area = area.clip_bottom(if config.statusline.merge_with_commandline {
            0
        } else {
            1
        });

        // Editor area decreases by 1, to give 1 line of vertical space for bufferline

        let bufferline_separator = use_bufferline && config.separators.bufferline;
        let top_area = area;
        if use_bufferline {
            editor_area = editor_area.clip_top(1);
        }
        // The statuslines of the views at the bottom reach this far: past the explorer.
        self.statusline_reach = (editor_area.left(), editor_area.right());
        // The explorer: a column between the bufferline and the statuslines, beside the views.
        let mut scrollbar_x = None;
        if cx.editor.explorer.open {
            let layout = super::explorer::layout(cx.editor, editor_area);
            editor_area = layout.views;
            scrollbar_x = layout.scrollbar_x;
            if self.explorer.as_ref().is_some_and(|e| e.finished()) {
                self.explorer = None;
            }
            let explorer = self.explorer.get_or_insert_with(Default::default);
            explorer.render(layout.sidebar, surface, cx.editor);
            if explorer.finished() {
                self.explorer = None;
            }
        } else {
            cx.editor.explorer.focused = false;
        }

        // if the terminal size suddenly changed, we need to trigger a resize
        cx.editor.resize(editor_area);
        // The views beside the explorer on the right: their scrollbar at the screen's edge.
        let views_right = cx.editor.tree.area().right();
        for (view, _) in cx.editor.tree.views_mut() {
            view.scrollbar_x = scrollbar_x.filter(|_| view.area.right() == views_right);
        }

        if cx.editor.step_scroll_animations() {
            cx.editor.request_frame();
        }
        // Scrolls the terminal slides: the gutter and the text move, the pinned sticky lines
        // over the top of the view don't.
        if !cx.editor.scroll_hints.is_empty() {
            let loader = cx.editor.syn_loader.load();
            let mut hints = std::mem::take(&mut cx.editor.scroll_hints);
            for (view_id, hint) in &mut hints {
                let view = cx.editor.tree.get(*view_id);
                let doc = &cx.editor.documents[&view.doc];
                let inner = view.inner_area(doc);
                let gutter = view.gutter_offset(doc);
                let sticky = if config.sticky_scroll.enable {
                    crate::ui::sticky::sticky_lines(
                        doc,
                        view,
                        &loader,
                        config.sticky_scroll.max_lines,
                    )
                    .len() as u16
                } else {
                    0
                };
                let top = inner.y + sticky.min(inner.height);
                hint.area = Rect::new(
                    inner.x - gutter,
                    top,
                    inner.width + gutter,
                    inner.bottom() - top,
                );
            }
            hints.retain(|(_, hint)| hint.area.height > 1);
            cx.editor.scroll_hints = hints;
        }

        self.bufferline_buffers.clear();
        let mut active_tab = None;
        if use_bufferline {
            let row = top_area.with_height(1);
            for (columns, doc, active) in
                Self::render_bufferline(cx.editor, row, surface, config.bufferline_tabs)
            {
                if active && config.bufferline_tabs {
                    active_tab = Some(columns.clone());
                }
                self.bufferline_buffers.push((row.y, columns, doc));
            }
        }
        if bufferline_separator {
            // An underline along the whole bufferline row: a line that takes no row of its own.
            let line = helix_view::gutter::separator_style(&cx.editor.theme, "bufferline");
            let underline = helix_view::graphics::Style::default()
                .underline_style(helix_view::graphics::UnderlineStyle::Line)
                .underline_color(line.fg.unwrap_or(helix_view::graphics::Color::Reset));
            surface.set_style(area.with_height(1), underline);
            // The active tab opens into the view below it.
            if let Some(columns) = active_tab {
                surface.set_style(
                    Rect::new(columns.start, area.y, columns.end - columns.start, 1),
                    helix_view::graphics::Style::default()
                        .underline_style(helix_view::graphics::UnderlineStyle::Reset),
                );
            }
        }

        // The views' area, not the screen: no border between the last view and the explorer.
        let views_area = cx.editor.tree.area();
        for (view, is_focused) in cx.editor.tree.views() {
            let doc = cx.editor.document(view.doc).unwrap();
            self.render_view(cx.editor, doc, view, views_area, surface, is_focused);
        }
        super::diagnostic_card::render(cx.editor, surface);

        if config.auto_info {
            if let Some(mut info) = cx.editor.autoinfo.take() {
                info.render(area, surface, cx);
                cx.editor.autoinfo = Some(info)
            }
        }

        let key_width = 15u16; // for showing pending keys
        let mut status_msg_width = 0;

        // render status msg
        if let Some((status_msg, severity)) = &cx.editor.status_msg {
            status_msg_width = status_msg.width();
            use helix_view::editor::Severity;
            let style = if *severity == Severity::Error {
                cx.editor.theme.get("error")
            } else {
                cx.editor.theme.get("ui.text")
            };

            surface.set_string(
                area.x,
                area.y + area.height.saturating_sub(1),
                status_msg,
                style,
            );
        }

        if area.width.saturating_sub(status_msg_width as u16) > key_width {
            let mut disp = String::new();
            if let Some(count) = cx.editor.count {
                disp.push_str(&count.to_string())
            }
            // The key info card shows the pending keys in its title (`editor.fancy`).
            if !(config.fancy && cx.editor.autoinfo.is_some()) {
                for key in self.keymaps.pending() {
                    disp.push_str(&key.key_sequence_format());
                }
                for key in &self.pseudo_pending {
                    disp.push_str(&key.key_sequence_format());
                }
            }
            let style = cx.editor.theme.get("ui.text");
            let macro_width = if cx.editor.macro_recording.is_some() {
                3
            } else {
                0
            };

            let y_offset = if config.statusline.merge_with_commandline {
                // render macros and key sequences 1 line above
                1
            } else {
                0
            };

            let restricted = workspace_trust_indicator_visible(cx.editor);
            let trust_width = if restricted { 3 } else { 0 };

            surface.set_string(
                area.x
                    + area
                        .width
                        .saturating_sub(key_width + macro_width + trust_width),
                (area.y + area.height.saturating_sub(1)).saturating_sub(y_offset),
                disp.get(disp.len().saturating_sub(key_width as usize)..)
                    .unwrap_or(&disp),
                style,
            );
            if restricted {
                let style = style
                    .fg(helix_view::graphics::Color::Yellow)
                    .add_modifier(Modifier::BOLD);
                surface.set_string(
                    area.x
                        .saturating_add(area.width.saturating_sub(3 + macro_width)),
                    area.y + area.height.saturating_sub(1),
                    "[⚠]",
                    style,
                );
            }
            if let Some((reg, _)) = cx.editor.macro_recording {
                let disp = format!("[{}]", reg);
                let style = style
                    .fg(helix_view::graphics::Color::Yellow)
                    .add_modifier(Modifier::BOLD);
                surface.set_string(
                    area.x + area.width.saturating_sub(3),
                    // area.y + area.height.saturating_sub(1),
                    (area.y + area.height.saturating_sub(1)).saturating_sub(y_offset),
                    &disp,
                    style,
                );
            }
        }

        if let Some(completion) = self.completion.as_ref() {
            Self::render_ghost_text(completion, cx.editor, surface);
        }

        if let Some(completion) = self.completion.as_mut() {
            completion.render(area, surface, cx);
        }
    }

    fn cursor(&self, _area: Rect, editor: &Editor) -> (Option<Position>, CursorKind) {
        // The explorer has the keys: its cursor, none in the text.
        if editor.explorer.open && editor.explorer.focused {
            return match &self.explorer {
                Some(explorer) => explorer.cursor(editor),
                None => (None, CursorKind::Hidden),
            };
        }
        match editor.cursor() {
            // all block cursors are drawn manually, unless the terminal draws the primary one
            (pos, CursorKind::Block) if !editor.config().terminal_block_cursor => {
                if self.terminal_focused {
                    (pos, CursorKind::Hidden)
                } else {
                    // use terminal cursor when terminal loses focus
                    (pos, CursorKind::Underline)
                }
            }
            cursor => cursor,
        }
    }
}

fn canonicalize_key(key: &mut KeyEvent) {
    if let KeyEvent {
        code: KeyCode::Char(_),
        modifiers: _,
    } = key
    {
        key.modifiers.remove(KeyModifiers::SHIFT)
    }
}

/// A callback running `first`, then `second` if any.
fn chain_callbacks(
    first: crate::compositor::Callback,
    second: Option<crate::compositor::Callback>,
) -> crate::compositor::Callback {
    Box::new(move |compositor, cx| {
        first(compositor, cx);
        if let Some(second) = second {
            second(compositor, cx);
        }
    })
}

/// `label` cut to `room` columns, ending in `…` when cut.
fn truncate_label(label: &str, room: usize) -> String {
    use helix_core::unicode::width::{UnicodeWidthChar, UnicodeWidthStr};
    if label.width() <= room {
        return label.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in label.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > room {
            break;
        }
        out.push(c);
        used += w;
    }
    if room > 0 {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod test {
    use super::EditorView;
    use helix_core::{fold::fold_range_for_lines, Rope};

    #[test]
    fn viewport_doc_lines_accounts_for_folds() {
        let text = Rope::from((0..30).map(|i| format!("line {i}\n")).collect::<String>());
        let text = text.slice(..);
        let fold = |start, end| fold_range_for_lines(text, start, end).unwrap();
        let lines = |anchor_line, height, folds: &[_]| {
            EditorView::viewport_doc_lines(text, text.line_to_char(anchor_line), height, folds)
        };

        // no folds: one document line per row
        assert_eq!(lines(0, 5, &[]), 5);
        // lines 3..=10 are hidden behind the fold on line 2
        assert_eq!(lines(0, 5, &[fold(2, 10)]), 13);
        // the fold header is the last visible row
        assert_eq!(lines(0, 3, &[fold(2, 10)]), 11);
        // a fold below the viewport changes nothing
        assert_eq!(lines(0, 5, &[fold(8, 12)]), 5);
        // a fold above the viewport changes nothing
        assert_eq!(lines(15, 5, &[fold(2, 10)]), 5);
        // nested folds are hidden by the outer fold
        assert_eq!(lines(0, 5, &[fold(2, 10), fold(4, 6)]), 13);
        // multiple folds add up
        assert_eq!(lines(0, 5, &[fold(1, 4), fold(6, 9)]), 11);
    }
}
