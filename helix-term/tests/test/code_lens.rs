use std::io::Write;

use helix_term::application::Application;
use helix_view::{code_lens::CodeLensAction, current_ref};

use super::*;

const SCRIPT: &str = "\
import sys


class TestShapes:
    def test_area(self):
        assert 2 * 2 == 4

    def helper(self):
        pass


def test_top_level():
    pass


if __name__ == \"__main__\":
    print(sys.argv)
";

fn app(languages: Option<&str>) -> anyhow::Result<(Application, tempfile::NamedTempFile)> {
    let mut file = tempfile::Builder::new()
        .prefix("test_shapes")
        .suffix(".py")
        .tempfile()?;
    file.write_all(SCRIPT.as_bytes())?;
    file.flush()?;
    let app = AppBuilder::new()
        .with_config(test_config())
        .with_lang_loader(test_syntax_loader(languages.map(str::to_string)))
        .with_file(file.path(), None)
        .build()?;
    Ok((app, file))
}

fn lenses(app: &Application) -> Vec<(usize, String, String)> {
    let (_, doc) = current_ref!(app.editor);
    let text = doc.text().slice(..);
    doc.code_lenses
        .iter()
        .map(|lens| {
            let command = match &lens.action {
                CodeLensAction::Shell { command, .. } => command.clone(),
                CodeLensAction::Lsp { .. } => String::new(),
            };
            (lens.line(text), lens.title.clone(), command)
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn runnables_get_a_lens_above_them() -> anyhow::Result<()> {
    let (mut app, file) = app(None)?;
    let path = file.path().to_string_lossy().into_owned();
    test_key_sequences(
        &mut app,
        vec![(
            None,
            Some(&|app| {
                assert_eq!(
                    lenses(app),
                    vec![
                        (
                            4,
                            "▶ Run test".to_string(),
                            format!("python3 -m pytest {path}::TestShapes::test_area")
                        ),
                        (
                            11,
                            "▶ Run test".to_string(),
                            format!("python3 -m pytest {path}::test_top_level")
                        ),
                        (15, "▶ Run".to_string(), format!("python3 {path}")),
                    ]
                );
                // Drawn on a row of its own above the line, at its indentation.
                let lines = screen_lines(app);
                let (view, doc) = current_ref!(app.editor);
                let inner = view.inner_area(doc);
                let text_column = inner.left() as usize;
                let row = |needle: &str| {
                    lines
                        .iter()
                        .position(|line| line.contains(needle))
                        .unwrap_or_else(|| panic!("{needle:?} not on screen: {lines:#?}"))
                };
                let main = row("if __name__");
                let cells = |row: usize, col: usize, len: usize| -> String {
                    lines[row].chars().skip(col).take(len).collect()
                };
                assert_eq!(cells(main - 1, text_column, 5), "▶ Run");
                let method = row("def test_area");
                assert_eq!(cells(method - 1, text_column + 4, 10), "▶ Run test");
            }),
        )],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_down_skips_lens_rows() -> anyhow::Result<()> {
    let (mut app, _file) = app(None)?;
    test_key_sequences(
        &mut app,
        vec![(
            // From the blank line above the main block, `j` goes to its line.
            Some("15ggj"),
            Some(&|app| {
                let (view, doc) = current_ref!(app.editor);
                let text = doc.text().slice(..);
                assert_eq!(doc.selection(view.id).primary().cursor_line(text), 15);
            }),
        )],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn space_l_runs_the_lens_in_a_split() -> anyhow::Result<()> {
    let languages = r#"
        [[language]]
        name = "python"
        runnables = { main = "echo ran {name}", test = "echo test {path}" }
    "#;
    let (mut app, _file) = app(Some(languages))?;
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("16gg<space>l"),
                Some(&|app| {
                    // The output goes to a buffer below; the cursor stays in the script.
                    assert_eq!(app.editor.tree.views().count(), 2);
                    let (_, doc) = current_ref!(app.editor);
                    assert!(doc.path().is_some());
                    let run = app
                        .editor
                        .documents()
                        .find(|doc| doc.path().is_none())
                        .expect("a [run] buffer");
                    let text = run.text().to_string();
                    assert!(text.starts_with("$ echo ran ''\n"), "{text:?}");
                    assert!(!run.is_modified());
                }),
            ),
            // Leave one window, which `:q!` closes.
            (Some("<C-w>o"), None),
        ],
        false,
    )
    .await
}
