use crate::{
    align_view,
    annotations::diagnostics::InlineDiagnostics,
    document::{DocumentColorSwatches, DocumentInlayHints},
    editor::{GutterConfig, GutterType},
    graphics::Rect,
    handlers::diagnostics::DiagnosticsHandler,
    Align, Document, DocumentId, Theme, ViewId,
};

use helix_core::{
    char_idx_at_visual_offset,
    doc_formatter::TextFormat,
    text_annotations::TextAnnotations,
    visual_offset_from_anchor, visual_offset_from_block, Position, RopeSlice, Selection,
    VisualOffsetError::{PosAfterMaxRow, PosBeforeAnchorRow},
};

use std::{collections::VecDeque, fmt};

const JUMP_LIST_CAPACITY: usize = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Jump {
    pub doc_id: DocumentId,
    selection: Selection,
    /// The history revision of the document `selection` belongs to.
    revision: usize,
}

impl Jump {
    /// Creates a jump to `selection` in the current text of `doc`, which must not have any
    /// changes that weren't committed to its history.
    pub fn new(doc: &Document, selection: Selection) -> Self {
        debug_assert!(doc.changes().is_empty(), "uncommitted changes");
        Self {
            doc_id: doc.id(),
            selection,
            revision: doc.current_revision(),
        }
    }

    /// The selection of the jump in the current text of `doc`.
    pub fn selection(&self, doc: &Document) -> Selection {
        doc.map_selection_from_revision(&self.selection, self.revision)
    }
}

#[derive(Debug, Clone)]
pub struct JumpList {
    jumps: VecDeque<Jump>,
    current: usize,
}

impl JumpList {
    pub fn new(initial: Jump) -> Self {
        let mut jumps = VecDeque::with_capacity(JUMP_LIST_CAPACITY);
        jumps.push_back(initial);
        Self { jumps, current: 0 }
    }

    fn push_impl(&mut self, jump: Jump) -> usize {
        let mut num_removed_from_front = 0;
        self.jumps.truncate(self.current);
        // don't push duplicates
        if self.jumps.back() != Some(&jump) {
            // If the jumplist is full, drop the oldest item.
            while self.jumps.len() >= JUMP_LIST_CAPACITY {
                self.jumps.pop_front();
                num_removed_from_front += 1;
            }

            self.jumps.push_back(jump);
            self.current = self.jumps.len();
        }
        num_removed_from_front
    }

    pub(crate) fn forward(&mut self, count: usize) -> Option<&Jump> {
        if self.current + count < self.jumps.len() {
            self.current += count;
            self.jumps.get(self.current)
        } else {
            None
        }
    }

    // Taking view and doc to prevent unnecessary cloning when jump is not required.
    pub(crate) fn backward(
        &mut self,
        view_id: ViewId,
        doc: &Document,
        count: usize,
    ) -> Option<&Jump> {
        if let Some(mut current) = self.current.checked_sub(count) {
            if self.current == self.jumps.len() {
                let jump = Jump::new(doc, doc.selection(view_id).clone());
                let num_removed = self.push_impl(jump);
                current = current.saturating_sub(num_removed);
            }
            self.current = current;

            // Avoid jumping to the current location.
            let jump = self.jumps.get(self.current)?;
            if doc.id() == jump.doc_id && doc.selection(view_id) == &jump.selection(doc) {
                self.current = self.current.checked_sub(1)?;
            }
            self.jumps.get(self.current)
        } else {
            None
        }
    }

    pub fn remove(&mut self, doc_id: &DocumentId) {
        // Keep `current` pointing at the same jump.
        let removed_before_current = self
            .jumps
            .iter()
            .take(self.current)
            .filter(|jump| jump.doc_id == *doc_id)
            .count();
        self.jumps.retain(|jump| jump.doc_id != *doc_id);
        self.current = self
            .current
            .saturating_sub(removed_before_current)
            .min(self.jumps.len());
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Jump> {
        self.jumps.iter()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Copy, Default)]
pub struct ViewPosition {
    pub anchor: usize,
    pub horizontal_offset: usize,
    pub vertical_offset: usize,
}

#[derive(Clone)]
pub struct View {
    pub id: ViewId,
    pub area: Rect,
    pub doc: DocumentId,
    pub jumps: JumpList,
    // documents accessed from this view from the oldest one to last viewed one
    pub docs_access_history: Vec<DocumentId>,
    /// the last modified files before the current one
    /// ordered from most frequent to least frequent
    // uses two docs because we want to be able to swap between the
    // two last modified docs which we need to manually keep track of
    pub last_modified_docs: [Option<DocumentId>; 2],
    /// used to store previous selections of tree-sitter objects
    /// (document_id, version)
    pub object_selections: Vec<((DocumentId, i32), Selection)>,
    /// all gutter-related configuration settings, used primarily for gutter rendering
    pub gutters: GutterConfig,
    /// Whether a breadcrumbs header (enclosing symbols of the cursor) takes up the first row.
    pub breadcrumbs: bool,
    /// Whether a scrollbar takes up the last column.
    pub scrollbar: bool,
    /// The screen column of the scrollbar when it isn't the view's last column: past the
    /// explorer beside the view, at the screen's edge. The text then keeps that column.
    pub scrollbar_x: Option<u16>,
    /// The last search and the document version it was made at. Its matches on screen are
    /// highlighted until the selection is collapsed or the document changes.
    pub search_highlight: Option<(helix_stdx::rope::Regex, i32)>,
    // HACKS: there should really only be a global diagnostics handler (the
    // non-focused views should just not have different handling for the cursor
    // line). For that we would need accces to editor everywhere (we want to use
    // the positioning code) so this can only happen by refactoring View and
    // Document into entity component like structure. That is a huge refactor
    // left to future work. For now we treat all views as focused and give them
    // each their own handler.
    pub diagnostics_handler: DiagnosticsHandler,
}

impl fmt::Debug for View {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("View")
            .field("id", &self.id)
            .field("area", &self.area)
            .field("doc", &self.doc)
            .finish()
    }
}

