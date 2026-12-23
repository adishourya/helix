use std::cell::Cell;
use std::time::Duration;

use helix_term::application::Application;
use helix_view::editor::SmoothScroll;
use helix_view::view::ViewPosition;
use helix_view::{doc, view};

use super::*;

fn app(file: &tempfile::NamedTempFile, smooth_scroll: SmoothScroll) -> anyhow::Result<Application> {
    let mut config = test_config();
    config.editor.smooth_scroll = smooth_scroll;
    AppBuilder::new()
        .with_config(config)
        .with_file(file.path(), None)
        .build()
}

async fn view_offset_after(
    keys: &str,
    smooth_scroll: SmoothScroll,
) -> anyhow::Result<ViewPosition> {
    let file = temp_file_with_contents("line\n".repeat(500))?;
    let mut app = app(&file, smooth_scroll)?;
    let offset = Cell::new(ViewPosition::default());
    // Unlike the real event loop, tests don't draw a frame on startup. Animations start from
    // the last drawn frame, so draw one first.
    test_key_sequences(
        &mut app,
        vec![
            (Some("<esc>"), None),
            (
                Some(keys),
                Some(&|app| offset.set(doc!(app.editor).view_offset(view!(app.editor).id))),
            ),
        ],
        false,
    )
    .await?;
    Ok(offset.get())
}

#[tokio::test(flavor = "multi_thread")]
async fn animated_scroll_ends_where_instant_scroll_does() -> anyhow::Result<()> {
    // The second key arrives mid-animation and must start from the first one's target.
    for keys in ["<C-d>", "<C-d><C-d>", "<C-f><C-u>", "ge", "ge<C-b>"] {
        let instant = view_offset_after(keys, SmoothScroll::default()).await?;
        let animated = view_offset_after(
            keys,
            SmoothScroll {
                enable: true,
                // Shorter than the idle timeout, so the animation finishes before the check.
                duration: 50,
            },
        )
        .await?;
        assert_ne!(instant, ViewPosition::default(), "{keys} didn't scroll");
        assert_eq!(instant, animated, "{keys}");
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn animation_redraws_for_its_duration() -> anyhow::Result<()> {
    let instant = view_offset_after("ge", SmoothScroll::default()).await?;
    // In integration tests every redraw resets the idle timer, so the key sequence only
    // finishes once the animation has stopped requesting frames.
    let duration = Duration::from_millis(1000);
    let start = std::time::Instant::now();
    let animated = view_offset_after(
        "ge",
        SmoothScroll {
            enable: true,
            duration: duration.as_millis() as u64,
        },
    )
    .await?;
    assert!(start.elapsed() >= duration, "{:?}", start.elapsed());
    assert_eq!(instant, animated);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_that_slides_gets_told_what_scrolled() -> anyhow::Result<()> {
    let file = temp_file_with_contents("line\n".repeat(500))?;
    let mut app = app(
        &file,
        SmoothScroll {
            enable: true,
            duration: 150,
        },
    )?;
    app.editor.terminal_scroll_hints = true;
    // (hint expected, top line after C-d, half a view)
    let seen = std::cell::RefCell::new((String::new(), 0, 0));
    test_key_sequences(
        &mut app,
        vec![
            (Some("<esc>"), None),
            (
                Some("<C-d>"),
                Some(&|app| {
                    let (view, doc) = helix_view::current_ref!(app.editor);
                    let inner = view.inner_area(doc);
                    let half = inner.height as usize / 2;
                    let left = inner.x - view.gutter_offset(doc);
                    let text = doc.text().slice(..);
                    let top = text.char_to_line(doc.view_offset(view.id).anchor);
                    // One hint for the C-d: the gutter and text, moved up as far as the view
                    // did, over about the configured time (a bit less than half a view).
                    let expected = format!(
                        "\x1b]7701;{};{};{};{};{};",
                        inner.top(),
                        inner.bottom(),
                        left,
                        inner.right(),
                        top
                    );
                    *seen.borrow_mut() = (expected, top, half);
                }),
            ),
        ],
        false,
    )
    .await?;
    let raw = String::from_utf8(app.take_terminal_raw())?;
    let (expected, top, half) = seen.into_inner();
    assert!(raw.contains(&expected), "{raw:?} should have {expected:?}");
    assert_eq!(raw.matches("\x1b]7701;").count(), 1, "{raw:?}");
    // No row-by-row animation: the view was already where C-d takes it (half a view, less the
    // scrolloff).
    assert!(top > half - 10 && top <= half, "{top} {half}");
    let millis: u32 = raw[raw.find(&expected).unwrap() + expected.len()..]
        .split('\x07')
        .next()
        .unwrap()
        .parse()?;
    assert!((130..=150).contains(&millis), "{millis}");
    Ok(())
}

/// Behind a multiplexer the terminal's own answer about scroll hints comes after the device
/// attributes, once helix runs: it still turns them on.
#[cfg(not(windows))]
#[tokio::test(flavor = "multi_thread")]
async fn a_late_answer_turns_scroll_hints_on() -> anyhow::Result<()> {
    use termina::escape::csi;
    use termina::event::Event;
    use tokio_stream::wrappers::UnboundedReceiverStream;

    let file = temp_file_with_contents("line\n".repeat(500))?;
    let mut app = app(&file, SmoothScroll::default())?;
    assert!(!app.editor.terminal_scroll_hints);

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tx.send(Ok(Event::Csi(csi::Csi::Mode(
        csi::Mode::ReportDecPrivateMode {
            mode: csi::DecPrivateMode::Unspecified(7701),
            setting: csi::DecModeSetting::Reset,
        },
    ))))?;
    app.event_loop_until_idle(&mut UnboundedReceiverStream::new(rx))
        .await;
    assert!(app.editor.terminal_scroll_hints);
    Ok(())
}
