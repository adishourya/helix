//! The command palette (`space ?`): commands in groups, found by any words of their group, name
//! or description; the keys everyone presses without looking left out.

use helix_term::application::Application;

use super::*;

/// The palette's rows: the lines that have a group in them.
fn rows(app: &Application) -> Vec<String> {
    screen_lines(app)
        .into_iter()
        .filter(|line| {
            [
                "Git ", "Files ", "Code ", "Buffers ", "Edit ", "Go to ", "Windows ", "Editor ",
            ]
            .iter()
            .any(|group| line.contains(group))
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn words_in_any_order_find_a_command() -> anyhow::Result<()> {
    let mut app = helpers::AppBuilder::new()
        .with_config(test_config())
        .build()?;
    test_key_sequence(
        &mut app,
        Some("<space>?git stage"),
        Some(&|app| {
            let rows = rows(app);
            let first = rows.first().expect("a match");
            assert!(
                first.contains("Git") && first.contains("stage_hunk"),
                "{rows:#?}"
            );
        }),
        false,
    )
    .await?;
    let mut app = helpers::AppBuilder::new()
        .with_config(test_config())
        .build()?;
    test_key_sequence(
        &mut app,
        Some("<space>?close buffer"),
        Some(&|app| {
            let rows = rows(app);
            assert!(
                rows.iter().take(3).any(|row| row.contains(":buffer-close")),
                "{rows:#?}"
            );
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_keys_everyone_knows_are_left_out() -> anyhow::Result<()> {
    let mut app = helpers::AppBuilder::new()
        .with_config(test_config())
        .build()?;
    test_key_sequence(
        &mut app,
        Some("<space>?move_char_left"),
        Some(&|app| {
            // the search line shows what was typed, and that nothing matches it
            let lines = screen_lines(app);
            let search = lines.iter().find(|l| l.contains("move_char_left")).unwrap();
            assert!(search.contains(" 0/"), "{lines:#?}");
            assert!(
                !lines.iter().any(|l| l.contains("extend_char_left")),
                "{lines:#?}"
            );
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_needs_arguments_opens_the_command_line() -> anyhow::Result<()> {
    let mut app = helpers::AppBuilder::new()
        .with_config(test_config())
        .build()?;
    test_key_sequences(
        &mut app,
        vec![
            (Some("<space>?:set-option<ret>"), None),
            // `:set-option ` is typed in it: the rest of the command finishes it
            (
                Some("cursorline true<ret>"),
                Some(&|app: &Application| assert!(app.editor.config().cursorline)),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn equals_opens_the_short_palette() -> anyhow::Result<()> {
    let mut app = helpers::AppBuilder::new()
        .with_config(test_config())
        .build()?;
    let rows = |lines: &[String]| {
        lines
            .iter()
            .filter(|line| ["Code ", "Git ", "Files "].iter().any(|g| line.contains(g)))
            .count()
    };
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("="),
                Some(&|app| {
                    let lines = screen_lines(app);
                    let has = |text: &str| lines.iter().any(|l| l.contains(text));
                    assert!(has(" 37/37 "), "{lines:#?}");
                    // a small card: the first 10, Code first; no header row
                    assert!(has("peek_definition"), "{lines:#?}");
                    assert_eq!(10, rows(&lines), "{lines:#?}");
                    assert!(!lines
                        .iter()
                        .any(|l| l.contains("command") && l.contains("keys")));
                    let card = lines.iter().find(|l| l.contains("37/37")).unwrap();
                    let width = card.trim().chars().count();
                    assert!(width <= 80, "{width}: {card:?}");
                }),
            ),
            // what isn't in view is found by typing; what was left out isn't
            (
                Some("stage"),
                Some(&|app| {
                    let lines = screen_lines(app);
                    let has = |text: &str| lines.iter().any(|l| l.contains(text));
                    assert!(has("stage_hunk"), "{lines:#?}");
                }),
            ),
            (
                Some("<backspace><backspace><backspace><backspace><backspace>file"),
                Some(&|app| {
                    let lines = screen_lines(app);
                    let has = |text: &str| lines.iter().any(|l| l.contains(text));
                    assert!(has("file_explorer"), "{lines:#?}");
                    for left_out in [
                        "file_explorer_in_current_directory",
                        ":write",
                        "buffer_picker",
                    ] {
                        assert!(!has(left_out), "{left_out}: {lines:#?}");
                    }
                }),
            ),
            (
                Some("<backspace><backspace><backspace><backspace>preview hunk"),
                Some(&|app| {
                    let lines = screen_lines(app);
                    assert!(
                        !lines.iter().any(|l| l.contains("preview_hunk")),
                        "{lines:#?}"
                    );
                }),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_runs_from_the_short_palette() -> anyhow::Result<()> {
    let mut app = helpers::AppBuilder::new()
        .with_config(test_config())
        .build()?;
    test_key_sequence(
        &mut app,
        Some("=inline<ret>"),
        Some(&|app| assert!(app.editor.config().inline_diff)),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_short_palettes_cursor_is_in_its_input() -> anyhow::Result<()> {
    let mut app = helpers::AppBuilder::new()
        .with_config(test_config())
        .build()?;
    test_key_sequence(
        &mut app,
        Some("=git"),
        Some(&|app| {
            let lines = screen_lines(app);
            let cursor = app.screen_cursor().expect("a cursor");
            // on the input's row, right after what was typed
            let row = &lines[cursor.row];
            assert!(row.contains("git") && row.contains("/37"), "{row:?}");
            let typed_end = row.find("git").unwrap() + "git".len();
            let col = row[..typed_end].chars().count();
            assert_eq!(col, cursor.col, "{row:?} {cursor:?}");
        }),
        false,
    )
    .await
}
