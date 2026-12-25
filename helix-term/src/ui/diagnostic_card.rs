//! With `editor.fancy`: the diagnostics of the cursor's line in a card floating under it, in
//! place of the virtual lines that would push the code below down.

use helix_core::diagnostic::{NumberOrString, Severity};
use helix_core::Diagnostic;
use helix_view::annotations::diagnostics::DiagnosticFilter;
use helix_view::editor::CompletionIcons;
use helix_view::graphics::{Margin, Modifier, Rect};
use helix_view::{Document, Editor, Theme, View};
use tui::buffer::Buffer as Surface;
use tui::text::{Span, Spans, Text};
use tui::widgets::{Paragraph, Widget, Wrap};

use crate::ui::frame;

/// The widest the messages are, in cells.
const MAX_WIDTH: u16 = 80;

/// The diagnostics the card shows for `view`, if it shows: those on the cursor's line, the
/// ones under the cursor first, then by severity.
pub fn diagnostics<'a>(editor: &'a Editor, view: &View, doc: &'a Document) -> Vec<&'a Diagnostic> {
    let config = editor.config();
    if !config.fancy || !config.enable_diagnostics {
        return Vec::new();
    }
    let text = doc.text().slice(..);
    let cursor = doc.selection(view.id).primary().cursor(text);
    let jumped = editor.diagnostic_card == Some((view.id, doc.id(), cursor));
    let min_severity = if jumped {
        Severity::Hint
    } else {
        if !view
            .diagnostics_handler
            .show_cursorline_diagnostics(doc, view.id)
        {
            return Vec::new();
        }
        match config.inline_diagnostics.cursor_line {
            DiagnosticFilter::Disable => return Vec::new(),
            DiagnosticFilter::Enable(severity) => severity,
        }
    };
    let line = text.char_to_line(cursor);
    let mut found: Vec<&Diagnostic> = doc
        .diagnostics()
        .iter()
        .filter(|diagnostic| {
            diagnostic.line == line && diagnostic.severity.unwrap_or(Severity::Hint) >= min_severity
        })
        .collect();
    let under_cursor =
        |d: &Diagnostic| d.range.start <= cursor && (cursor < d.range.end || d.zero_width);
    found.sort_by_key(|d| {
        (
            !under_cursor(d),
            std::cmp::Reverse(d.severity.unwrap_or(Severity::Hint)),
        )
    });
    found
}

/// The card's text: each diagnostic a glyph in its colour, its message, then where it's from.
fn text(diagnostics: &[&Diagnostic], theme: &Theme, nerd: bool) -> Text<'static> {
    let dim = theme.get("ui.text").add_modifier(Modifier::DIM);
    let mut lines = Vec::new();
    for diagnostic in diagnostics {
        let severity = diagnostic.severity.unwrap_or(Severity::Hint);
        let (scope, glyph) = match (severity, nerd) {
            (Severity::Error, true) => ("error", "\u{f057} "),
            (Severity::Warning, true) => ("warning", "\u{f071} "),
            (Severity::Info, true) => ("info", "\u{f05a} "),
            (Severity::Hint, true) => ("hint", "\u{f0eb} "),
            (Severity::Error, false) => ("error", "● "),
            (Severity::Warning, false) => ("warning", "▲ "),
            (Severity::Info, false) => ("info", "■ "),
            (Severity::Hint, false) => ("hint", "◆ "),
        };
        let style = theme.get(scope);
        for (i, message) in diagnostic.message.lines().enumerate() {
            let lead = if i == 0 { glyph } else { "  " };
            lines.push(Spans::from(vec![
                Span::styled(lead, style),
                Span::raw(message.to_string()),
            ]));
        }
        let code = diagnostic.code.as_ref().map(|code| match code {
            NumberOrString::Number(n) => n.to_string(),
            NumberOrString::String(s) => s.clone(),
        });
        let origin = match (&diagnostic.source, code) {
            (Some(source), Some(code)) => Some(format!("{source}({code})")),
            (Some(source), None) => Some(source.clone()),
            (None, Some(code)) => Some(code),
            (None, None) => None,
        };
        if let Some(origin) = origin {
            lines.push(Spans::from(vec![
                Span::raw("  "),
                Span::styled(origin, dim),
            ]));
        }
    }
    Text::from(lines)
}

/// Draws the card for the focused view, below the cursor's line (above it when there's no
/// room), inside the view.
pub fn render(editor: &Editor, surface: &mut Surface) {
    let view = editor.tree.get(editor.tree.focus);
    let Some(doc) = editor.document(view.doc) else {
        return;
    };
    let found = diagnostics(editor, view, doc);
    if found.is_empty() {
        return;
    }
    let config = editor.config();
    let theme = &editor.theme;
    let text_slice = doc.text().slice(..);
    let cursor = doc.selection(view.id).primary().cursor(text_slice);
    let Some(position) = view.screen_coords_at_pos(doc, text_slice, cursor) else {
        return;
    };
    let inner = view.inner_area(doc);
    let nerd = config.completion_menu.icons == CompletionIcons::NerdFont;
    let text = text(&found, theme, nerd);
    let max_width = MAX_WIDTH.min(inner.width.saturating_sub(4)).max(10);
    let (text_width, text_height) = crate::ui::text::required_size(&text, max_width);
    let width = (text_width + 4).min(inner.width);
    let height = text_height + 2;

    // Under the line, else above it, else wherever there's more room.
    let row = inner.y + position.row as u16;
    let below = inner.bottom().saturating_sub(row + 1);
    let above = row.saturating_sub(inner.y);
    let (y, height) = if height <= below {
        (row + 1, height)
    } else if height <= above {
        (row - height, height)
    } else if below >= above {
        (row + 1, below)
    } else {
        (inner.y, above)
    };
    if height < 3 {
        return;
    }
    let x = (inner.x + position.col as u16)
        .saturating_sub(2)
        .min(inner.right().saturating_sub(width))
        .max(inner.x);
    let area = Rect::new(x, y, width, height);
    let style = frame::card_style(theme, theme.get("ui.popup"));
    let card = frame::card(surface, area, style, theme, config.popup.shadow);
    Paragraph::new(&text)
        .style(style)
        .wrap(Wrap { trim: false })
        .render(card.inner(Margin::horizontal(1)), surface);
}

/// With `editor.fancy`: the diagnostics under the focused view's cursor as markdown, for the
/// top of the hover card.
pub fn hover_markdown(editor: &Editor) -> Option<String> {
    if !editor.config().fancy {
        return None;
    }
    let view = editor.tree.get(editor.tree.focus);
    let doc = editor.document(view.doc)?;
    let cursor = doc
        .selection(view.id)
        .primary()
        .cursor(doc.text().slice(..));
    let paragraphs: Vec<String> = doc
        .diagnostics()
        .iter()
        .filter(|d| d.range.start <= cursor && (cursor < d.range.end || d.zero_width))
        .map(|d| {
            let severity = match d.severity.unwrap_or(Severity::Hint) {
                Severity::Error => "Error",
                Severity::Warning => "Warning",
                Severity::Info => "Info",
                Severity::Hint => "Hint",
            };
            let source = d
                .source
                .as_deref()
                .map(|source| format!(" *({source})*"))
                .unwrap_or_default();
            format!("**{severity}** {}{source}", d.message.trim())
        })
        .collect();
    (!paragraphs.is_empty()).then(|| paragraphs.join("\n\n"))
}
