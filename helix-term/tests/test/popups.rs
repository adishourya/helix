use helix_term::application::Application;
use helix_view::graphics::Modifier;

use super::*;

/// The rows of the screen with the selection accent at their start, as (row, column).
fn accents(app: &Application) -> Vec<(u16, u16)> {
    let screen = app.screen();
    let area = screen.area;
    (area.top()..area.bottom())
        .flat_map(|y| (area.left()..area.right()).map(move |x| (y, x)))
        .filter(|&(y, x)| screen[(x, y)].symbol.as_str() == helix_term::ui::frame::ACCENT)
        .collect()
}

fn app(popup: helix_view::editor::PopupConfig) -> anyhow::Result<Application> {
    let mut config = test_config();
    config.editor.popup = popup;
    AppBuilder::new()
        .with_config(config)
        .with_input_text("#[h|]#ello\n")
        .build()
}

#[tokio::test(flavor = "multi_thread")]
async fn picker_selection_bar_and_shadow() -> anyhow::Result<()> {
    let mut app = app(Default::default())?;
    test_key_sequence(
        &mut app,
        Some("<space>?"),
        Some(&|app| {
            let lines = screen_lines(app);
            let screen = app.screen();
            // One selected row, marked at the left edge of the list.
            let accents = accents(app);
            assert_eq!(1, accents.len(), "{lines:#?}");
            let (row, x) = accents[0];
            assert!(!lines[row as usize].contains(" > "), "{lines:#?}");

            // The bar spans the row up to the picker's right border.
            let bar = screen[(x + 1, row)].bg;
            let border = (x + 1..screen.area.right())
                .find(|&col| screen[(col, row)].symbol.as_str() == "│")
                .expect("the picker has a right border");
            assert!((x + 1..border).all(|col| screen[(col, row)].bg == bar));
            assert_ne!(bar, screen[(x + 1, row + 1)].bg, "only the selected row");

            // The shadow: the row below the picker's bottom border, from its second column.
            // (On this narrow screen the picker is as wide as the screen, so there is no
            // room for the shadow on its right.)
            let bottom = (row..screen.area.bottom())
                .find(|&y| screen[(0, y)].symbol.as_str() == "└")
                .expect("the picker has a bottom border");
            let shadow = &screen[(5, bottom + 1)];
            let background = app
                .editor
                .theme
                .get("ui.background")
                .bg
                .unwrap_or(helix_view::graphics::Color::Reset);
            let darker = shadow.modifier.contains(Modifier::DIM) || shadow.bg != background;
            assert!(!screen[(0, bottom + 1)].modifier.contains(Modifier::DIM));
            assert!(darker, "{lines:#?}");
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn picker_without_accent_keeps_the_arrow() -> anyhow::Result<()> {
    let mut app = app(helix_view::editor::PopupConfig {
        shadow: false,
        selection_accent: false,
    })?;
    test_key_sequence(
        &mut app,
        Some("<space>?"),
        Some(&|app| {
            let lines = screen_lines(app);
            assert!(accents(app).is_empty(), "{lines:#?}");
            assert!(lines.iter().any(|line| line.contains(" > ")), "{lines:#?}");
        }),
        false,
    )
    .await
}
