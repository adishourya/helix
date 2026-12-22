use std::io::Write;

use helix_view::{
    current_ref,
    editor::{BufferLine, GutterConfig, GutterType, SeparatorsConfig},
    graphics::UnderlineStyle,
};

use super::*;

fn config(bufferline_line: bool, layout: Vec<GutterType>) -> helix_term::config::Config {
    let mut config = test_config();
    config.editor.bufferline = BufferLine::Always;
    config.editor.gutters = GutterConfig {
        layout,
        ..Default::default()
    };
    config.editor.separators = SeparatorsConfig {
        bufferline: bufferline_line,
    };
    config
}

struct Screen {
    lines: Vec<String>,
    /// Whether each cell of the first row is underlined.
    underlined: Vec<bool>,
    text_x: u16,
    text_y: u16,
}

async fn screen(config: helix_term::config::Config) -> anyhow::Result<Screen> {
    let mut file = tempfile::Builder::new().suffix(".txt").tempfile()?;
    file.write_all(b"first\nsecond\n")?;
    file.flush()?;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_file(file.path(), None)
        .build()?;
    let result = std::cell::RefCell::new(None);
    test_key_sequence(
        &mut app,
        None,
        Some(&|app| {
            let (view, doc) = current_ref!(app.editor);
            let inner = view.inner_area(doc);
            let screen = app.screen();
            let underlined = (0..screen.area.width)
                .map(|x| screen[(x, 0)].underline_style == UnderlineStyle::Line)
                .collect();
            *result.borrow_mut() = Some(Screen {
                lines: screen_lines(app),
                underlined,
                text_x: inner.x,
                text_y: inner.y,
            });
        }),
        false,
    )
    .await?;
    Ok(result.into_inner().unwrap())
}

fn char_at(line: &str, x: u16) -> Option<char> {
    line.chars().nth(x as usize)
}

const PLAIN: [GutterType; 3] = [
    GutterType::Diff,
    GutterType::LineNumbers,
    GutterType::Spacer,
];

#[tokio::test(flavor = "multi_thread")]
async fn off_by_default() -> anyhow::Result<()> {
    let s = screen(config(false, PLAIN.to_vec())).await?;
    assert_eq!(s.text_y, 1);
    assert!(s.underlined.iter().all(|u| !u));
    assert!(
        s.lines.iter().all(|line| !line.contains('│')),
        "{:#?}",
        s.lines
    );
    assert_eq!(char_at(&s.lines[1], s.text_x), Some('f'));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn bufferline_is_underlined_without_taking_a_row() -> anyhow::Result<()> {
    let s = screen(config(true, PLAIN.to_vec())).await?;
    // The text still starts right under the bufferline.
    assert_eq!(s.text_y, 1);
    assert!(s.underlined.iter().all(|u| *u), "{:?}", s.underlined);
    assert_eq!(char_at(&s.lines[1], s.text_x), Some('f'));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn gutter_line_sits_where_the_layout_puts_it() -> anyhow::Result<()> {
    let layout = vec![
        GutterType::Diff,
        GutterType::LineNumbers,
        GutterType::GutterLine,
        GutterType::Spacer,
    ];
    let s = screen(config(false, layout)).await?;
    // │ then the spacer, then the text: on the file's lines and the rows past its end.
    for row in [1, 2, 10, 40] {
        let line = &s.lines[row];
        assert_eq!(
            char_at(line, s.text_x - 2),
            Some('│'),
            "row {row}: {line:?}"
        );
    }
    assert_eq!(char_at(&s.lines[1], s.text_x - 1), Some(' '));
    assert_eq!(char_at(&s.lines[1], s.text_x), Some('f'));
    Ok(())
}
