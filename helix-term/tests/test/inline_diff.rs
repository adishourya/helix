//! `space v d` (`toggle_inline_diff`): a hunk's removed lines on rows above it, its added lines
//! on a background.

use std::io::Write;

use helix_term::application::Application;
use helix_view::doc_mut;

use super::*;

/// What the file was: the price was `3.50` and there was no discount.
const BASE: &str = "item = \"notebook\"\nprice = 3.50\ntotal = price * count\n";
/// What it is now.
const NOW: &str = "item = \"notebook\"\nprice = 4.25\ndiscount = 0.1\ntotal = price * count\n";

fn app() -> anyhow::Result<(Application, tempfile::NamedTempFile)> {
    let mut file = tempfile::Builder::new().suffix(".txt").tempfile()?;
    file.write_all(NOW.as_bytes())?;
    file.flush()?;
    let mut app = AppBuilder::new()
        .with_config(test_config())
        .with_file(file.path(), None)
        .build()?;
    doc_mut!(app.editor).set_diff_base(BASE.as_bytes().to_vec());
    Ok((app, file))
}

/// The text of the rows (from the first column of text), and the background of each row's
/// first cell of text.
fn rows(app: &Application) -> Vec<(String, helix_view::graphics::Color)> {
    let (view, doc) = helix_view::current_ref!(app.editor);
    let x = view.inner_area(doc).x;
    let screen = app.screen();
    let lines = screen_lines(app);
    lines
        .iter()
        .enumerate()
        .take(6)
        .map(|(y, line)| {
            let text: String = line.chars().skip(x as usize).collect();
            (text, screen[(x, y as u16)].bg)
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn removed_lines_show_above_the_added_ones() -> anyhow::Result<()> {
    let (mut app, _file) = app()?;
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("<space>vd"),
                Some(&|app: &Application| {
                    let rows = rows(app);
                    let texts: Vec<&str> = rows.iter().map(|(text, _)| text.as_str()).collect();
                    assert_eq!(
                        vec![
                            "item = \"notebook\"",
                            "price = 3.50",
                            "price = 4.25",
                            "discount = 0.1",
                            "total = price * count",
                        ],
                        texts[..5].to_vec(),
                        "{rows:#?}"
                    );
                    let (plain, removed, added) = (rows[0].1, rows[1].1, rows[2].1);
                    assert_ne!(plain, removed, "{rows:#?}");
                    assert_ne!(plain, added, "{rows:#?}");
                    assert_ne!(removed, added, "{rows:#?}");
                    assert_eq!(added, rows[3].1, "{rows:#?}");
                    assert_eq!(plain, rows[4].1, "{rows:#?}");
                }),
            ),
            // and off again
            (
                Some("<space>vd"),
                Some(&|app: &Application| {
                    let rows = rows(app);
                    assert_eq!("price = 4.25", rows[1].0, "{rows:#?}");
                    assert_eq!(rows[0].1, rows[1].1, "{rows:#?}");
                }),
            ),
        ],
        false,
    )
    .await
}

/// 200 deleted lines are more rows than the screen has: the ones past its bottom aren't drawn
/// (they used to be drawn off the screen, and helix panicked).
#[tokio::test(flavor = "multi_thread")]
async fn removed_rows_past_the_bottom_are_cut_off() -> anyhow::Result<()> {
    let base: String = (1..=400).map(|n| format!("order_{n} = {n}\n")).collect();
    let now: String = (1..=400)
        .filter(|n| !(10..210).contains(n))
        .map(|n| format!("order_{n} = {n}\n"))
        .collect();
    let mut file = tempfile::Builder::new().suffix(".txt").tempfile()?;
    file.write_all(now.as_bytes())?;
    file.flush()?;
    let mut app = AppBuilder::new()
        .with_config(test_config())
        .with_file(file.path(), None)
        .build()?;
    doc_mut!(app.editor).set_diff_base(base.into_bytes());
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("<space>vd"),
                Some(&|app: &Application| {
                    let lines = screen_lines(app);
                    assert!(
                        lines.iter().any(|l| l.contains("order_10 = 10")),
                        "{lines:#?}"
                    );
                }),
            ),
            // down to the last line on the screen and past it
            (Some("8j"), None),
            (Some("jjjj"), None),
            (Some("40j"), None),
        ],
        false,
    )
    .await
}
