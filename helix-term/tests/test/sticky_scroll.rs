use std::io::Write;

use helix_term::application::Application;
use helix_view::current_ref;

use super::*;

fn app_with(
    suffix: &str,
    contents: &str,
) -> anyhow::Result<(Application, tempfile::NamedTempFile)> {
    app_with_config(suffix, contents, test_config())
}

fn app_with_config(
    suffix: &str,
    contents: &str,
    config: helix_term::config::Config,
) -> anyhow::Result<(Application, tempfile::NamedTempFile)> {
    let mut file = tempfile::Builder::new().suffix(suffix).tempfile()?;
    file.write_all(contents.as_bytes())?;
    file.flush()?;
    let app = AppBuilder::new()
        .with_config(config)
        .with_file(file.path(), None)
        .build()?;
    Ok((app, file))
}

/// The text area's rows of the screen, gutter included.
fn text_rows(app: &Application) -> Vec<String> {
    let (view, doc) = current_ref!(app.editor);
    let inner = view.inner_area(doc);
    let lines = screen_lines(app);
    (inner.top()..inner.bottom())
        .map(|y| lines[y as usize].clone())
        .collect()
}

fn pinned(app: &Application) -> Vec<usize> {
    let (view, doc) = current_ref!(app.editor);
    let loader = app.editor.syn_loader.load();
    helix_term::ui::sticky::sticky_lines(doc, view, &loader, 3)
}

const PYTHON: &str = "import os\n\nclass Shape:\n    \"\"\"A shape.\"\"\"\n\n    def area(self):\n";

fn python() -> String {
    let mut text = PYTHON.to_string();
    for i in 0..400 {
        text.push_str(&format!("        total_{i} = {i}\n"));
    }
    text.push_str("        return total_0\n\ndef main():\n");
    for i in 0..400 {
        text.push_str(&format!("    print({i})\n"));
    }
    text
}

#[tokio::test(flavor = "multi_thread")]
async fn enclosing_definitions_stay_at_the_top() -> anyhow::Result<()> {
    let (mut app, _file) = app_with(".py", &python())?;
    test_key_sequences(
        &mut app,
        vec![
            // At the top of the file nothing is pinned.
            (
                Some("gg"),
                Some(&|app| {
                    assert!(pinned(app).is_empty());
                }),
            ),
            // Deep in the method: the class and the method.
            (
                Some("300gg"),
                Some(&|app| {
                    assert_eq!(pinned(app), vec![2, 5]);
                    let rows = text_rows(app);
                    assert!(rows[0].contains("class Shape:"), "{rows:#?}");
                    assert!(rows[1].contains("    def area(self):"), "{rows:#?}");
                    // With their line numbers.
                    assert!(rows[0].trim_start().starts_with('3'), "{rows:#?}");
                    assert!(rows[2].contains("total_"), "{rows:#?}");

                    // Clicking a pinned line goes there.
                    let (view, doc) = current_ref!(app.editor);
                    let loader = app.editor.syn_loader.load();
                    let top = view.inner_area(doc).top();
                    assert_eq!(
                        helix_term::ui::sticky::line_at(doc, view, &loader, 3, top + 1),
                        Some(5)
                    );
                    assert_eq!(
                        helix_term::ui::sticky::line_at(doc, view, &loader, 3, top + 2),
                        None
                    );
                }),
            ),
            // Past the class: only the function the view is in.
            (
                Some("ge"),
                Some(&|app| {
                    assert_eq!(pinned(app), vec![408]);
                }),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cursor_is_never_covered() -> anyhow::Result<()> {
    let mut config = test_config();
    config.editor.scrolloff = 0;
    let (mut app, _file) = app_with_config(".py", &python(), config)?;
    test_key_sequences(
        &mut app,
        vec![(
            // `zt` puts the cursor line at the top of the view.
            Some("300ggzt"),
            Some(&|app| {
                assert!(pinned(app).is_empty(), "{:?}", pinned(app));
            }),
        )],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn languages_without_tags_pin_enclosing_blocks() -> anyhow::Result<()> {
    let mut json = String::from("{\n  \"name\": \"demo\",\n  \"items\": [\n");
    for i in 0..400 {
        json.push_str(&format!("    {i},\n"));
    }
    json.push_str("    400\n  ]\n}\n");
    let (mut app, _file) = app_with(".json", &json)?;
    test_key_sequences(
        &mut app,
        vec![(
            Some("300gg"),
            Some(&|app| {
                assert_eq!(pinned(app), vec![0, 2]);
                let rows = text_rows(app);
                assert!(rows[1].contains("\"items\": ["), "{rows:#?}");
            }),
        )],
        false,
    )
    .await
}
