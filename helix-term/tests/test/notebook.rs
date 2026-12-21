use std::io::Write;

use helix_term::application::Application;
use helix_view::doc;

use super::*;

const SAMPLE: &str = include_str!("../../../helix-view/src/notebook/sample.ipynb");

fn notebook_file(contents: &str) -> anyhow::Result<tempfile::NamedTempFile> {
    let mut file = tempfile::Builder::new().suffix(".ipynb").tempfile()?;
    file.write_all(contents.as_bytes())?;
    Ok(file)
}

fn app(file: &tempfile::NamedTempFile) -> anyhow::Result<Application> {
    AppBuilder::new().with_file(file.path(), None).build()
}

fn saved_json(file: &tempfile::NamedTempFile) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(file.path()).unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn opens_as_cells() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let app = app(&file)?;
    let doc = doc!(app.editor);
    assert!(doc
        .text()
        .to_string()
        .starts_with("# %% [markdown]\n# # Title\n"));
    assert_eq!(Some("python"), doc.language_name());
    assert_eq!(8, doc.notebook.as_ref().unwrap().cells().len());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn saving_unchanged_writes_the_same_file() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let mut app = app(&file)?;
    test_key_sequence(&mut app, Some(":w!<ret>"), None, false).await?;
    assert_eq!(SAMPLE, std::fs::read_to_string(file.path())?);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn edits_are_saved_with_outputs() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let mut app = app(&file)?;
    // Add a line to the `import numpy` cell and a new cell after it.
    test_key_sequence(
        &mut app,
        Some("9ggOimport os<esc>4gg<esc>/x = np<ret>jo<ret># %%<ret>y = 2<esc>:w<ret>"),
        None,
        false,
    )
    .await?;

    let json = saved_json(&file);
    let cells = json["cells"].as_array().unwrap();
    assert_eq!(9, cells.len());
    assert_eq!(
        serde_json::json!([
            "import os\n",
            "import numpy as np\n",
            "x = np.arange(3)\n",
            "x"
        ]),
        cells[1]["source"]
    );
    assert_eq!("cell0001", cells[1]["id"]);
    assert_eq!(1, cells[1]["outputs"].as_array().unwrap().len());
    assert_eq!(serde_json::json!(["y = 2"]), cells[2]["source"]);
    assert_eq!(serde_json::json!([]), cells[2]["outputs"]);
    assert_eq!("cell0002", cells[3]["id"]);
    assert_eq!(json["metadata"], saved_json_metadata());
    Ok(())
}

