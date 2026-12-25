//! `editor.fancy`: prompts in a palette at the top, the key info box as a card with the keys
//! pressed so far in its title.

use std::io::Write;

use helix_view::editor::{BufferLine, SeparatorsConfig};

use super::*;

fn config(fancy: bool) -> helix_term::config::Config {
    let mut config = test_config();
    config.editor.fancy = fancy;
    config.editor.bufferline = BufferLine::Always;
    config.editor.separators = SeparatorsConfig { bufferline: false };
    config
}

/// The screen after `keys`, and the style of each cell of the rows.
async fn screen_after(
    fancy: bool,
    keys: &str,
) -> anyhow::Result<(Vec<String>, Vec<Vec<helix_view::graphics::Style>>)> {
    let mut file = tempfile::Builder::new().suffix(".txt").tempfile()?;
    file.write_all(b"first\nsecond\nthird\n")?;
    file.flush()?;
    let mut app = AppBuilder::new()
        .with_config(config(fancy))
        .with_file(file.path(), None)
        .build()?;
    let result = std::cell::RefCell::new(None);
    test_key_sequence(
        &mut app,
        Some(keys),
        Some(&|app| {
            let screen = app.screen();
            let area = screen.area;
            let styles = (area.top()..area.bottom())
                .map(|y| {
                    (area.left()..area.right())
                        .map(|x| screen[(x, y)].style())
                        .collect()
                })
                .collect();
            *result.borrow_mut() = Some((screen_lines(app), styles));
        }),
        false,
    )
    .await?;
    Ok(result.into_inner().unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_command_line_is_a_palette_at_the_top() -> anyhow::Result<()> {
    let (lines, _) = screen_after(true, ":writ").await?;
    // Row 0 is the bufferline, row 1 air, row 2 the card's top edge: the input is on row 3.
    assert!(lines[3].contains(":writ"), "{lines:#?}");
    // Below it the completions, each with what it does.
    let write = lines
        .iter()
        .position(|line| line.contains("write ") || line.trim_end().ends_with("write"))
        .expect("a completion for write");
    assert!(write > 3 && write < 16, "{lines:#?}");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("Write changes to disk")),
        "{lines:#?}"
    );
    // The bottom row still shows the statusline, not the prompt.
    let last = lines.last().unwrap();
    assert!(!last.contains(":writ"), "{lines:#?}");
    assert!(lines[lines.len() - 2].contains("NOR"), "{lines:#?}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn search_opens_in_the_palette_too() -> anyhow::Result<()> {
    let (lines, _) = screen_after(true, "/sec").await?;
    assert!(lines[3].contains("search:sec"), "{lines:#?}");
    assert!(!lines.last().unwrap().contains("search:"), "{lines:#?}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn without_fancy_the_command_line_stays_at_the_bottom() -> anyhow::Result<()> {
    let (lines, _) = screen_after(false, ":writ").await?;
    assert!(lines.last().unwrap().starts_with(":writ"), "{lines:#?}");
    assert!(!lines[3].contains(":writ"), "{lines:#?}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_key_info_card_shows_the_keys_pressed_and_marks_groups() -> anyhow::Result<()> {
    let (lines, styles) = screen_after(true, "<space>w").await?;
    let title = lines
        .iter()
        .position(|line| line.contains(" space ") && line.contains('›'))
        .expect("the title with the keys pressed");
    assert!(lines[title].contains(" w "), "{lines:#?}");
    assert!(lines[title].contains("Window"), "{lines:#?}");
    // The keys pressed are key caps: styled apart from the title text after them.
    let row = &lines[title];
    let cap = row.find("space").unwrap();
    let name = row.find("Window").unwrap();
    let cell = |byte: usize| row[..byte].chars().count();
    assert_ne!(styles[title][cell(cap)], styles[title][cell(name)]);
    // A key that leads to more keys is marked.
    assert!(
        lines
            .iter()
            .any(|line| line.contains("+Window resize mode")),
        "{lines:#?}"
    );
    // And the pending keys aren't repeated at the bottom right.
    assert!(
        !lines.iter().any(|line| line.contains("<space>w")),
        "{lines:#?}"
    );
    Ok(())
}
