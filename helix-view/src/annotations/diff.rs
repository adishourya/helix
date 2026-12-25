//! The inline diff (`editor.inline-diff`): a hunk's removed lines on rows reserved above it,
//! taken from the diff base; its added lines get a background (drawn by helix-term).

use std::ops::Range;

use helix_core::doc_formatter::FormattedGrapheme;
use helix_core::text_annotations::LineAnnotation;
use helix_core::{Position, RopeSlice};

use crate::Document;

/// A hunk as the inline diff shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineHunk {
    /// The document line the removed lines go below: the line before the hunk, or for a hunk
    /// at the top of the file the hunk's last line (the first line when nothing was added).
    pub below: usize,
    /// The removed lines, in the diff base.
    pub removed: Range<usize>,
    /// The added (or changed) lines, in the document.
    pub added: Range<usize>,
}

/// The hunks of `doc` against its diff base, in order.
pub fn inline_hunks(doc: &Document) -> Vec<InlineHunk> {
    let Some(handle) = doc.diff_handle() else {
        return Vec::new();
    };
    let diff = handle.load();
    let lines = doc.text().len_lines();
    (0..diff.len())
        .map(|i| diff.nth_hunk(i))
        .map(|hunk| {
            let added = hunk.after.start as usize..hunk.after.end as usize;
            InlineHunk {
                below: below(&added).min(lines.saturating_sub(1)),
                removed: hunk.before.start as usize..hunk.before.end as usize,
                added,
            }
        })
        .collect()
}

fn below(added: &Range<usize>) -> usize {
    if added.start > 0 {
        added.start - 1
    } else {
        added.end.max(1) - 1
    }
}

/// Reserves the rows of the removed lines: after the line each hunk's go below.
pub struct InlineDiffAnnotations {
    /// The last character of the line (its line break) and the number of rows after it.
    anchors: Vec<(usize, usize)>,
    next: usize,
    pending: usize,
}

impl InlineDiffAnnotations {
    pub fn new(hunks: &[InlineHunk], text: RopeSlice) -> Self {
        let mut anchors: Vec<(usize, usize)> = Vec::new();
        for hunk in hunks.iter().filter(|hunk| !hunk.removed.is_empty()) {
            let anchor = text.line_to_char(hunk.below + 1).saturating_sub(1);
            match anchors.last_mut() {
                Some((last, rows)) if *last == anchor => *rows += hunk.removed.len(),
                _ => anchors.push((anchor, hunk.removed.len())),
            }
        }
        anchors.sort_by_key(|(anchor, _)| *anchor);
        Self {
            anchors,
            next: 0,
            pending: 0,
        }
    }

    fn next_anchor(&self) -> usize {
        self.anchors
            .get(self.next)
            .map_or(usize::MAX, |(anchor, _)| *anchor)
    }
}

impl LineAnnotation for InlineDiffAnnotations {
    fn reset_pos(&mut self, char_idx: usize) -> usize {
        self.next = self
            .anchors
            .partition_point(|(anchor, _)| *anchor < char_idx);
        self.pending = 0;
        self.next_anchor()
    }

    fn skip_concealed_anchors(&mut self, conceal_end_char_idx: usize) -> usize {
        // Folded away with their lines.
        while self.next_anchor() < conceal_end_char_idx {
            self.next += 1;
        }
        self.next_anchor()
    }

    fn process_anchor(&mut self, _grapheme: &FormattedGrapheme) -> usize {
        if let Some((_, rows)) = self.anchors.get(self.next) {
            self.pending += rows;
            self.next += 1;
        }
        self.next_anchor()
    }

    fn insert_virtual_lines(
        &mut self,
        _line_end_char_idx: usize,
        _line_end_visual_pos: Position,
        _doc_line: usize,
    ) -> Position {
        Position::new(std::mem::take(&mut self.pending), 0)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn removed_lines_go_below_the_line_before_the_hunk() {
        assert_eq!(3, below(&(4..6)));
        // a removal: nothing added, the hunk is between lines 6 and 7
        assert_eq!(6, below(&(7..7)));
        // at the top: below what was added, or the first line
        assert_eq!(1, below(&(0..2)));
        assert_eq!(0, below(&(0..0)));
    }

    #[test]
    fn hunks_below_the_same_line_share_an_anchor() {
        let text = helix_core::Rope::from("a\nb\nc\n");
        let hunk = |below, removed: Range<usize>| InlineHunk {
            below,
            removed,
            added: 0..0,
        };
        let annotations = InlineDiffAnnotations::new(
            &[hunk(0, 0..2), hunk(0, 3..4), hunk(2, 5..5)],
            text.slice(..),
        );
        // the line break of line 0; the last hunk removed nothing
        assert_eq!(vec![(1, 3)], annotations.anchors);
    }
}
