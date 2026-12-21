use std::io::Write;

use helix_view::{
    current_ref,
    editor::{BufferLine, GutterConfig, GutterType, SeparatorsConfig},
};

use super::*;

fn config(separators: SeparatorsConfig) -> helix_term::config::Config {
    let mut config = test_config();
    config.editor.bufferline = BufferLine::Always;
    config.editor.gutters = GutterConfig {
        layout: vec![
            GutterType::Diff,
            GutterType::LineNumbers,
            GutterType::Spacer,
        ],
        ..Default::default()
    };
    config.editor.separators = separators;
    config
}

/// Opens a short file, and gives the screen and the text area's left column.
async fn screen(separators: SeparatorsConfig) -> anyhow::Result<(Vec<String>, u16, u16)> {
    let mut file = tempfile::Builder::new().suffix(".txt").tempfile()?;
    file.write_all(b"first\nsecond\n")?;
    file.flush()?;
    let mut app = AppBuilder::new()
        .with_config(config(separators))
        .with_file(file.path(), None)
        .build()?;
    let result = std::cell::RefCell::new(None);
    test_key_sequence(
        &mut app,
        None,
        Some(&|app| {
            let (view, doc) = current_ref!(app.editor);
            let inner = view.inner_area(doc);
            *result.borrow_mut() = Some((screen_lines(app), inner.x, inner.y));
        }),
        false,
    )
    .await?;
    Ok(result.into_inner().unwrap())
}

fn char_at(line: &str, x: u16) -> Option<char> {
    line.chars().nth(x as usize)
}

#[tokio::test(flavor = "multi_thread")]
async fn off_by_default() -> anyhow::Result<()> {
    let (lines, x, y) = screen(SeparatorsConfig::default()).await?;
    // The text starts right under the bufferline, after diff + numbers + spacer.
    assert_eq!(y, 1);
    assert!(!lines[1].contains('─'), "{:?}", lines[1]);
    assert!(lines.iter().all(|line| !line.contains('│')), "{lines:#?}");
    assert_eq!(char_at(&lines[1], x), Some('f'), "{:?}", lines[1]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn lines_under_the_bufferline_and_after_the_gutter() -> anyhow::Result<()> {
    let (lines, x, y) = screen(SeparatorsConfig {
        bufferline: true,
        gutter: true,
    })
    .await?;
    // A full row of ─ under the bufferline, the text one row lower.
    assert_eq!(y, 2);
    assert!(lines[1].chars().all(|c| c == '─'), "{:?}", lines[1]);
    assert_eq!(lines[1].chars().count(), lines[0].chars().count().max(120));
    // │ right before the text, on the document's lines and on the empty rows past its end.
    for row in [2, 3, 10, 40] {
        assert_eq!(
            char_at(&lines[row], x - 1),
            Some('│'),
            "row {row}: {:?}",
            lines[row]
        );
    }
    assert_eq!(char_at(&lines[2], x), Some('f'));
    Ok(())
}
