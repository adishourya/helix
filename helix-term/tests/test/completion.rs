use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn forward_delete_closes_completion() -> anyhow::Result<()> {
    // Path completion offers `alpha.txt` for `./al`.
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("alpha.txt"), "")?;
    let file = dir.path().join("doc.txt");
    std::fs::write(&file, "./alXYZ\n")?;
    let mut app = AppBuilder::new().with_file(&file, None).build()?;
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("4li<C-x>"),
                Some(&|app| assert!(app.editor.last_completion.is_some())),
            ),
            (
                Some("<del>"),
                Some(&|app| {
                    assert!(app.editor.last_completion.is_none());
                    assert_eq!(helix_view::doc!(app.editor).text(), "./alYZ\n");
                }),
            ),
        ],
        false,
    )
    .await
}

/// Right accepts the best match with nothing highlighted, and the highlighted item otherwise.
/// The cursor ends up after it.
async fn right_accepts(highlight: bool) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("alpha.txt"), "")?;
    let file = dir.path().join("doc.txt");
    std::fs::write(&file, "./al)\n")?;
    let mut app = AppBuilder::new().with_file(&file, None).build()?;
    let mut steps: Vec<(
        Option<&str>,
        Option<&dyn Fn(&helix_term::application::Application)>,
    )> = vec![(
        Some("4li<C-x>"),
        Some(&|app| assert!(app.editor.last_completion.is_some())),
    )];
    if highlight {
        steps.push((Some("<tab>"), None));
    }
    steps.push((
        Some("<right>"),
        Some(&|app| assert_eq!(helix_view::doc!(app.editor).text(), "./alpha.txt)\n")),
    ));
    steps.push((
        Some("!"),
        Some(&|app| assert_eq!(helix_view::doc!(app.editor).text(), "./alpha.txt!)\n")),
    ));
    test_key_sequences(&mut app, steps, false).await
}

#[tokio::test(flavor = "multi_thread")]
async fn right_accepts_the_best_completion() -> anyhow::Result<()> {
    right_accepts(false).await
}

#[tokio::test(flavor = "multi_thread")]
async fn right_accepts_the_highlighted_completion() -> anyhow::Result<()> {
    right_accepts(true).await
}

/// After a fully typed word, right moves the cursor.
#[tokio::test(flavor = "multi_thread")]
async fn right_moves_after_a_typed_out_completion() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("alpha"), "")?;
    let file = dir.path().join("doc.txt");
    std::fs::write(&file, "./alpha)\n")?;
    let mut app = AppBuilder::new().with_file(&file, None).build()?;
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("7li<C-x>"),
                Some(&|app| assert!(app.editor.last_completion.is_some())),
            ),
            (
                Some("<right>!"),
                Some(&|app| assert_eq!(helix_view::doc!(app.editor).text(), "./alpha)!\n")),
            ),
        ],
        false,
    )
    .await
}