impl View {
    pub fn new(doc: DocumentId, gutters: GutterConfig) -> Self {
        Self {
            id: ViewId::default(),
            doc,
            area: Rect::default(), // will get calculated upon inserting into tree
            jumps: JumpList::new(Jump {
                doc_id: doc,
                selection: Selection::point(0),
                revision: 0,
            }), // TODO: use actual sel
            docs_access_history: Vec::new(),
            last_modified_docs: [None, None],
            object_selections: Vec::new(),
            gutters,
            breadcrumbs: false,
            scrollbar: false,
            scrollbar_x: None,
            search_highlight: None,
            diagnostics_handler: DiagnosticsHandler::new(),
        }
    }

    pub fn add_to_history(&mut self, id: DocumentId) {
        if let Some(pos) = self.docs_access_history.iter().position(|&doc| doc == id) {
            self.docs_access_history.remove(pos);
        }
        self.docs_access_history.push(id);
    }

    /// The range of lines in the document that the view sees
    pub fn line_range(&self, doc: &Document) -> std::ops::Range<usize> {
        let text = doc.text();
        let text_line_count = text.len_lines();
        let first_line = text.char_to_line(doc.view_offset(self.id).anchor.min(text.len_chars()));
        let last_line = first_line
            .saturating_add(self.inner_height())
            .min(text_line_count);

        first_line..last_line
    }

    pub fn inner_area(&self, doc: &Document) -> Rect {
        self.text_area().clip_left(self.gutter_offset(doc))
    }

    pub fn inner_height(&self) -> usize {
        self.text_area().height.into()
    }

    /// Number of rows taken up by the header above the text.
    pub fn header_height(&self) -> u16 {
        // Don't take the only row away from tiny views.
        if self.breadcrumbs && self.area.height > 2 {
            1
        } else {
            0
        }
    }

    /// The area containing the gutters and the text: everything but the header, scrollbar and
    /// statusline.
    pub fn text_area(&self) -> Rect {
        let area = self.area.clip_top(self.header_height()).clip_bottom(1); // -1 for statusline
        if self.scrollbar_x.is_some() {
            return area;
        }
        area.clip_right(self.scrollbar_area().map_or(0, |bar| bar.width))
    }

    pub fn inner_width(&self, doc: &Document) -> u16 {
        self.inner_area(doc).width
    }

    /// The column to the right of the text taken up by the scrollbar, if enabled.
    pub fn scrollbar_area(&self) -> Option<Rect> {
        // Don't take a column away from tiny views.
        if !self.scrollbar || self.area.width < 10 {
            return None;
        }
        let area = self.area.clip_top(self.header_height()).clip_bottom(1);
        match self.scrollbar_x {
            Some(x) => Some(Rect::new(x, area.y, 1, area.height)),
            None => Some(area.clip_left(area.width - 1)),
        }
    }

    /// The document lines hidden by this view's folds, as sorted, disjoint inclusive ranges.
    /// The lines after a fold's first line up to the line it ends on take no rows: what
    /// follows the fold continues on the row of its first line.
    fn folded_lines(&self, doc: &Document) -> Vec<std::ops::RangeInclusive<usize>> {
        let text = doc.text();
        let len_chars = text.len_chars();
        let mut hidden: Vec<std::ops::RangeInclusive<usize>> = Vec::new();
        for fold in doc.folds(self.id) {
            let first = text.char_to_line(fold.start.min(len_chars)) + 1;
            let last = text.char_to_line(fold.end.min(len_chars));
            if first > last {
                continue;
            }
            match hidden.last_mut() {
                // Nested in or overlapping the previous fold.
                Some(prev) if first <= *prev.end() + 1 => {
                    *prev = *prev.start()..=last.max(*prev.end());
                }
                _ => hidden.push(first..=last),
            }
        }
        hidden
    }

    /// The row of document `line` when the folded lines take no rows. A hidden line is on the
    /// row of its fold's first line.
    fn visible_line(hidden: &[std::ops::RangeInclusive<usize>], line: usize) -> usize {
        let mut row = line;
        for range in hidden {
            if *range.start() > line {
                break;
            }
            let end = (*range.end()).min(line);
            row -= end + 1 - range.start();
            if range.contains(&line) {
                // Hidden: counted up to and including `line`, so it is on the row above.
                return row;
            }
        }
        row
    }