fn saved_json_metadata() -> serde_json::Value {
    serde_json::from_str::<serde_json::Value>(SAMPLE).unwrap()["metadata"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn reload_reads_the_notebook() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let mut app = app(&file)?;
    let changed = SAMPLE.replace("print('hi')", "print('hello')");
    std::fs::write(file.path(), &changed)?;
    test_key_sequence(
        &mut app,
        Some(":reload<ret>"),
        Some(&|app| {
            let doc = doc!(app.editor);
            assert!(doc.text().to_string().contains("print('hello')"));
            assert!(!doc.text().to_string().contains('{'));
            assert_eq!(8, doc.notebook.as_ref().unwrap().cells().len());
        }),
        false,
    )
    .await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn new_notebook_file() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("new.ipynb");
    let mut app = AppBuilder::new().with_file(&path, None).build()?;
    test_key_sequence(
        &mut app,
        Some("i# %%<ret>print(1)<esc>:w<ret>"),
        None,
        false,
    )
    .await?;
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    assert_eq!(4, json["nbformat"]);
    assert_eq!(serde_json::json!(["print(1)"]), json["cells"][0]["source"]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn disabled_opens_json() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let mut config = test_config();
    config.editor.notebook.enable = false;
    let app = AppBuilder::new()
        .with_config(config)
        .with_file(file.path(), None)
        .build()?;
    let doc = doc!(app.editor);
    assert_eq!(SAMPLE, doc.text().to_string());
    assert!(doc.notebook.is_none());
    Ok(())
}

fn cell_keys() -> helix_term::config::Config {
    use helix_core::hashmap;
    use helix_term::keymap;
    use helix_view::document::Mode;

    let mut config = test_config();
    for mode in [Mode::Normal, Mode::Select] {
        config.keys.insert(
            mode,
            keymap!({"Cells"
                "C-n" => goto_next_cell,
                "C-p" => goto_prev_cell,
            }),
        );
    }
    config
}

#[tokio::test(flavor = "multi_thread")]
async fn goto_cells() -> anyhow::Result<()> {
    let text = |cursor_line: usize| {
        let lines = [
            "import os",
            "#%%",
            "a = 1",
            "",
            "# %%",
            "b = 2",
            "# %% [markdown]",
            "# hi",
        ];
        lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                if i == cursor_line {
                    let (first, rest) =
                        line.split_at(line.chars().next().map_or(0, char::len_utf8));
                    if first.is_empty() {
                        "#[\n|]#".to_string()
                    } else {
                        format!("#[{first}|]#{rest}\n")
                    }
                } else {
                    format!("{line}\n")
                }
            })
            .collect::<String>()
    };
    let cases = [
        (0, "<C-n>", 2),
        (2, "<C-n>", 5),
        (0, "2<C-n>", 5),
        (5, "<C-n>", 7),
        (7, "<C-n>", 7),
        (5, "<C-p>", 2),
        (4, "<C-p>", 2),
        (3, "2<C-p>", 0),
        (0, "<C-p>", 0),
    ];
    for (from, keys, to) in cases {
        test_with_config(
            AppBuilder::new().with_config(cell_keys()),
            (text(from), keys, text(to)),
        )
        .await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn cell_markers_are_drawn() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let mut app = app(&file)?;
    test_key_sequence(
        &mut app,
        Some("<esc>"),
        Some(&|app| {
            let screen = screen_lines(app);
            let markers: Vec<&String> =
                screen.iter().filter(|line| line.contains("# %%")).collect();
            assert_eq!(8, markers.len(), "{screen:#?}");
            // `# %% [markdown]` has no execution count, the second cell ran first.
            assert!(
                markers[0].contains("# %% [markdown] ─") && markers[0].ends_with('─'),
                "{}",
                markers[0]
            );
            assert!(markers[1].ends_with("─ [1]"), "{}", markers[1]);
            assert!(markers[1].contains("# %% ───"), "{}", markers[1]);
            assert!(markers[4].ends_with("─ [3]"), "{}", markers[4]);
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn script_cell_markers_are_drawn() -> anyhow::Result<()> {
    let mut file = tempfile::Builder::new().suffix(".py").tempfile()?;
    file.write_all(b"import os\n#%%\nx = 1\n# not a marker\n")?;
    let mut app = AppBuilder::new().with_file(file.path(), None).build()?;
    test_key_sequence(
        &mut app,
        Some("<esc>"),
        Some(&|app| {
            let screen = screen_lines(app);
            assert!(
                screen.iter().any(|line| line.contains("#%% ───")),
                "{screen:#?}"
            );
            assert!(!screen.iter().any(|line| line.contains("marker ─")));
        }),
        false,
    )
    .await
}

/// The screen rows from the line containing `start` up to (excluding) the next `# %%` line.
fn rows_after(screen: &[String], start: &str) -> Vec<String> {
    let first = screen
        .iter()
        .position(|line| line.contains(start))
        .unwrap_or_else(|| panic!("{start:?} not on screen: {screen:#?}"));
    screen[first..]
        .iter()
        .skip(1)
        .take_while(|line| !line.contains("# %%"))
        .map(|line| {
            line.trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ')
                .to_string()
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn outputs_are_drawn_below_their_cells() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let mut app = app(&file)?;
    test_key_sequence(
        &mut app,
        Some("<esc>"),
        Some(&|app| {
            let screen = screen_lines(app);
            assert_eq!(
                vec!["│ array([0, 1, 2])", ""],
                rows_after(&screen, "x = np.arange(3)")[1..],
                "{screen:#?}"
            );
            assert_eq!(
                vec!["print('there')", "│ hi", "│ there", ""],
                rows_after(&screen, "print('hi')")
            );
            assert_eq!(
                vec![
                    "│ ---------------------------------------------------------------------------",
                    "│ ZeroDivisionError: division by zero",
                    ""
                ],
                rows_after(&screen, "1/0")
            );
            assert_eq!(
                vec!["│ <Figure size 2x3 with 1 Axes>", ""],
                rows_after(&screen, "plot()")
            );
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn edited_cells_have_dim_outputs() -> anyhow::Result<()> {
    use helix_view::graphics::Modifier;

    let file = notebook_file(SAMPLE)?;
    let mut app = app(&file)?;
    let is_dim = |app: &Application, text: &str| {
        let screen = screen_lines(app);
        let y = screen.iter().position(|line| line.ends_with(text)).unwrap();
        let x = screen[y].find(text).unwrap();
        let x = screen[y][..x].chars().count() as u16;
        app.screen()[(x, y as u16)].modifier.contains(Modifier::DIM)
    };
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("<esc>"),
                Some(&|app| {
                    assert!(!is_dim(app, "│ hi"));
                    assert!(!is_dim(app, "array([0, 1, 2])"));
                }),
            ),
            (
                Some("/print\\('there<ret>A # changed<esc>"),
                Some(&|app| {
                    assert!(is_dim(app, "│ hi"));
                    assert!(!is_dim(app, "array([0, 1, 2])"));
                }),
            ),
            (Some("u"), Some(&|app| assert!(!is_dim(app, "│ hi")))),
        ],
        false,
    )
    .await
}

/// A 64×48 pixel PNG, base64 encoded.
const PLOT: &str = include_str!("notebook-plot.png.b64");

#[tokio::test(flavor = "multi_thread")]
async fn images_are_drawn_with_placeholders() -> anyhow::Result<()> {
    use helix_view::editor::NotebookImages;
    use helix_view::images;

    let notebook = serde_json::json!({
        "cells": [{
            "cell_type": "code", "id": "plot", "metadata": {}, "execution_count": 1,
            "source": ["plot()"],
            "outputs": [{
                "output_type": "display_data", "metadata": {},
                "data": {"image/png": PLOT, "text/plain": ["<Figure>"]},
            }],
        }],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5,
    });
    let file = notebook_file(&notebook.to_string())?;
    let mut config = test_config();
    config.editor.notebook.images = NotebookImages::Always;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_file(file.path(), None)
        .build()?;

    test_key_sequence(
        &mut app,
        Some("<esc>"),
        Some(&|app| {
            let screen = screen_lines(app);
            let y = screen
                .iter()
                .position(|line| line.contains("plot()"))
                .unwrap()
                + 1;
            // 64×48 px in the default 10×20 px cells.
            let (cols, rows) = (7, 3);
            for row in 0..rows {
                let line = &screen[y + row];
                let start = line.find("│ ").unwrap_or_else(|| panic!("{screen:#?}"));
                let x = line[..start].chars().count() as u16 + 2;
                let first = &app.screen()[(x, (y + row) as u16)];
                for col in 0..cols {
                    let cell = &app.screen()[(x + col as u16, (y + row) as u16)];
                    assert_eq!(
                        images::placeholder(row as u16, col as u16),
                        cell.symbol.to_string()
                    );
                    assert_eq!(first.fg, cell.fg);
                }
                assert_ne!(
                    images::placeholder(row as u16, cols as u16),
                    app.screen()[(x + cols as u16, (y + row) as u16)]
                        .symbol
                        .to_string()
                );
            }
            assert!(!screen.iter().any(|line| line.contains("<Figure>")));
            // The image was uploaded once (and drained when drawing).
            assert!(!app.editor.images.lock().is_empty());
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn images_fall_back_to_text() -> anyhow::Result<()> {
    use helix_view::editor::NotebookImages;

    let notebook = serde_json::json!({
        "cells": [{
            "cell_type": "code", "id": "plot", "metadata": {}, "execution_count": 1,
            "source": ["plot()"],
            "outputs": [{
                "output_type": "display_data", "metadata": {},
                "data": {"image/png": PLOT, "text/plain": ["<Figure>"]},
            }],
        }],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5,
    });
    let file = notebook_file(&notebook.to_string())?;
    let mut config = test_config();
    config.editor.notebook.images = NotebookImages::Never;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_file(file.path(), None)
        .build()?;
    test_key_sequence(
        &mut app,
        Some("<esc>"),
        Some(&|app| {
            assert!(screen_lines(app)
                .iter()
                .any(|line| line.ends_with("│ <Figure>")));
            assert!(app.editor.images.lock().is_empty());
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn folded_cells_keep_their_outputs() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let mut app = app(&file)?;
    test_key_sequences(
        &mut app,
        vec![
            // Fold the two lines of the `print` cell: its outputs go below the fold.
            (
                Some("/print\\('hi'\\)<ret>xxzf"),
                Some(&|app| {
                    let screen = screen_lines(app);
                    assert_eq!(
                        vec!["│ hi", "│ there", ""],
                        rows_after(&screen, "print('hi')⋯"),
                        "{screen:#?}"
                    );
                }),
            ),
            // A fold across two cells keeps the outputs of both, in order.
            (
                Some("zR9ggxxxxxxxzf"),
                Some(&|app| {
                    let screen = screen_lines(app);
                    assert_eq!(
                        vec!["│ array([0, 1, 2])", "│ hi", "│ there", ""],
                        rows_after(&screen, "import numpy as np⋯"),
                        "{screen:#?}"
                    );
                }),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn za_on_a_cell_marker_folds_the_cell_code() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let mut app = app(&file)?;
    test_key_sequence(
        &mut app,
        // The marker of the `print` cell.
        Some("/print\\('hi'\\)<ret>kza"),
        Some(&|app| {
            let screen = screen_lines(app);
            let marker = screen
                .iter()
                .position(|line| line.contains("[2]"))
                .expect("the marker is shown");
            assert!(screen[marker].contains('⋯'), "{screen:#?}");
            assert!(
                !screen.iter().any(|line| line.contains("print(")),
                "{screen:#?}"
            );
            // The outputs stay.
            assert_eq!("       │ hi", screen[marker + 1], "{screen:#?}");
            assert_eq!("       │ there", screen[marker + 2], "{screen:#?}");
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn zo_folds_cell_outputs_into_one_line_and_saves_it() -> anyhow::Result<()> {
    fn hidden_in_saved_file(file: &tempfile::NamedTempFile) -> serde_json::Value {
        let json = saved_json(file);
        let cell = json["cells"]
            .as_array()
            .unwrap()
            .iter()
            .find(|cell| cell["source"][0] == "print('hi')\n")
            .unwrap()
            .clone();
        cell["metadata"]["jupyter"]["outputs_hidden"].clone()
    }

    let file = notebook_file(SAMPLE)?;
    let mut app = app(&file)?;
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("/print\\('hi'\\)<ret>zO"),
                Some(&|app| {
                    let screen = screen_lines(app);
                    assert_eq!(
                        vec!["print('there')", "│ ⋯ 2 lines of output folded", ""],
                        rows_after(&screen, "print('hi')"),
                        "{screen:#?}"
                    );
                }),
            ),
            (
                Some(":w<ret>"),
                Some(&|_| assert_eq!(serde_json::json!(true), hidden_in_saved_file(&file))),
            ),
            // Unfolding gives back the file as it was.
            (
                Some("zO:w<ret>"),
                Some(&|_| assert_eq!(SAMPLE, std::fs::read_to_string(file.path()).unwrap())),
            ),
        ],
        false,
    )
    .await?;

    // A notebook saved with hidden outputs opens with them hidden.
    let mut json: serde_json::Value = serde_json::from_str(SAMPLE)?;
    for cell in json["cells"].as_array_mut().unwrap() {
        if cell["source"][0] == "print('hi')\n" {
            cell["metadata"]["jupyter"] = serde_json::json!({ "outputs_hidden": true });
        }
    }
    let file = notebook_file(&serde_json::to_string(&json)?)?;
    let reopened = self::app(&file)?;
    let doc = helix_view::doc!(reopened.editor);
    let notebook = doc.notebook.as_ref().unwrap();
    assert_eq!(
        1,
        notebook
            .cells()
            .iter()
            .filter(|cell| cell.outputs_hidden())
            .count()
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn zm_folds_every_cell() -> anyhow::Result<()> {
    let file = notebook_file(SAMPLE)?;
    let mut app = app(&file)?;
    test_key_sequence(
        &mut app,
        Some("zM"),
        Some(&|app| {
            let screen = screen_lines(app);
            for code in ["import numpy", "print('hi')", "1/0", "plot()"] {
                assert!(
                    !screen.iter().any(|line| line.contains(code)),
                    "{code}: {screen:#?}"
                );
            }
            // Outputs are kept.
            assert!(
                screen
                    .iter()
                    .any(|line| line.contains("│ array([0, 1, 2])")),
                "{screen:#?}"
            );
        }),
        false,
    )
    .await
}
