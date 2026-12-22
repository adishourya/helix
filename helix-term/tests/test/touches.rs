//! Buffer numbers, markers on rows without a line number, the boxed and mode-tinted current line
//! number, tab numbers and fold line counts.

use std::io::Write;

use helix_term::application::Application;
use helix_view::{
    current_ref,
    editor::{
        Action, BufferLine, CurrentLineNumber, GutterConfig, GutterLineNumbersConfig, GutterType,
        Marker,
    },
    graphics::Color,
};

use super::*;

fn file(suffix: &str, contents: &str) -> anyhow::Result<tempfile::NamedTempFile> {
    let mut file = tempfile::Builder::new().suffix(suffix).tempfile()?;
    file.write_all(contents.as_bytes())?;
    file.flush()?;
    Ok(file)
}

fn numbers_config() -> helix_term::config::Config {
    let mut config = test_config();
    config.editor.gutters = GutterConfig {
        layout: vec![GutterType::LineNumbers, GutterType::Spacer],
        ..Default::default()
    };
    config
}

fn app(
    config: helix_term::config::Config,
    file: &tempfile::NamedTempFile,
) -> anyhow::Result<Application> {
    AppBuilder::new()
        .with_config(config)
        .with_lang_loader(test_syntax_loader(None))
        .with_file(file.path(), None)
        .build()
}

fn current_path(app: &Application) -> std::path::PathBuf {
    let (_, doc) = current_ref!(app.editor);
    doc.path().unwrap().to_path_buf()
}

#[tokio::test(flavor = "multi_thread")]
async fn buffer_goto_counts_like_the_tabs() -> anyhow::Result<()> {
    let files = [
        file(".txt", "a\n")?,
        file(".txt", "b\n")?,
        file(".txt", "c\n")?,
    ];
    let mut app = app(test_config(), &files[0])?;
    for f in &files[1..] {
        app.editor.open(f.path(), Action::Load)?;
    }
    let path = |i: usize| helix_stdx::path::canonicalize(files[i].path());
    test_key_sequences(
        &mut app,
        vec![
            (
                Some(":buffer-goto 2<ret>"),
                Some(&|app| assert_eq!(current_path(app), path(1))),
            ),
            // 0 is the last one.
            (
                Some(":bg 0<ret>"),
                Some(&|app| assert_eq!(current_path(app), path(2))),
            ),
            (
                Some(":bg 1<ret>"),
                Some(&|app| assert_eq!(current_path(app), path(0))),
            ),
            // Past the end: an error, and the buffer stays.
            (
                Some(":bg 9<ret>"),
                Some(&|app| {
                    assert_eq!(current_path(app), path(0));
                    let (message, severity) = app.editor.get_status().unwrap();
                    assert_eq!(*severity, helix_view::editor::Severity::Error);
                    assert!(message.contains("no buffer 9"), "{message}");
                }),
            ),
        ],
        false,
    )
    .await
}

