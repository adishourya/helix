//! The file explorer sidebar (`space e`): yazi in a terminal beside the views, not a split or
//! a buffer. Here a little shell script stands in for yazi and does what matters to helix: it
//! draws, takes keys, opens files the way yazi does (with `$EDITOR`), and quits.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[cfg(windows)]
use crossterm::event::{Event, KeyEvent};
use helix_term::application::Application;
use helix_view::current_ref;
use helix_view::editor::ExplorerPosition;
use helix_view::input::parse_macro;
#[cfg(not(windows))]
use termina::event::{Event, KeyEvent};
use tokio::sync::mpsc::UnboundedSender;
use tokio_stream::wrappers::UnboundedReceiverStream;

use super::*;

/// What stands in for yazi: it shows its folder and the keys it gets; `o` opens
/// `src/cart.rs` with `$EDITOR`, `q` quits.
const FAKE_YAZI: &str = r#"#!/bin/sh
cd "$1"
printf 'yazi in %s\r\n' "$(basename "$PWD")"
stty raw -echo
while c=$(dd bs=1 count=1 2>/dev/null); do
  case "$c" in
    o) "$EDITOR" src/cart.rs ;;
    q) exit 0 ;;
    *) printf 'got %s\r\n' "$c" ;;
  esac
done
"#;

/// A small project: `src/cart.rs`, `notes.txt`, and the stand-in yazi in `bin/`.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/cart.rs"), "struct Cart;\n").unwrap();
    std::fs::write(dir.path().join("notes.txt"), "buy pens\n").unwrap();
    std::fs::create_dir(dir.path().join("bin")).unwrap();
    std::fs::write(dir.path().join("bin/yazi"), FAKE_YAZI).unwrap();
    dir
}

fn fake_yazi(dir: &Path) -> Vec<String> {
    vec![
        "sh".into(),
        dir.join("bin/yazi").to_string_lossy().into_owned(),
    ]
}

/// helix on `file`, its explorer running `command`.
struct Run {
    app: Application,
    keys: UnboundedSender<std::io::Result<Event>>,
    events: UnboundedReceiverStream<std::io::Result<Event>>,
}

impl Run {
    fn new(dir: &Path, file: &str, position: ExplorerPosition) -> anyhow::Result<Self> {
        Self::with(dir, file, position, fake_yazi(dir))
    }

    fn with(
        dir: &Path,
        file: &str,
        position: ExplorerPosition,
        command: Vec<String>,
    ) -> anyhow::Result<Self> {
        let mut config = test_config();
        config.editor.explorer.position = position;
        config.editor.explorer.command = command;
        let app = AppBuilder::new()
            .with_config(config)
            .with_file(dir.join(file), None)
            .build()?;
        let (keys, rx) = tokio::sync::mpsc::unbounded_channel();
        Ok(Self {
            app,
            keys,
            events: UnboundedReceiverStream::new(rx),
        })
    }

    /// Presses `keys` and lets helix handle them. Whether helix is still running.
    async fn press(&mut self, keys: &str) -> anyhow::Result<bool> {
        for key in parse_macro(keys)? {
            self.keys.send(Ok(Event::Key(KeyEvent::from(key))))?;
        }
        Ok(self.app.event_loop_until_idle(&mut self.events).await)
    }

