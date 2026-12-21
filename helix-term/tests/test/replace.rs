use std::io::Write;

use helix_term::commands::replace::{open_results, FileLines};
use helix_view::doc;

use super::*;

fn file(contents: &str) -> anyhow::Result<tempfile::NamedTempFile> {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(contents.as_bytes())?;
    file.flush()?;
    Ok(file)
}

fn matching(file: &tempfile::NamedTempFile, contents: &str, word: &str) -> FileLines {
    FileLines {
        path: file.path().to_path_buf(),
        lines: contents
            .lines()
            .enumerate()
            .filter(|(_, line)| line.contains(word))
            .map(|(i, line)| (i, line.to_string()))
            .collect(),
    }
}

const FIRST: &str = "let total = 1;\nprint(total)\nother\n";
const SECOND: &str = "fn total() {}\n";

#[tokio::test(flavor = "multi_thread")]
async fn edited_lines_are_written_back() -> anyhow::Result<()> {
    let first = file(FIRST)?;
    let second = file(SECOND)?;
    let mut app = AppBuilder::new().with_config(test_config()).build()?;
    open_results(
        &mut app.editor,
        "total",
        vec![
            matching(&first, FIRST, "total"),
            matching(&second, SECOND, "total"),
        ],
        false,
    );
    test_key_sequences(
        &mut app,
        vec![
            (
                None,
                Some(&|app| {
                    let text = doc!(app.editor).text().to_string();
                    assert!(
                        text.contains("  1: let total = 1;\n  2: print(total)\n"),
                        "{text}"
                    );
                }),
            ),
            // Rename on every line, and empty the second line of the first file.
            (Some("%stotal<ret>csum<esc>"), None),
            (Some(",/print\\(sum\\)<ret>d"), None),
            (
                Some(":w<ret>"),
                Some(&|app| {
                    assert!(!doc!(app.editor).is_modified());
                    let (status, _) = app.editor.get_status().expect("a status");
                    assert_eq!(status, "Wrote 3 lines in 2 files");
                }),
            ),
        ],
        false,
    )
    .await?;
    assert_eq!(
        std::fs::read_to_string(first.path())?,
        "let sum = 1;\n\nother\n"
    );
    assert_eq!(std::fs::read_to_string(second.path())?, "fn sum() {}\n");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn lines_changed_since_the_search_are_left_alone() -> anyhow::Result<()> {
    let first = file(FIRST)?;
    let mut app = AppBuilder::new().with_config(test_config()).build()?;
    open_results(
        &mut app.editor,
        "total",
        vec![matching(&first, FIRST, "total")],
        false,
    );
    // Someone else edits the second line meanwhile.
    std::fs::write(first.path(), "let total = 1;\nprint(total * 2)\nother\n")?;
    test_key_sequences(
        &mut app,
        vec![(
            Some("%stotal<ret>csum<esc>:w<ret>"),
            Some(&|app| {
                assert!(!doc!(app.editor).is_modified());
                let (status, _) = app.editor.get_status().expect("a status");
                assert_eq!(
                    status,
                    "Wrote 1 line in 1 file, skipped 1 changed since the search"
                );
            }),
        )],
        false,
    )
    .await?;
    assert_eq!(
        std::fs::read_to_string(first.path())?,
        "let sum = 1;\nprint(total * 2)\nother\n"
    );
    Ok(())
}