/// The line-number column of each screen row, after `keys`.
async fn number_column(
    config: helix_term::config::Config,
    suffix: &str,
    contents: &str,
    keys: &str,
) -> anyhow::Result<Vec<String>> {
    let f = file(suffix, contents)?;
    let mut app = app(config, &f)?;
    let result = std::cell::RefCell::new(Vec::new());
    test_key_sequence(
        &mut app,
        Some(keys),
        Some(&|app| {
            let (view, doc) = current_ref!(app.editor);
            let inner = view.inner_area(doc);
            let lines = screen_lines(app);
            *result.borrow_mut() = lines
                .iter()
                .skip(inner.y as usize)
                .take(inner.height as usize)
                .map(|line| {
                    line.chars()
                        .skip(view.area.x as usize)
                        .take((inner.x - view.area.x) as usize)
                        .collect()
                })
                .collect();
        }),
        false,
    )
    .await?;
    Ok(result.into_inner())
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_without_a_line_number_get_the_marker() -> anyhow::Result<()> {
    // A wrapped line: its second row.
    let mut config = numbers_config();
    config.editor.soft_wrap.enable = Some(true);
    config.editor.ghost_linenr_marker = Some(Marker::try_from("x".to_string()).unwrap());
    let long = format!("{}\nshort\n", "word ".repeat(60));
    let rows = number_column(config.clone(), ".txt", &long, "<esc>").await?;
    assert_eq!(rows[0].trim(), "1", "{rows:?}");
    assert_eq!(rows[1].trim(), "x", "{rows:?}");

    // A code lens row (a Python test gets a run button above it).
    let script = "import os\n\n\ndef test_it():\n    pass\n";
    let rows = number_column(config.clone(), ".py", script, "<esc>").await?;
    let marked = rows.iter().filter(|row| row.trim() == "x").count();
    // The lens row, and the empty line after the last line break.
    assert!(marked >= 2, "{rows:?}");

    // Unset: the lens row stays blank, the last line keeps `~`.
    let mut plain = numbers_config();
    plain.editor.soft_wrap.enable = Some(true);
    let rows = number_column(plain, ".py", script, "<esc>").await?;
    assert!(rows.iter().all(|row| row.trim() != "x"), "{rows:?}");
    assert!(rows.iter().any(|row| row.trim() == "~"), "{rows:?}");
    assert!(rows.iter().any(|row| row.trim().is_empty()), "{rows:?}");
    Ok(())
}

/// The background of the number cells in the cursor's row: (gutter start, number cells).
async fn cursor_number_cells(
    config: helix_term::config::Config,
    keys: &str,
    theme: Option<helix_view::Theme>,
) -> anyhow::Result<(
    Vec<(char, Option<Color>, Option<Color>)>,
    (Option<Color>, Option<Color>),
)> {
    let f = file(".txt", "one\ntwo\nthree\nfour\n")?;
    let mut app = app(config, &f)?;
    if let Some(theme) = theme {
        app.editor.set_theme(theme)?;
    }
    let result = std::cell::RefCell::new((Vec::new(), (None, None)));
    test_key_sequence(
        &mut app,
        Some(keys),
        Some(&|app| {
            let theme = &app.editor.theme;
            let colors = (
                theme.get("ui.background").bg,
                theme.get("ui.linenr.selected").fg,
            );
            let (view, doc) = current_ref!(app.editor);
            let inner = view.inner_area(doc);
            let text = doc.text().slice(..);
            let line = doc.selection(view.id).primary().cursor_line(text) as u16;
            let screen = app.screen();
            let y = inner.y + line;
            let cells = (view.area.x..inner.x - 1)
                .map(|x| {
                    let cell = &screen[(x, y)];
                    (
                        cell.symbol.chars().next().unwrap_or(' '),
                        Some(cell.fg),
                        Some(cell.bg),
                    )
                })
                .collect();
            *result.borrow_mut() = (cells, colors);
        }),
        false,
    )
    .await?;
    Ok(result.into_inner())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cursor_line_number_can_be_boxed() -> anyhow::Result<()> {
    let mut config = numbers_config();
    config.editor.gutters.line_numbers = GutterLineNumbersConfig {
        current: CurrentLineNumber::Boxed,
        ..Default::default()
    };
    // Line 2: three columns, " " " " "2": the last two are the box, the first is plain.
    let (cells, (background, selected)) = cursor_number_cells(config, "j", None).await?;
    assert_eq!(cells.len(), 3, "{cells:?}");
    assert_eq!(cells[2].0, '2', "{cells:?}");
    let (_, digit_fg, digit_bg) = cells[2];
    let (_, _, pad_bg) = cells[1];
    let (_, _, plain_bg) = cells[0];
    assert_eq!(pad_bg, digit_bg, "the pad is part of the box: {cells:?}");
    assert_ne!(digit_bg, plain_bg, "{cells:?}");
    // Inverted: the digit takes the editor's background.
    assert_eq!(digit_fg, background, "{cells:?}");
    assert_eq!(digit_bg, selected, "{cells:?}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cursor_line_number_takes_the_mode_colour() -> anyhow::Result<()> {
    let theme: toml::Value = toml::from_str(
        r##"
        "ui.background" = { bg = "#101010" }
        "ui.selection" = { bg = "#303030" }
        "ui.linenr" = "#555555"
        "ui.linenr.selected" = "#cccccc"
        "ui.statusline.insert" = { bg = "#3366ff" }
        "##,
    )?;
    let theme = helix_view::Theme::from(theme);
    let mut config = numbers_config();
    config.editor.gutters.line_numbers = GutterLineNumbersConfig {
        mode_tint: true,
        ..Default::default()
    };
    let (normal, _) = cursor_number_cells(config.clone(), "j", Some(theme.clone())).await?;
    let (insert, _) = cursor_number_cells(config, "ji", Some(theme)).await?;
    assert_eq!(
        normal[2].1,
        Some(Color::Rgb(0xcc, 0xcc, 0xcc)),
        "{normal:?}"
    );
    assert_eq!(
        insert[2].1,
        Some(Color::Rgb(0x33, 0x66, 0xff)),
        "{insert:?}"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn tabs_show_their_numbers() -> anyhow::Result<()> {
    let first = file(".txt", "a\n")?;
    let second = file(".txt", "b\n")?;
    let mut config = test_config();
    config.editor.bufferline = BufferLine::Always;
    config.editor.bufferline_tabs = true;
    config.editor.bufferline_tab_numbers = true;
    let mut app = app(config, &first)?;
    app.editor.open(second.path(), Action::Load)?;
    let name =
        |f: &tempfile::NamedTempFile| f.path().file_name().unwrap().to_string_lossy().into_owned();
    let (a, b) = (name(&first), name(&second));
    test_key_sequence(
        &mut app,
        Some("<esc>"),
        Some(&|app| {
            let bufferline = &screen_lines(app)[0];
            assert!(bufferline.contains(&format!("1 {a}")), "{bufferline:?}");
            assert!(bufferline.contains(&format!("2 {b}")), "{bufferline:?}");
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn folds_can_say_how_many_lines_they_hide() -> anyhow::Result<()> {
    let text = "fn a() {\n    x\n    y\n}\nfn z() {}\n";
    for (count, expected) in [(true, "fn a() {⋯ 3}"), (false, "fn a() {⋯}")] {
        let f = file(".rs", text)?;
        let mut config = numbers_config();
        config.editor.fold_line_count = count;
        let mut app = app(config, &f)?;
        test_key_sequence(
            &mut app,
            Some("za"),
            Some(&|app| {
                let lines = screen_lines(app);
                assert!(
                    lines.iter().any(|line| line.contains(expected)),
                    "{expected:?} in {lines:?}"
                );
            }),
            false,
        )
        .await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_terminal_can_draw_the_primary_block_cursor() -> anyhow::Result<()> {
    for terminal in [false, true] {
        let f = file(".txt", "abcdef\nabcdef\n")?;
        let mut config = numbers_config();
        config.editor.terminal_block_cursor = terminal;
        let mut app = app(config, &f)?;
        test_key_sequence(
            &mut app,
            // Two cursors: the primary one on the second line.
            Some("lC"),
            Some(&|app| {
                let pos = app.editor.cursor().0.expect("cursor should be visible");
                let (x, y) = (pos.col as u16, pos.row as u16);
                let screen = app.screen();
                let painted = |x: u16, y: u16| {
                    let (cell, plain) = (&screen[(x, y)], &screen[(x + 2, y)]);
                    (cell.fg, cell.bg, cell.modifier) != (plain.fg, plain.bg, plain.modifier)
                };
                assert_eq!(painted(x, y), !terminal, "the primary cursor");
                let other = if y == 0 || !painted(x, y - 1) {
                    y + 1
                } else {
                    y - 1
                };
                assert!(painted(x, other), "the other cursor is always painted");
            }),
            false,
        )
        .await?;
    }
    Ok(())
}
