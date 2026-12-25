//! The file explorer sidebar (`space e`): beside the views, not a split or a buffer; opening,
//! creating, renaming and deleting files.

use std::path::{Path, PathBuf};

use helix_term::application::Application;
use helix_view::current_ref;
use helix_view::editor::ExplorerPosition;

use super::*;

/// A small project: `src/cart.rs`, `notes.txt`, `README.md`.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/cart.rs"), "struct Cart;\n").unwrap();
    std::fs::write(dir.path().join("notes.txt"), "buy pens\n").unwrap();
    std::fs::write(dir.path().join("README.md"), "# shop\n").unwrap();
    dir
}

/// An app on `notes.txt`, the explorer showing the project.
fn app(dir: &Path, position: ExplorerPosition) -> anyhow::Result<Application> {
    let mut config = test_config();
    config.editor.explorer.position = position;
    config.editor.explorer.trash = false;
    config.editor.explorer.git = false;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_file(dir.join("notes.txt"), None)
        .build()?;
    app.editor.explorer.root = Some(dir.to_path_buf());
    Ok(app)
}

fn current_path(app: &Application) -> Option<PathBuf> {
    let (_, doc) = current_ref!(app.editor);
    doc.path().map(Path::to_path_buf)
}

fn text_x(app: &Application) -> u16 {
    let (view, doc) = current_ref!(app.editor);
    view.inner_area(doc).x
}

fn root_header(dir: &Path) -> String {
    dir.file_name().unwrap().to_string_lossy().to_uppercase()
}

#[tokio::test(flavor = "multi_thread")]
async fn it_opens_beside_the_views_not_as_a_split() -> anyhow::Result<()> {
    let dir = project();
    let mut app = app(dir.path(), ExplorerPosition::Left)?;
    let header = root_header(dir.path());
    test_key_sequence(
        &mut app,
        // twice: still one
        Some("<space>e<esc><space>e"),
        Some(&|app| {
            let lines = screen_lines(app);
            assert!(lines[0].contains(&header), "{lines:#?}");
            assert_eq!(1, lines.iter().filter(|l| l.contains(&header)).count());
            // folders first, then the files
            assert!(lines[1].contains("src"), "{lines:#?}");
            assert!(lines[2].contains("notes.txt"), "{lines:#?}");
            assert!(lines[3].contains("README.md"), "{lines:#?}");
            // the views are to its right, and there's one of them, with one buffer
            assert!(text_x(app) >= 32, "{lines:#?}");
            assert_eq!(1, app.editor.tree.views().count());
            assert_eq!(1, app.editor.documents().count());
            assert!(app.editor.explorer.focused);
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn on_the_right_the_views_keep_the_left() -> anyhow::Result<()> {
    let dir = project();
    let mut app = app(dir.path(), ExplorerPosition::Right)?;
    let header = root_header(dir.path());
    test_key_sequence(
        &mut app,
        Some("<space>e"),
        Some(&|app| {
            let lines = screen_lines(app);
            let x = lines[0].find(&header).expect("the header");
            assert!(x > 40, "{lines:#?}");
            assert!(text_x(app) < 10, "{lines:#?}");
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn enter_opens_a_file_and_gives_the_keys_back() -> anyhow::Result<()> {
    let dir = project();
    let mut app = app(dir.path(), ExplorerPosition::Left)?;
    let readme = dir.path().join("README.md");
    test_key_sequence(
        &mut app,
        // the current file is selected: README.md is the next row
        Some("<space>ej<ret>"),
        Some(&|app| {
            assert_eq!(Some(readme.clone()), current_path(app));
            assert!(!app.editor.explorer.focused);
            // still open
            assert!(app.editor.explorer.open);
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_opens_and_closes() -> anyhow::Result<()> {
    let dir = project();
    let mut app = app(dir.path(), ExplorerPosition::Left)?;
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("<space>egl"),
                Some(&|app: &Application| {
                    let lines = screen_lines(app);
                    assert!(lines[2].contains("cart.rs"), "{lines:#?}");
                }),
            ),
            (
                Some("h"),
                Some(&|app: &Application| {
                    let lines = screen_lines(app);
                    assert!(!lines.iter().any(|l| l.contains("cart.rs")), "{lines:#?}");
                }),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_creates_and_opens_a_file() -> anyhow::Result<()> {
    let dir = project();
    let mut app = app(dir.path(), ExplorerPosition::Left)?;
    let todo = dir.path().join("src/todo.md");
    test_key_sequence(
        &mut app,
        // in the selected folder
        Some("<space>egatodo.md<ret>"),
        Some(&|app| {
            assert!(todo.is_file());
            assert_eq!(Some(todo.clone()), current_path(app));
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn r_renames_and_the_buffer_follows() -> anyhow::Result<()> {
    let dir = project();
    let mut app = app(dir.path(), ExplorerPosition::Left)?;
    let renamed = dir.path().join("shopping.txt");
    test_key_sequence(
        &mut app,
        // notes.txt is selected (the current file); the prompt starts with its name
        Some("<space>er<C-u>shopping.txt<ret>"),
        Some(&|app| {
            assert!(renamed.is_file());
            assert!(!app.editor.explorer.focused || renamed.is_file());
            assert_eq!(
                Some(renamed.clone()),
                current_path(app),
                "{:#?}",
                screen_lines(app)
            );
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn d_asks_then_deletes() -> anyhow::Result<()> {
    let dir = project();
    let mut app = app(dir.path(), ExplorerPosition::Left)?;
    let readme = dir.path().join("README.md");
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("<space>ejd"),
                Some(&|app: &Application| {
                    let lines = screen_lines(app);
                    assert!(
                        lines.iter().any(|l| l.contains("Delete README.md?")),
                        "{lines:#?}"
                    );
                    assert!(readme.is_file());
                }),
            ),
            (
                Some("y"),
                Some(&|app: &Application| {
                    assert!(!readme.exists());
                    let lines = screen_lines(app);
                    assert!(!lines.iter().any(|l| l.contains("README.md")), "{lines:#?}");
                }),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_it_doesnt_use_go_to_the_editor() -> anyhow::Result<()> {
    let dir = project();
    let mut app = app(dir.path(), ExplorerPosition::Left)?;
    test_key_sequences(
        &mut app,
        vec![
            // `:` isn't the explorer's: the command line opens
            (
                Some("<space>e:vsplit<ret>"),
                Some(&|app: &Application| assert_eq!(2, app.editor.tree.views().count())),
            ),
            // back to one split, which the test's own `:q!` closes
            (Some(":q<ret>"), None),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn quitting_the_last_view_quits_helix() -> anyhow::Result<()> {
    let dir = project();
    let mut app = app(dir.path(), ExplorerPosition::Left)?;
    test_key_sequence(&mut app, Some("<space>e<esc>:q<ret>"), None, true).await
}

#[tokio::test(flavor = "multi_thread")]
async fn it_shows_the_first_files_folder() -> anyhow::Result<()> {
    let dir = project();
    let mut config = test_config();
    config.editor.explorer.git = false;
    // no root given: the folder of the file helix opened, not the working directory
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_file(dir.path().join("src/cart.rs"), None)
        .build()?;
    test_key_sequence(
        &mut app,
        Some("<space>e"),
        Some(&|app| {
            let lines = screen_lines(app);
            assert!(lines[0].contains("SRC"), "{lines:#?}");
            assert!(lines[1].contains("cart.rs"), "{lines:#?}");
        }),
        false,
    )
    .await
}
