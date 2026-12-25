//! The jumps between errors and warnings (`]w`, `[w`), and with `editor.fancy` the card that
//! shows a line's diagnostics without pushing the lines below it down.

use std::io::Write;

use helix_core::diagnostic::{Diagnostic, DiagnosticProvider, LanguageServerId, Range, Severity};
use helix_term::application::Application;
use helix_view::annotations::diagnostics::DiagnosticFilter;
use helix_view::{current_ref, doc_mut};

use super::*;

const TEXT: &str = "let total = price * count;\nlet tax = total * rate;\nprint(total + tax)\n";

fn diagnostic(
    text: &str,
    line: usize,
    word: &str,
    severity: Severity,
    message: &str,
) -> Diagnostic {
    let line_start: usize = text.lines().take(line).map(|l| l.len() + 1).sum();
    let start = line_start + text.lines().nth(line).unwrap().find(word).unwrap();
    Diagnostic {
        range: Range {
            start,
            end: start + word.len(),
        },
        ends_at_word: true,
        starts_at_word: true,
        zero_width: false,
        line,
        message: message.to_string(),
        severity: Some(severity),
        code: None,
        provider: DiagnosticProvider::Lsp {
            server_id: LanguageServerId::default(),
            identifier: None,
        },
        tags: Vec::new(),
        source: Some("pyrefly".to_string()),
        data: None,
    }
}

/// An app on [`TEXT`]: an error on `price` (line 0), a hint on `rate` (line 1) and a warning
/// on `print` (line 2).
fn app(fancy: bool) -> anyhow::Result<(Application, tempfile::NamedTempFile)> {
    let mut file = tempfile::Builder::new().suffix(".txt").tempfile()?;
    file.write_all(TEXT.as_bytes())?;
    file.flush()?;
    let mut config = test_config();
    config.editor.fancy = fancy;
    // Only the card: no messages at the line ends, and none for the cursor's line unless a
    // jump asks for it.
    config.editor.end_of_line_diagnostics = DiagnosticFilter::Disable;
    config.editor.enable_diagnostics_messages = false;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_file(file.path(), None)
        .build()?;
    let doc = doc_mut!(app.editor);
    doc.replace_diagnostics(
        [
            diagnostic(TEXT, 0, "price", Severity::Error, "`price` is not defined"),
            diagnostic(
                TEXT,
                1,
                "rate",
                Severity::Hint,
                "`rate` could be a constant",
            ),
            diagnostic(
                TEXT,
                2,
                "print",
                Severity::Warning,
                "`print` result is unused",
            ),
        ],
        &[],
        None,
    );
    Ok((app, file))
}

fn cursor(app: &Application) -> usize {
    let (view, doc) = current_ref!(app.editor);
    doc.selection(view.id)
        .primary()
        .cursor(doc.text().slice(..))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_problem_jumps_skip_hints_and_wrap_around() -> anyhow::Result<()> {
    let (mut app, _file) = app(false)?;
    let price = TEXT.find("price").unwrap();
    let print = TEXT.find("print").unwrap();
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("]w"),
                Some(&|app: &Application| assert_eq!(price, cursor(app))),
            ),
            // past the hint on `rate`
            (
                Some("]w"),
                Some(&|app: &Application| assert_eq!(print, cursor(app))),
            ),
            // around the end
            (
                Some("]w"),
                Some(&|app: &Application| assert_eq!(price, cursor(app))),
            ),
            // and back around the start
            (
                Some("[w"),
                Some(&|app: &Application| assert_eq!(print, cursor(app))),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_card_floats_over_the_lines_below() -> anyhow::Result<()> {
    let (mut app, _file) = app(true)?;
    test_key_sequence(
        &mut app,
        Some("]w"),
        Some(&|app| {
            let lines = screen_lines(app);
            let message = lines
                .iter()
                .position(|line| line.contains("`price` is not defined"))
                .expect("the card");
            // Under the line with the error, over the text that stays where it was.
            assert!(
                lines[0].contains("let total = price * count;"),
                "{lines:#?}"
            );
            assert_eq!(2, message, "{lines:#?}");
            assert!(
                lines.iter().any(|line| line.contains("pyrefly")),
                "{lines:#?}"
            );
            assert!(lines[1].starts_with("    2  let tax"), "{lines:#?}");
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_card_goes_when_the_cursor_moves() -> anyhow::Result<()> {
    let (mut app, _file) = app(true)?;
    test_key_sequence(
        &mut app,
        Some("]wl"),
        Some(&|app| {
            let lines = screen_lines(app);
            assert!(
                !lines.iter().any(|line| line.contains("is not defined")),
                "{lines:#?}"
            );
        }),
        false,
    )
    .await
}