    /// The document line on row `row` when the folded lines take no rows.
    fn doc_line_of_row(hidden: &[std::ops::RangeInclusive<usize>], row: usize) -> usize {
        let mut line = row;
        for range in hidden {
            if *range.start() > line {
                break;
            }
            line += range.end() + 1 - range.start();
        }
        line
    }

    /// Number of rows the document takes (its lines minus the folded ones, not counting the
    /// empty line after a final line ending), the row at the top of the view, and the folded
    /// lines.
    fn scroll_lines(&self, doc: &Document) -> (usize, usize, Vec<std::ops::RangeInclusive<usize>>) {
        let text = doc.text();
        let mut len = text.len_lines();
        if len > 1 && text.line(len - 1).len_chars() == 0 {
            len -= 1;
        }
        let hidden = self.folded_lines(doc);
        let anchor = doc.view_offset(self.id).anchor.min(text.len_chars());
        let top = Self::visible_line(&hidden, text.char_to_line(anchor));
        let rows = Self::visible_line(&hidden, len.saturating_sub(1)) + 1;
        (rows, top, hidden)
    }

    /// The rows of the scrollbar covered by its thumb, relative to the top of the scrollbar, or
    /// `None` if the whole document is visible.
    pub fn scrollbar_thumb(&self, doc: &Document) -> Option<std::ops::Range<u16>> {
        let height = self.scrollbar_area()?.height as usize;
        let (len, top, _) = self.scroll_lines(doc);
        if height == 0 || (len <= height && top == 0) {
            return None;
        }
        // Scrolling past the end makes the document effectively longer.
        let len = len.max(top + height);
        let thumb = height.pow(2).div_ceil(len).clamp(1, height);
        let start = ((height - thumb) * top / (len - height).max(1)).min(height - thumb);
        Some(start as u16..(start + thumb) as u16)
    }

    /// The scrollbar row (relative to its top) that marks document `line`, for diagnostic
    /// markers. Documents shorter than the scrollbar map one line to one row.
    pub fn scrollbar_row_of_line(&self, doc: &Document, line: usize) -> Option<u16> {
        let height = self.scrollbar_area()?.height as usize;
        if height == 0 {
            return None;
        }
        let (len, _, hidden) = self.scroll_lines(doc);
        let row = Self::visible_line(&hidden, line) * height / len.max(height);
        Some(row.min(height - 1) as u16)
    }

    /// The line to scroll to so that the scrollbar thumb is centered on `row` (relative to the
    /// top of the scrollbar), keeping the last line at the bottom of the view.
    pub fn scrollbar_line_at(&self, doc: &Document, row: u16) -> usize {
        let Some(bar) = self.scrollbar_area() else {
            return 0;
        };
        let height = bar.height as usize;
        let (len, _, hidden) = self.scroll_lines(doc);
        let max_top = len.saturating_sub(height);
        let thumb = height.pow(2).div_ceil(len.max(height)).clamp(1, height);
        if height <= thumb {
            return 0;
        }
        let row = (row as usize).saturating_sub(thumb / 2).min(height - thumb);
        let top = (row * max_top).div_ceil(height - thumb).min(max_top);
        Self::doc_line_of_row(&hidden, top)
    }

    pub fn gutters(&self) -> &[GutterType] {
        &self.gutters.layout
    }

    pub fn gutter_offset(&self, doc: &Document) -> u16 {
        let total_width = self
            .gutters
            .layout
            .iter()
            .map(|gutter| gutter.width(self, doc) as u16)
            .sum();
        if total_width < self.area.width {
            total_width
        } else {
            0
        }
    }

    //
    pub fn offset_coords_to_in_view(
        &self,
        doc: &Document,
        scrolloff: usize,
    ) -> Option<ViewPosition> {
        self.offset_coords_to_in_view_center::<false>(doc, scrolloff)
    }

