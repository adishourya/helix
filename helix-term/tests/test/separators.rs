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
    screen_after(config, ".txt", "first\nsecond\n", None).await
}

async fn screen_after(
    config: helix_term::config::Config,
    suffix: &str,
    contents: &str,
    keys: Option<&str>,
) -> anyhow::Result<Screen> {
    let mut file = tempfile::Builder::new().suffix(suffix).tempfile()?;
    file.write_all(contents.as_bytes())?;
    file.flush()?;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_file(file.path(), None)
        .build()?;
    let result = std::cell::RefCell::new(None);
    test_key_sequence(
        &mut app,
        keys,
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

#[tokio::test(flavor = "multi_thread")]
async fn the_fold_gutter_is_blank_until_something_is_folded() -> anyhow::Result<()> {
    let layout = vec![
        GutterType::Diff,
        GutterType::LineNumbers,
        GutterType::Spacer,
        GutterType::GutterLine,
        GutterType::Fold,
    ];
    let text = "fn a() {\n    x\n    y\n}\nfn z() {}\n";
    // Nothing folded: `fn a() {` starts a foldable block, but the column stays blank.
    let s = screen_after(config(false, layout.clone()), ".rs", text, None).await?;
    assert_eq!(
        char_at(&s.lines[1], s.text_x - 2),
        Some('│'),
        "{:?}",
        s.lines[1]
    );
    assert_eq!(
        char_at(&s.lines[1], s.text_x - 1),
        Some(' '),
        "{:?}",
        s.lines[1]
    );
    // Fold `fn a() {`: the line after it is then `z`.
    let s = screen_after(config(false, layout), ".rs", text, Some("za")).await?;
    assert_eq!(
        char_at(&s.lines[1], s.text_x - 2),
        Some('│'),
        "{:?}",
        s.lines[1]
    );
    assert_eq!(
        char_at(&s.lines[1], s.text_x - 1),
        Some('›'),
        "{:?}",
        s.lines[1]
    );
    assert!(s.lines[1][..].contains("fn a()"), "{:?}", s.lines[1]);
    // The next line is the one after the fold, unmarked.
    assert!(s.lines[2].contains("fn z()"), "{:?}", s.lines[2]);
    assert_eq!(char_at(&s.lines[2], s.text_x - 1), Some(' '));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn bufferline_info_on_the_right() -> anyhow::Result<()> {
    use helix_view::editor::BufferlineInfo;
    let mut config = config(false, PLAIN.to_vec());
    config.editor.bufferline_info = vec![
        BufferlineInfo::Search,
        BufferlineInfo::Fps,
        BufferlineInfo::Size,
    ];
    let s = screen(config).await?;
    let bufferline = &s.lines[0];
    // The file is "first\nsecond\n": 13 bytes.
    assert!(bufferline.ends_with(" fps · 13 B"), "{bufferline:?}");
    assert!(bufferline.contains(" search · "), "{bufferline:?}");
    // The file's own tab is still there, on the left.
    assert!(
        bufferline.trim_start().starts_with(".tmp"),
        "{bufferline:?}"
    );
    Ok(())
}

#[cfg(not(windows))]
#[tokio::test(flavor = "multi_thread")]
async fn clicking_search_runs_the_open_buffers_search() -> anyhow::Result<()> {
    use helix_view::{editor::Action, editor::BufferlineInfo, input::parse_macro};
    use termina::event::{Event, KeyEvent, Modifiers, MouseButton, MouseEvent, MouseEventKind};
    use tokio_stream::wrappers::UnboundedReceiverStream;

    let mut first = tempfile::Builder::new().suffix(".txt").tempfile()?;
    first.write_all(b"nothing here\n")?;
    let mut second = tempfile::Builder::new().suffix(".txt").tempfile()?;
    second.write_all(b"one\ntwo\nthe needle_word line\n")?;
    let mut config = config(false, PLAIN.to_vec());
    config.editor.bufferline_info = vec![BufferlineInfo::Search, BufferlineInfo::Size];
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_file(first.path(), None)
        .build()?;
    app.editor.open(second.path(), Action::Load)?;

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut events = UnboundedReceiverStream::new(rx);
    let send_keys = |keys: &str| -> anyhow::Result<()> {
        for key in parse_macro(keys)? {
            tx.send(Ok(Event::Key(KeyEvent::from(key))))?;
        }
        Ok(())
    };
    // A first frame, to have the bufferline drawn.
    send_keys("<esc>")?;
    app.event_loop_until_idle(&mut events).await;
    let bufferline: Vec<char> = screen_lines(&app)[0].chars().collect();
    let column = bufferline
        .windows(6)
        .position(|w| w.iter().collect::<String>() == "search")
        .expect("search in the bufferline") as u16;

    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        tx.send(Ok(Event::Mouse(MouseEvent {
            kind,
            column: column + 2,
            row: 0,
            modifiers: Modifiers::NONE,
        })))?;
    }
    app.event_loop_until_idle(&mut events).await;
    // The second entry: open buffers. Then search for the word and go to it.
    send_keys("<down><ret>")?;
    app.event_loop_until_idle(&mut events).await;
    send_keys("needle_word")?;
    app.event_loop_until_idle(&mut events).await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    app.event_loop_until_idle(&mut events).await;
    send_keys("<ret>")?;
    app.event_loop_until_idle(&mut events).await;

    let (view, doc) = current_ref!(app.editor);
    assert_eq!(
        doc.path(),
        Some(helix_stdx::path::canonicalize(second.path()).as_path())
    );
    let text = doc.text().slice(..);
    assert_eq!(doc.selection(view.id).primary().cursor_line(text), 2);
    Ok(())
}

#[cfg(not(windows))]
#[tokio::test(flavor = "multi_thread")]
async fn tabs_share_the_bufferline_and_switch_on_click() -> anyhow::Result<()> {
    use helix_view::{editor::Action, editor::BufferlineInfo, input::parse_macro};
    use termina::event::{Event, KeyEvent, Modifiers, MouseButton, MouseEvent, MouseEventKind};
    use tokio_stream::wrappers::UnboundedReceiverStream;

    let mut first = tempfile::Builder::new().suffix(".txt").tempfile()?;
    first.write_all(b"one\n")?;
    let mut second = tempfile::Builder::new().suffix(".txt").tempfile()?;
    second.write_all(b"two\n")?;
    let mut config = config(true, PLAIN.to_vec());
    config.editor.bufferline_tabs = true;
    config.editor.bufferline_info = vec![BufferlineInfo::Size];
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_file(first.path(), None)
        .build()?;
    app.editor.open(second.path(), Action::Load)?;
    let name = |file: &tempfile::NamedTempFile| {
        file.path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    };
    let (first_name, second_name) = (name(&first), name(&second));

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut events = UnboundedReceiverStream::new(rx);
    tx.send(Ok(Event::Key(KeyEvent::from(parse_macro("<esc>")?[0]))))?;
    app.event_loop_until_idle(&mut events).await;

    // Two tabs share the width left of `4 B`: each name sits in the middle of its half.
    let bufferline: Vec<char> = screen_lines(&app)[0].chars().collect();
    let text: String = bufferline.iter().collect();
    assert!(text.trim_end().ends_with("4 B"), "{text:?}");
    let info_left = text.rfind("4 B").unwrap() as u16 - 1;
    let find = |needle: &str| {
        let needle: Vec<char> = needle.chars().collect();
        bufferline
            .windows(needle.len())
            .position(|w| w == needle.as_slice())
            .unwrap_or_else(|| panic!("{needle:?} in {text:?}")) as u16
    };
    let (a, b) = (find(&first_name), find(&second_name));
    let half = info_left / 2;
    let centre = |start: u16, len: usize, from: u16, to: u16| {
        let middle = start + len as u16 / 2;
        let tab_middle = (from + to) / 2;
        assert!(
            middle.abs_diff(tab_middle) <= 1,
            "{middle} vs {tab_middle} in {text:?}"
        );
    };
    centre(a, first_name.len(), 0, half);
    centre(b, second_name.len(), half, info_left);
    // The active tab (the first file: the second was only loaded) has no underline; the
    // other one has.
    let screen = app.screen();
    let underlined = |x: u16| screen[(x, 0)].underline_style == UnderlineStyle::Line;
    assert!(!underlined(a), "{text:?}");
    assert!(underlined(b), "{text:?}");

    // Clicking the second tab, away from its name, switches to it.
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        tx.send(Ok(Event::Mouse(MouseEvent {
            kind,
            column: info_left - 2,
            row: 0,
            modifiers: Modifiers::NONE,
        })))?;
    }
    app.event_loop_until_idle(&mut events).await;
    let (_, doc) = current_ref!(app.editor);
    assert_eq!(
        doc.path(),
        Some(helix_stdx::path::canonicalize(second.path()).as_path())
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn fold_and_ghost_line_markers_are_configurable() -> anyhow::Result<()> {
    use helix_view::editor::Marker;
    let layout = vec![
        GutterType::LineNumbers,
        GutterType::GutterLine,
        GutterType::Fold,
    ];
    let mut config = config(false, layout);
    config.editor.fold_marker = Some(Marker::try_from("+".to_string()).unwrap());
    config.editor.ghost_linenr_marker = Marker::try_from(" ".to_string()).unwrap();
    let text = "fn a() {\n    x\n}\nfn z() {}\n";
    let s = screen_after(config, ".rs", text, Some("za")).await?;
    // Folded `fn a() {` on the first row, `fn z` on the second, then the ghost line.
    assert_eq!(
        char_at(&s.lines[1], s.text_x - 1),
        Some('+'),
        "{:?}",
        s.lines[1]
    );
    assert!(s.lines[2].contains("fn z()"), "{:?}", s.lines[2]);
    assert!(!s.lines[3].contains('~'), "{:?}", s.lines[3]);
    // Markers are one column: anything else is a config error.
    for bad in ["", "ab", "界"] {
        assert!(Marker::try_from(bad.to_string()).is_err(), "{bad:?}");
    }
    Ok(())
}
