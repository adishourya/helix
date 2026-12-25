//! `editor.confirm-quit`: a card asks before helix quits; `:q!` doesn't ask.

use std::io::Write;

use helix_term::application::Application;

use super::*;

fn app(contents: &str) -> anyhow::Result<(Application, tempfile::NamedTempFile)> {
    let mut file = tempfile::Builder::new().suffix(".txt").tempfile()?;
    file.write_all(contents.as_bytes())?;
    file.flush()?;
    let mut config = test_config();
    config.editor.confirm_quit = true;
    let app = AppBuilder::new()
        .with_config(config)
        .with_file(file.path(), None)
        .build()?;
    Ok((app, file))
}

fn shows(app: &Application, text: &str) -> bool {
    screen_lines(app).iter().any(|line| line.contains(text))
}

#[tokio::test(flavor = "multi_thread")]
async fn quitting_asks_and_no_stays() -> anyhow::Result<()> {
    let (mut app, _file) = app("groceries\n")?;
    test_key_sequences(
        &mut app,
        vec![
            (
                Some(":q<ret>"),
                Some(&|app: &Application| {
                    assert!(shows(app, "Quit helix?"), "{:#?}", screen_lines(app));
                    assert!(shows(app, " y  Quit"), "{:#?}", screen_lines(app));
                }),
            ),
            (
                Some("n"),
                Some(&|app: &Application| {
                    assert!(!shows(app, "Quit helix?"), "{:#?}", screen_lines(app));
                    assert!(!app.editor.tree.is_empty());
                }),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn yes_quits() -> anyhow::Result<()> {
    let (mut app, _file) = app("groceries\n")?;
    // The card comes up on the next turn of the event loop, as for a person typing.
    test_key_sequences(
        &mut app,
        vec![(Some(":q<ret>"), None), (Some("y"), None)],
        true,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn force_quit_does_not_ask() -> anyhow::Result<()> {
    let (mut app, _file) = app("groceries\n")?;
    test_key_sequence(&mut app, Some(":q!<ret>"), None, true).await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_card_names_unsaved_buffers() -> anyhow::Result<()> {
    let (mut app, _file) = app("groceries\n")?;
    test_key_sequence(
        &mut app,
        Some("ieggs <esc>:qa<ret>"),
        Some(&|app| {
            assert!(
                shows(app, "1 buffer isn't saved:"),
                "{:#?}",
                screen_lines(app)
            );
            assert!(
                shows(app, " w  Save all and quit"),
                "{:#?}",
                screen_lines(app)
            );
            assert!(
                shows(app, " d  Quit without saving"),
                "{:#?}",
                screen_lines(app)
            );
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_one_of_two_windows_does_not_ask() -> anyhow::Result<()> {
    let (mut app, _file) = app("groceries\n")?;
    test_key_sequence(
        &mut app,
        Some(":vsplit<ret>:q<ret>"),
        Some(&|app| {
            assert!(!shows(app, "Quit helix?"), "{:#?}", screen_lines(app));
            assert_eq!(1, app.editor.tree.views().count());
        }),
        false,
    )
    .await
}