    pub fn offset_coords_to_in_view_center<const CENTERING: bool>(
        &self,
        doc: &Document,
        scrolloff: usize,
    ) -> Option<ViewPosition> {
        let view_offset = doc.get_view_offset(self.id)?;
        let doc_text = doc.text().slice(..);
        let viewport = self.inner_area(doc);
        let vertical_viewport_end = view_offset.vertical_offset + viewport.height as usize;
        let text_fmt = doc.text_format(viewport.width, None);
        let annotations = self.text_annotations(doc, None);

        let (scrolloff_top, scrolloff_bottom) = if CENTERING {
            (0, 0)
        } else {
            (
                // - 1 from the top so we have at least one gap in the middle.
                scrolloff.min(viewport.height.saturating_sub(1) as usize / 2),
                scrolloff.min(viewport.height as usize / 2),
            )
        };
        let (scrolloff_left, scrolloff_right) = if CENTERING {
            (0, 0)
        } else {
            (
                // - 1 from the left so we have at least one gap in the middle.
                scrolloff.min(viewport.width.saturating_sub(1) as usize / 2),
                scrolloff.min(viewport.width as usize / 2),
            )
        };

        let cursor = doc.selection(self.id).primary().cursor(doc_text);
        let mut offset = view_offset;
        let off = visual_offset_from_anchor(
            doc_text,
            offset.anchor,
            cursor,
            &text_fmt,
            &annotations,
            vertical_viewport_end,
        );

        let (new_anchor, at_top) = match off {
            Ok((visual_pos, _)) if visual_pos.row < scrolloff_top + offset.vertical_offset => {
                if CENTERING {
                    // cursor out of view
                    return None;
                }
                (true, true)
            }
            Ok((visual_pos, _)) if visual_pos.row + scrolloff_bottom >= vertical_viewport_end => {
                (true, false)
            }
            Ok((_, _)) => (false, false),
            Err(_) if CENTERING => return None,
            Err(PosBeforeAnchorRow) => (true, true),
            Err(PosAfterMaxRow) => (true, false),
        };

        if new_anchor {
            let v_off = if at_top {
                scrolloff_top as isize
            } else {
                viewport.height as isize - scrolloff_bottom as isize - 1
            };
            (offset.anchor, offset.vertical_offset) =
                char_idx_at_visual_offset(doc_text, cursor, -v_off, 0, &text_fmt, &annotations);
        }

        if text_fmt.soft_wrap {
            offset.horizontal_offset = 0;
        } else {
            // determine the current visual column of the text
            let col = off
                .unwrap_or_else(|_| {
                    visual_offset_from_block(
                        doc_text,
                        offset.anchor,
                        cursor,
                        &text_fmt,
                        &annotations,
                    )
                })
                .0
                .col;

            let last_col = offset.horizontal_offset + viewport.width.saturating_sub(1) as usize;
            if col > last_col.saturating_sub(scrolloff_right) {
                // scroll right
                offset.horizontal_offset += col - (last_col.saturating_sub(scrolloff_right))
            } else if col < offset.horizontal_offset + scrolloff_left {
                // scroll left
                offset.horizontal_offset = col.saturating_sub(scrolloff_left)
            };
        }

        // if we are not centering return None if view position is unchanged
        if !CENTERING && offset == view_offset {
            return None;
        }

        Some(offset)
    }

    pub fn ensure_cursor_in_view(&self, doc: &mut Document, scrolloff: usize) {
        if let Some(offset) = self.offset_coords_to_in_view_center::<false>(doc, scrolloff) {
            doc.set_view_offset(self.id, offset);
        }
    }

    pub fn ensure_cursor_in_view_center(&self, doc: &mut Document, scrolloff: usize) {
        if let Some(offset) = self.offset_coords_to_in_view_center::<true>(doc, scrolloff) {
            doc.set_view_offset(self.id, offset);
        } else {
            align_view(doc, self, Align::Center);
        }
    }

    pub fn is_cursor_in_view(&mut self, doc: &Document, scrolloff: usize) -> bool {
        self.offset_coords_to_in_view(doc, scrolloff).is_none()
    }

    /// Estimates the last visible document line on screen.
    /// This estimate is an upper bound obtained by calculating the first
    /// visible line and adding the viewport height.
    /// The actual last visible line may be smaller if softwrapping occurs
    /// or virtual text lines are visible
    #[inline]
    pub fn estimate_last_doc_line(&self, doc: &Document) -> usize {
        let doc_text = doc.text().slice(..);
        let line = doc_text.char_to_line(doc.view_offset(self.id).anchor.min(doc_text.len_chars()));
        // Saturating subs to make it inclusive zero indexing.
        (line + self.inner_height())
            .min(doc_text.len_lines())
            .saturating_sub(1)
    }

    /// Calculates the last non-empty visual line on screen
    #[inline]
    pub fn last_visual_line(&self, doc: &Document) -> usize {
        let doc_text = doc.text().slice(..);
        let viewport = self.inner_area(doc);
        let text_fmt = doc.text_format(viewport.width, None);
        let annotations = self.text_annotations(doc, None);
        let view_offset = doc.view_offset(self.id);

        // last visual line in view is trivial to compute
        let visual_height = doc.view_offset(self.id).vertical_offset + viewport.height as usize;

        // fast path when the EOF is not visible on the screen,
        if self.estimate_last_doc_line(doc) < doc_text.len_lines() - 1 {
            return visual_height.saturating_sub(1);
        }

        // translate to document line
        let pos = visual_offset_from_anchor(
            doc_text,
            view_offset.anchor,
            usize::MAX,
            &text_fmt,
            &annotations,
            visual_height,
        );

        match pos {
            Ok((Position { row, .. }, _)) => row.saturating_sub(view_offset.vertical_offset),
            Err(PosAfterMaxRow) => visual_height.saturating_sub(1),
            Err(PosBeforeAnchorRow) => 0,
        }
    }

    /// Translates a document position to an absolute position in the terminal.
    /// Returns a (line, col) position if the position is visible on screen.
    // TODO: Could return width as well for the character width at cursor.
    pub fn screen_coords_at_pos(
        &self,
        doc: &Document,
        text: RopeSlice,
        pos: usize,
    ) -> Option<Position> {
        let view_offset = doc.view_offset(self.id);

        let viewport = self.inner_area(doc);
        let text_fmt = doc.text_format(viewport.width, None);
        let annotations = self.text_annotations(doc, None);

        let mut pos = visual_offset_from_anchor(
            text,
            view_offset.anchor,
            pos,
            &text_fmt,
            &annotations,
            viewport.height as usize,
        )
        .ok()?
        .0;
        if pos.row < view_offset.vertical_offset {
            return None;
        }
        pos.row -= view_offset.vertical_offset;
        if pos.row >= viewport.height as usize {
            return None;
        }
        pos.col = pos.col.saturating_sub(view_offset.horizontal_offset);

        Some(pos)
    }