    /// Lets helix run until `done` (the stand-in runs on its own), for at most 5 s.
    async fn until(&mut self, what: &str, done: impl Fn(&Application) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            // Idle again soon: after the first idle helix waits for keys.
            self.app.editor.reset_idle_timer();
            self.app.event_loop_until_idle(&mut self.events).await;
            if done(&self.app) {
                return;
            }
            if Instant::now() > deadline {
                panic!(
                    "never {what}; the screen:\n{}",
                    screen_lines(&self.app).join("\n")
                );
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn close(mut self) -> anyhow::Result<()> {
        let errors = self.app.close().await;
        anyhow::ensure!(errors.is_empty(), "closing: {errors:?}");
        Ok(())
    }
}

fn shows(app: &Application, text: &str) -> bool {
    screen_lines(app).iter().any(|line| line.contains(text))
}

fn current_path(app: &Application) -> Option<PathBuf> {
    let (_, doc) = current_ref!(app.editor);
    doc.path().map(Path::to_path_buf)
}

fn text_x(app: &Application) -> u16 {
    let (view, doc) = current_ref!(app.editor);
    view.inner_area(doc).x
}

#[tokio::test(flavor = "multi_thread")]
async fn it_opens_beside_the_views_not_as_a_split() -> anyhow::Result<()> {
    let dir = project();
    let mut run = Run::new(dir.path(), "notes.txt", ExplorerPosition::Left)?;
    let before = text_x(&run.app);
    run.press("<space>e").await?;
    run.until("showed yazi", |app| shows(app, "yazi in ")).await;
    let lines = screen_lines(&run.app);
    let width = run.app.editor.config().explorer.width;
    // yazi on the left, the line beside it, the text after it
    assert!(lines[0].starts_with("yazi in "), "{:?}", lines[0]);
    assert_eq!(Some('│'), lines[0].chars().nth(width as usize - 1));
    assert!(lines
        .iter()
        .any(|line| line.contains("│") && line.contains("buy pens")));
    assert_eq!(1, run.app.editor.tree.views().count());
    assert_eq!(before + width, text_x(&run.app));
    assert!(run.app.editor.explorer.focused);
    run.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn on_the_right_the_views_keep_the_left() -> anyhow::Result<()> {
    let dir = project();
    let mut run = Run::new(dir.path(), "notes.txt", ExplorerPosition::Right)?;
    let before = text_x(&run.app);
    run.press("<space>e").await?;
    run.until("showed yazi", |app| shows(app, "yazi in ")).await;
    assert_eq!(before, text_x(&run.app));
    let line = &screen_lines(&run.app)[0];
    let width = run.app.editor.config().explorer.width as usize;
    let sidebar: String = line.chars().skip(120 - width).collect();
    assert!(sidebar.starts_with("│yazi in "), "{line:?}");
    run.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn it_starts_in_the_first_files_folder() -> anyhow::Result<()> {
    let dir = project();
    let mut run = Run::new(dir.path(), "src/cart.rs", ExplorerPosition::Left)?;
    run.press("<space>e").await?;
    run.until("showed yazi in src", |app| shows(app, "yazi in src"))
        .await;
    run.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_go_to_it_and_c_w_gives_them_back() -> anyhow::Result<()> {
    let dir = project();
    let mut run = Run::new(dir.path(), "notes.txt", ExplorerPosition::Left)?;
    run.press("<space>e").await?;
    run.until("showed yazi", |app| shows(app, "yazi in ")).await;
    // `d` and `x` go to yazi, not the text
    run.press("dx").await?;
    run.until("passed the keys on", |app| {
        shows(app, "got d") && shows(app, "got x")
    })
    .await;
    let (_, doc) = current_ref!(run.app.editor);
    assert_eq!("buy pens\n", doc.text().to_string());
    // C-w is the editor's again, and goes on to it: C-w v splits
    run.press("<C-w>v").await?;
    assert!(!run.app.editor.explorer.focused);
    assert!(run.app.editor.explorer.open);
    assert_eq!(2, run.app.editor.tree.views().count());
    // and space e gives them back to yazi
    run.press("<space>e").await?;
    assert!(run.app.editor.explorer.focused);
    run.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_opened_in_it_opens_in_helix() -> anyhow::Result<()> {
    let dir = project();
    let mut run = Run::new(dir.path(), "notes.txt", ExplorerPosition::Left)?;
    run.press("<space>e").await?;
    run.until("showed yazi", |app| shows(app, "yazi in ")).await;
    run.press("o").await?;
    let cart = helix_stdx::path::canonicalize(dir.path().join("src/cart.rs"));
    run.until("opened src/cart.rs", |app| {
        current_path(app).as_deref() == Some(cart.as_path())
    })
    .await;
    // in the view it was beside, not a new one; the keys are the editor's, yazi stays
    assert_eq!(1, run.app.editor.tree.views().count());
    assert!(!run.app.editor.explorer.focused);
    assert!(run.app.editor.explorer.open);
    run.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn quitting_it_closes_the_sidebar() -> anyhow::Result<()> {
    let dir = project();
    let mut run = Run::new(dir.path(), "notes.txt", ExplorerPosition::Left)?;
    let before = text_x(&run.app);
    run.press("<space>e").await?;
    run.until("showed yazi", |app| shows(app, "yazi in ")).await;
    run.press("q").await?;
    run.until("closed", |app| !app.editor.explorer.open).await;
    run.until("gave the columns back", |app| text_x(app) == before)
        .await;
    // the next space e starts it again
    run.press("<space>e").await?;
    run.until("showed yazi again", |app| shows(app, "yazi in "))
        .await;
    run.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn quitting_the_last_view_quits_helix() -> anyhow::Result<()> {
    let dir = project();
    let mut run = Run::new(dir.path(), "notes.txt", ExplorerPosition::Left)?;
    run.press("<space>e").await?;
    run.until("showed yazi", |app| shows(app, "yazi in ")).await;
    let running = run.press("<C-w>w:q<ret>").await?;
    assert!(!running);
    run.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_isnt_there_is_an_error_not_a_sidebar() -> anyhow::Result<()> {
    let dir = project();
    let missing = dir.path().join("bin/no-such-yazi");
    let mut run = Run::with(
        dir.path(),
        "notes.txt",
        ExplorerPosition::Left,
        vec![missing.to_string_lossy().into_owned()],
    )?;
    run.press("<space>e").await?;
    run.until("closed", |app| !app.editor.explorer.open).await;
    assert!(!run.app.editor.explorer.focused);
    let (status, _) = run.app.editor.get_status().expect("an error");
    assert!(status.contains("explorer can't start"), "{status}");
    run.close().await
}