    /// How notebook outputs are laid out in this view.
    pub fn notebook_layout(
        &self,
        doc: &Document,
        config: &crate::editor::NotebookConfig,
    ) -> crate::notebook::LayoutOptions {
        let images = crate::images::enabled(config.images).then(|| {
            crate::notebook::output::ImageLayout {
                cell_size: crate::images::cell_size(),
                // Outputs are drawn after a 2 column bar.
                max_cols: self.inner_width(doc).saturating_sub(2).max(1),
                max_rows: config.max_image_rows.max(1),
            }
        });
        let latex = images.filter(|_| config.latex).map(|layout| {
            crate::notebook::latex::LatexStyle::new(layout.cell_size, config.latex_scale.0)
        });
        crate::notebook::LayoutOptions {
            max_lines: config.max_output_lines,
            images,
            latex,
            latex_generation: latex.map_or(0, |_| crate::notebook::latex::generation()),
        }
    }

    /// Get the text annotations to display in the current view for the given document and theme.
    pub fn text_annotations<'a>(
        &self,
        doc: &'a Document,
        theme: Option<&Theme>,
    ) -> TextAnnotations<'a> {
        let mut text_annotations = TextAnnotations::default();
        text_annotations.add_folds(doc.folds(self.id));

        if let Some(labels) = doc.jump_labels.get(&self.id) {
            let style = theme.and_then(|t| t.find_highlight("ui.virtual.jump-label"));
            text_annotations.add_overlay(labels, style);
        }

        if let Some(DocumentInlayHints {
            id: _,
            type_inlay_hints,
            parameter_inlay_hints,
            other_inlay_hints,
            padding_before_inlay_hints,
            padding_after_inlay_hints,
        }) = doc.inlay_hints.get(&self.id)
        {
            let type_style = theme.and_then(|t| t.find_highlight("ui.virtual.inlay-hint.type"));
            let parameter_style =
                theme.and_then(|t| t.find_highlight("ui.virtual.inlay-hint.parameter"));
            let other_style = theme.and_then(|t| t.find_highlight("ui.virtual.inlay-hint"));

            // Overlapping annotations are ignored apart from the first so the order here is not random:
            // types -> parameters -> others should hopefully be the "correct" order for most use cases,
            // with the padding coming before and after as expected.
            text_annotations
                .add_inline_annotations(padding_before_inlay_hints, None)
                .add_inline_annotations(type_inlay_hints, type_style)
                .add_inline_annotations(parameter_inlay_hints, parameter_style)
                .add_inline_annotations(other_inlay_hints, other_style)
                .add_inline_annotations(padding_after_inlay_hints, None);
        };
        let config = doc.config.load();

        if config.lsp.display_color_swatches {
            if let Some(DocumentColorSwatches {
                color_swatches,
                colors,
                color_swatches_padding,
            }) = &doc.color_swatches
            {
                for (color_swatch, color) in color_swatches.iter().zip(colors) {
                    text_annotations
                        .add_inline_annotations(std::slice::from_ref(color_swatch), Some(*color));
                }

                text_annotations.add_inline_annotations(color_swatches_padding, None);
            }
        }

        // The inline diff's removed lines: below the line before their hunk, above a lens row
        // of the hunk's first line.
        if config.inline_diff {
            let hunks = crate::annotations::diff::inline_hunks(doc);
            if !hunks.is_empty() {
                text_annotations.add_line_annotation(Box::new(
                    crate::annotations::diff::InlineDiffAnnotations::new(
                        &hunks,
                        doc.text().slice(..),
                    ),
                ));
            }
        }

        // Before the notebook's outputs: the lens row goes right above its line, below the
        // outputs of the cell before.
        if config.code_lens.enable && !doc.code_lenses.is_empty() {
            text_annotations.add_line_annotation(Box::new(
                crate::code_lens::CodeLensAnnotations::new(&doc.code_lenses, doc.text().slice(..)),
            ));
        }

        if let Some(notebook) = &doc.notebook {
            let placements = notebook.placements(
                doc.text().slice(..),
                self.notebook_layout(doc, &config.notebook),
            );
            if !placements.is_empty() {
                text_annotations.add_line_annotation(Box::new(
                    crate::notebook::output::OutputAnnotations::new(placements),
                ));
            }
        }

        let width = self.inner_width(doc);
        // With `fancy`, the cursor's line has a card instead of rows.
        let enable_cursor_line = self
            .diagnostics_handler
            .show_cursorline_diagnostics(doc, self.id)
            && !config.fancy;
        let config = config.inline_diagnostics.prepare(width, enable_cursor_line);
        if !config.disabled() {
            let cursor = doc
                .selection(self.id)
                .primary()
                .cursor(doc.text().slice(..));
            text_annotations.add_line_annotation(InlineDiagnostics::new(
                doc,
                cursor,
                width,
                doc.view_offset(self.id).horizontal_offset,
                config,
            ));
        }

        text_annotations
    }

    pub fn text_pos_at_screen_coords(
        &self,
        doc: &Document,
        row: u16,
        column: u16,
        fmt: TextFormat,
        annotations: &TextAnnotations,
        ignore_virtual_text: bool,
    ) -> Option<usize> {
        let inner = self.inner_area(doc);
        // 1 for status
        if row < inner.top() || row >= inner.bottom() {
            return None;
        }

        if column < inner.left() || column > inner.right() {
            return None;
        }

        self.text_pos_at_visual_coords(
            doc,
            row - inner.y,
            column - inner.x,
            fmt,
            annotations,
            ignore_virtual_text,
        )
    }

    pub fn text_pos_at_visual_coords(
        &self,
        doc: &Document,
        row: u16,
        column: u16,
        text_fmt: TextFormat,
        annotations: &TextAnnotations,
        ignore_virtual_text: bool,
    ) -> Option<usize> {
        let text = doc.text().slice(..);
        let view_offset = doc.view_offset(self.id);

        let text_row = row as usize + view_offset.vertical_offset;
        let text_col = column as usize + view_offset.horizontal_offset;

        let (char_idx, virt_lines) = char_idx_at_visual_offset(
            text,
            view_offset.anchor,
            text_row as isize,
            text_col,
            &text_fmt,
            annotations,
        );

        // if the cursor is on a line with only virtual text return None
        if virt_lines != 0 && ignore_virtual_text {
            return None;
        }
        Some(char_idx)
    }

    /// Translates a screen position to position in the text document.
    /// Returns a usize typed position in bounds of the text if found in this view, None if out of view.
    pub fn pos_at_screen_coords(
        &self,
        doc: &Document,
        row: u16,
        column: u16,
        ignore_virtual_text: bool,
    ) -> Option<usize> {
        self.text_pos_at_screen_coords(
            doc,
            row,
            column,
            doc.text_format(self.inner_width(doc), None),
            &self.text_annotations(doc, None),
            ignore_virtual_text,
        )
    }

    pub fn pos_at_visual_coords(
        &self,
        doc: &Document,
        row: u16,
        column: u16,
        ignore_virtual_text: bool,
    ) -> Option<usize> {
        self.text_pos_at_visual_coords(
            doc,
            row,
            column,
            doc.text_format(self.inner_width(doc), None),
            &self.text_annotations(doc, None),
            ignore_virtual_text,
        )
    }

    /// Translates screen coordinates into coordinates on the gutter of the view.
    /// Returns a tuple of usize typed line and column numbers starting with 0.
    /// Returns None if coordinates are not on the gutter.
    pub fn gutter_coords_at_screen_coords(&self, row: u16, column: u16) -> Option<Position> {
        let area = self.text_area();
        if row < area.top() || row >= area.bottom() {
            return None;
        }

        if column < area.left() || column > area.right() {
            return None;
        }

        Some(Position::new(
            (row - area.top()) as usize,
            (column - area.left()) as usize,
        ))
    }

    pub fn remove_document(&mut self, doc_id: &DocumentId) {
        self.jumps.remove(doc_id);
        self.docs_access_history.retain(|doc| doc != doc_id);
    }

    // pub fn traverse<F>(&self, text: RopeSlice, start: usize, end: usize, fun: F)
    // where
    //     F: Fn(usize, usize),
    // {
    //     let start = self.screen_coords_at_pos(text, start);
    //     let end = self.screen_coords_at_pos(text, end);

    //     match (start, end) {
    //         // fully on screen
    //         (Some(start), Some(end)) => {
    //             // we want to calculate ends of lines for each char..
    //         }
    //         // from start to end of screen
    //         (Some(start), None) => {}
    //         // from start of screen to end
    //         (None, Some(end)) => {}
    //         // not on screen
    //         (None, None) => return,
    //     }
    // }

    /// Adds the current selection of `doc` to the jumplist. Pending changes are committed to
    /// the document's history first since a jump refers to a history revision.
    pub fn push_jump(&mut self, doc: &mut Document) {
        doc.append_changes_to_history(self);
        let jump = Jump::new(doc, doc.selection(self.id).clone());
        self.jumps.push_impl(jump);
    }

    /// Like [`View::push_jump`] but for a selection other than the current one.
    pub fn push_jump_to(&mut self, doc: &mut Document, selection: Selection) {
        doc.append_changes_to_history(self);
        self.jumps.push_impl(Jump::new(doc, selection));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use arc_swap::ArcSwap;
    use helix_core::{syntax, Rope, Transaction};

    // 1 diagnostic + 1 spacer + 3 linenr (< 1000 lines) + 1 spacer + 1 diff
    const DEFAULT_GUTTER_OFFSET: u16 = 7;

    // 1 diagnostics + 1 spacer + 1 gutter
    const DEFAULT_GUTTER_OFFSET_ONLY_DIAGNOSTICS: u16 = 3;

    use crate::document::Document;
    use crate::editor::{Config, GutterConfig, GutterLineNumbersConfig, GutterType};

    #[test]
    fn test_text_pos_at_screen_coords() {
        let mut view = View::new(DocumentId::default(), GutterConfig::default());
        view.area = Rect::new(40, 40, 40, 40);
        let rope = Rope::from_str("abc\n\tdef");
        let mut doc = Document::from(
            rope,
            None,
            Arc::new(ArcSwap::new(Arc::new(Config::default()))),
            Arc::new(ArcSwap::from_pointee(syntax::Loader::default())),
        );
        doc.ensure_view_init(view.id);

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                2,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            None
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                41,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            None
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                0,
                2,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            None
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                0,
                49,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            None
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                0,
                41,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            None
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                81,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            None
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                78,
                41,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            None
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                40 + DEFAULT_GUTTER_OFFSET + 3,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(3)
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                80,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(3)
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                41,
                40 + DEFAULT_GUTTER_OFFSET + 1,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(4)
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                41,
                40 + DEFAULT_GUTTER_OFFSET + 4,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(5)
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                41,
                40 + DEFAULT_GUTTER_OFFSET + 7,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(8)
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                41,
                80,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(8)
        );
    }

    #[test]
    fn test_text_pos_at_screen_coords_without_line_numbers_gutter() {
        let mut view = View::new(
            DocumentId::default(),
            GutterConfig {
                layout: vec![GutterType::Diagnostics],
                line_numbers: GutterLineNumbersConfig::default(),
                ..Default::default()
            },
        );
        view.area = Rect::new(40, 40, 40, 40);
        let rope = Rope::from_str("abc\n\tdef");
        let mut doc = Document::from(
            rope,
            None,
            Arc::new(ArcSwap::new(Arc::new(Config::default()))),
            Arc::new(ArcSwap::from_pointee(syntax::Loader::default())),
        );
        doc.ensure_view_init(view.id);
        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                41,
                40 + DEFAULT_GUTTER_OFFSET_ONLY_DIAGNOSTICS + 1,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(4)
        );
    }

    #[test]
    fn test_text_pos_at_screen_coords_without_any_gutters() {
        let mut view = View::new(
            DocumentId::default(),
            GutterConfig {
                layout: vec![],
                line_numbers: GutterLineNumbersConfig::default(),
                ..Default::default()
            },
        );
        view.area = Rect::new(40, 40, 40, 40);
        let rope = Rope::from_str("abc\n\tdef");
        let mut doc = Document::from(
            rope,
            None,
            Arc::new(ArcSwap::new(Arc::new(Config::default()))),
            Arc::new(ArcSwap::from_pointee(syntax::Loader::default())),
        );
        doc.ensure_view_init(view.id);
        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                41,
                40 + 1,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(4)
        );
    }

    #[test]
    fn test_text_pos_at_screen_coords_cjk() {
        let mut view = View::new(DocumentId::default(), GutterConfig::default());
        view.area = Rect::new(40, 40, 40, 40);
        let rope = Rope::from_str("Hi! こんにちは皆さん");
        let mut doc = Document::from(
            rope,
            None,
            Arc::new(ArcSwap::new(Arc::new(Config::default()))),
            Arc::new(ArcSwap::from_pointee(syntax::Loader::default())),
        );
        doc.ensure_view_init(view.id);

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                40 + DEFAULT_GUTTER_OFFSET,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(0)
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                40 + DEFAULT_GUTTER_OFFSET + 4,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(4)
        );
        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                40 + DEFAULT_GUTTER_OFFSET + 5,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(4)
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                40 + DEFAULT_GUTTER_OFFSET + 6,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(5)
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                40 + DEFAULT_GUTTER_OFFSET + 7,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(5)
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                40 + DEFAULT_GUTTER_OFFSET + 8,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(6)
        );
    }

    #[test]
    fn test_text_pos_at_screen_coords_graphemes() {
        let mut view = View::new(DocumentId::default(), GutterConfig::default());
        view.area = Rect::new(40, 40, 40, 40);
        let rope = Rope::from_str("Hèl̀l̀ò world!");
        let mut doc = Document::from(
            rope,
            None,
            Arc::new(ArcSwap::new(Arc::new(Config::default()))),
            Arc::new(ArcSwap::from_pointee(syntax::Loader::default())),
        );
        doc.ensure_view_init(view.id);

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                40 + DEFAULT_GUTTER_OFFSET,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(0)
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                40 + DEFAULT_GUTTER_OFFSET + 1,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(1)
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                40 + DEFAULT_GUTTER_OFFSET + 2,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(3)
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                40 + DEFAULT_GUTTER_OFFSET + 3,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(5)
        );

        assert_eq!(
            view.text_pos_at_screen_coords(
                &doc,
                40,
                40 + DEFAULT_GUTTER_OFFSET + 4,
                TextFormat::default(),
                &TextAnnotations::default(),
                true
            ),
            Some(7)
        );
    }

    fn jump(doc_id: DocumentId, pos: usize) -> Jump {
        Jump {
            doc_id,
            selection: Selection::point(pos),
            revision: 0,
        }
    }

    #[test]
    fn jumplist_remove_adjusts_current() {
        let doc_a = DocumentId::new(1);
        let doc_b = DocumentId::new(2);

        let entries = |jumps: &JumpList| -> Vec<DocumentId> {
            jumps.iter().map(|jump| jump.doc_id).collect()
        };
        let make = |current: usize| -> JumpList {
            let mut jumps = JumpList::new(jump(doc_a, 0));
            jumps.jumps = [
                jump(doc_a, 0),
                jump(doc_b, 1),
                jump(doc_a, 2),
                jump(doc_b, 3),
                jump(doc_a, 4),
            ]
            .into_iter()
            .collect();
            jumps.current = current;
            jumps
        };

        let mut jumps = make(3);
        jumps.remove(&doc_a);
        assert_eq!(entries(&jumps), vec![doc_b, doc_b]);
        assert_eq!(jumps.current, 1);
        assert_eq!(jumps.iter().nth(jumps.current), Some(&jump(doc_b, 3)));

        let mut jumps = make(5);
        jumps.remove(&doc_a);
        assert_eq!(jumps.current, 2);

        let mut jumps = make(3);
        jumps.remove(&doc_a);
        jumps.remove(&doc_b);
        assert_eq!(jumps.current, 0);

        let mut jumps = make(0);
        jumps.remove(&doc_a);
        assert_eq!(jumps.current, 0);
        assert_eq!(entries(&jumps), vec![doc_b, doc_b]);
    }

    #[test]
    fn jumps_follow_document_changes() {
        let config = Arc::new(ArcSwap::new(Arc::new(Config::default())));
        let loader = Arc::new(ArcSwap::from_pointee(syntax::Loader::default()));
        let mut doc = Document::from(Rope::from_str("ab"), None, config, loader);
        let mut view1 = View::new(doc.id(), GutterConfig::default());
        let mut view2 = View::new(doc.id(), GutterConfig::default());
        doc.ensure_view_init(view1.id);
        doc.ensure_view_init(view2.id);

        view1.push_jump_to(&mut doc, Selection::point(2));
        let jump_pos = |view: &View, doc: &Document| {
            view.jumps
                .iter()
                .next_back()
                .unwrap()
                .selection(doc)
                .primary()
                .head
        };

        // Edits through another view.
        let insert = |doc: &Document, text: &str| {
            Transaction::change(doc.text(), std::iter::once((0, 0, Some(text.into()))))
        };
        doc.apply(&insert(&doc, "XXXX"), view2.id);
        doc.append_changes_to_history(&mut view2);
        assert_eq!(jump_pos(&view1, &doc), 6);

        // Changes that are not committed yet.
        doc.apply(&insert(&doc, "YY"), view2.id);
        assert_eq!(jump_pos(&view1, &doc), 8);

        // Undo.
        doc.append_changes_to_history(&mut view2);
        doc.undo(&mut view2);
        assert_eq!(jump_pos(&view1, &doc), 6);
    }

    fn test_doc(text: &str) -> Document {
        Document::from(
            Rope::from_str(text),
            None,
            Arc::new(ArcSwap::new(Arc::new(Config::default()))),
            Arc::new(ArcSwap::from_pointee(syntax::Loader::default())),
        )
    }

    #[test]
    fn scrollbar_row_of_line() {
        let mut view = View::new(DocumentId::default(), GutterConfig::default());
        view.scrollbar = true;
        // scrollbar height 10 (minus the statusline)
        view.area = Rect::new(0, 0, 40, 11);

        let mut doc = test_doc(&"x\n".repeat(100));
        doc.ensure_view_init(view.id);
        assert_eq!(view.scrollbar_row_of_line(&doc, 0), Some(0));
        assert_eq!(view.scrollbar_row_of_line(&doc, 50), Some(5));
        assert_eq!(view.scrollbar_row_of_line(&doc, 99), Some(9));
        assert_eq!(view.scrollbar_row_of_line(&doc, 500), Some(9));

        // Shorter than the scrollbar: one line per row.
        let mut doc = test_doc("a\nb\nc\n");
        doc.ensure_view_init(view.id);
        assert_eq!(view.scrollbar_row_of_line(&doc, 2), Some(2));

        view.scrollbar = false;
        assert_eq!(view.scrollbar_row_of_line(&doc, 2), None);
    }

    #[test]
    fn scrollbar_skips_folded_lines() {
        use helix_core::fold::fold_range_for_lines;

        let mut view = View::new(DocumentId::default(), GutterConfig::default());
        view.scrollbar = true;
        // scrollbar height 10 (minus the statusline)
        view.area = Rect::new(0, 0, 40, 11);
        let mut doc = test_doc(&"x\n".repeat(100));
        doc.ensure_view_init(view.id);

        // Lines 11..=60 are hidden behind line 10: 50 rows for 100 lines.
        let fold = fold_range_for_lines(doc.text().slice(..), 10, 60).unwrap();
        doc.add_folds(view.id, [fold]);
        let hidden = view.folded_lines(&doc);
        assert_eq!(vec![11..=60], hidden);
        assert_eq!(10, View::visible_line(&hidden, 10));
        assert_eq!(10, View::visible_line(&hidden, 35));
        assert_eq!(11, View::visible_line(&hidden, 61));
        assert_eq!(61, View::doc_line_of_row(&hidden, 11));
        assert_eq!(9, View::doc_line_of_row(&hidden, 9));

        assert_eq!(50, view.scroll_lines(&doc).0);
        // A marker after the fold is half way, not 3/4 of the way, down.
        assert_eq!(Some(5), view.scrollbar_row_of_line(&doc, 75));
        // Dragging the thumb to the bottom shows the last lines.
        assert_eq!(90, view.scrollbar_line_at(&doc, 9));
    }
}
