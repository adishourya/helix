//! The file explorer sidebar (`space e`): yazi in a terminal beside the views, not a split or
//! a buffer. Here a little shell script stands in for yazi and does what matters to helix: it
//! draws, takes keys, opens files the way yazi does (with `$EDITOR`), and quits.

use std::os::unix::fs::PermissionsExt;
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

/// What stands in for yazi: it starts in the folder (or on the file) it is given, last, and
/// shows it and the keys it gets; `o` opens `src/cart.rs` with `$EDITOR`, `p` asks for
/// something (shows the cursor, as yazi's prompts do) until `Esc`, `q` quits.
const FAKE_YAZI: &str = r#"#!/bin/sh
for a; do entry=$a; done
if [ -f "$entry" ]; then cd "$(dirname "$entry")"; else cd "$entry"; fi
bin=$(dirname "$0")
cp "$YAZI_CONFIG_HOME/theme.toml" "$bin/theme.seen" 2>/dev/null
printf '\033[?25lyazi in %s\r\n' "$(basename "$PWD")"
[ -f "$bin/hover" ] && printf '\033[%sm hovered \033[0m\r\n' "$(cat "$bin/hover")"
stty raw -echo
while c=$(dd bs=1 count=1 2>/dev/null); do
  case "$c" in
    o) "$EDITOR" "$PWD/src/cart.rs" ;;
    p) printf 'name? \033[?25h' ;;
    "$(printf '\033')") printf '\033[?25lcancelled\r\n' ;;
    q) exit 0 ;;
    *) printf 'got %s\r\n' "$c" ;;
  esac
done
"#;

/// What stands in for `ya`: it notes what helix asks of yazi.
const FAKE_YA: &str = r#"#!/bin/sh
echo "$@" >> "$(dirname "$0")/ya.log"
"#;

/// A small project: `src/cart.rs`, `notes.txt`, and the stand-in yazi in `bin/`.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/cart.rs"), "struct Cart;\n").unwrap();
    std::fs::write(dir.path().join("notes.txt"), "buy pens\n").unwrap();
    std::fs::create_dir(dir.path().join("bin")).unwrap();
    for (name, script) in [("yazi", FAKE_YAZI), ("ya", FAKE_YA)] {
        let path = dir.path().join("bin").join(name);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    dir
}

/// What helix asked `ya` to do, a line each.
fn ya_log(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("bin/ya.log")).unwrap_or_default()
}

fn fake_yazi(dir: &Path) -> Vec<String> {
    vec![dir.join("bin/yazi").to_string_lossy().into_owned()]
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
        Self::configured(dir, file, position, command, |_| {})
    }

    fn configured(
        dir: &Path,
        file: &str,
        position: ExplorerPosition,
        command: Vec<String>,
        change: impl FnOnce(&mut helix_term::config::Config),
    ) -> anyhow::Result<Self> {
        let mut config = test_config();
        config.editor.explorer.position = position;
        config.editor.explorer.command = command;
        change(&mut config);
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
    // yazi on the left, the text right after it, no line between them
    assert!(lines[0].starts_with("yazi in "), "{:?}", lines[0]);
    assert!(!lines.iter().any(|line| line.contains('│')), "{lines:#?}");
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
    assert!(sidebar.starts_with("yazi in "), "{line:?}");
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

#[tokio::test(flavor = "multi_thread")]
async fn esc_gives_the_keys_back_unless_yazi_asks_something() -> anyhow::Result<()> {
    let dir = project();
    let mut run = Run::new(dir.path(), "notes.txt", ExplorerPosition::Left)?;
    run.press("<space>e").await?;
    run.until("showed yazi", |app| shows(app, "yazi in ")).await;
    // yazi asks (a rename, a search): Esc is yazi's, to cancel
    run.press("p").await?;
    run.until("asked", |app| shows(app, "name?")).await;
    run.press("<esc>").await?;
    run.until("cancelled", |app| shows(app, "cancelled")).await;
    assert!(run.app.editor.explorer.focused);
    // then Esc gives the keys back, and the sidebar stays
    run.press("<esc>").await?;
    assert!(!run.app.editor.explorer.focused);
    assert!(run.app.editor.explorer.open);
    run.press("d").await?;
    let (_, doc) = current_ref!(run.app.editor);
    assert_eq!("uy pens\n", doc.text().to_string());
    run.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn it_follows_the_first_splits_file() -> anyhow::Result<()> {
    let dir = project();
    std::fs::write(dir.path().join("src/shop.rs"), "mod cart;\n").unwrap();
    let mut run = Run::new(dir.path(), "notes.txt", ExplorerPosition::Left)?;
    run.press("<space>e").await?;
    run.until("showed yazi", |app| shows(app, "yazi in ")).await;
    // started on notes.txt: nothing to tell it yet
    assert_eq!("", ya_log(dir.path()));
    let cart = dir.path().join("src/cart.rs");
    run.press(&format!("<esc>:open {}<ret>", cart.display()))
        .await?;
    let reveals = |log: &str, file: &str| {
        log.lines().any(|line| {
            line.starts_with("emit-to ") && line.contains(" reveal ") && line.ends_with(file)
        })
    };
    run.until("told yazi about cart.rs", |_| {
        reveals(&ya_log(dir.path()), "src/cart.rs")
    })
    .await;
    // a second split's file isn't followed: the first one's is
    let shop = dir.path().join("src/shop.rs");
    run.press(&format!("<C-w>v:open {}<ret>", shop.display()))
        .await?;
    run.until("settled", |_| true).await;
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        !ya_log(dir.path()).contains("shop.rs"),
        "{}",
        ya_log(dir.path())
    );
    run.close().await
}

/// The screen's text in columns `x..` of row `y`.
fn row_from(app: &Application, y: u16, x: u16) -> String {
    let screen = app.screen();
    (x..screen.area.right())
        .map(|x| screen[(x, y)].symbol.to_string())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn on_the_right_the_bars_go_past_it_to_the_edge() -> anyhow::Result<()> {
    let dir = project();
    let mut run = Run::configured(
        dir.path(),
        "notes.txt",
        ExplorerPosition::Right,
        fake_yazi(dir.path()),
        |config| config.editor.scrollbar = true,
    )?;
    run.press("<space>e<C-w>").await?;
    run.until("showed yazi", |app| shows(app, "yazi in ")).await;
    let width = run.app.editor.config().explorer.width;
    let screen = run.app.screen().area;
    let (view, doc) = current_ref!(run.app.editor);
    // yazi, then the scrollbar in the screen's last column; the text right up to yazi
    let sidebar_x = screen.right() - 1 - width;
    assert!(row_from(&run.app, 0, sidebar_x).starts_with("yazi in "));
    assert_eq!(
        Some(screen.right() - 1),
        view.scrollbar_area().map(|bar| bar.x)
    );
    assert_eq!(sidebar_x, view.inner_area(doc).right());
    // the statusline (the row above the command line) goes on under yazi to the edge
    let statusline_y = screen.bottom() - 2;
    assert_eq!(view.area.bottom() - 1, statusline_y);
    let under_yazi = row_from(&run.app, statusline_y, sidebar_x);
    assert!(
        !under_yazi.trim_end().is_empty(),
        "nothing of the statusline under yazi: {:?}",
        screen_lines(&run.app)[statusline_y as usize]
    );
    // and yazi ends above it
    assert!(!row_from(&run.app, statusline_y, sidebar_x).contains("got"));
    run.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn it_can_open_when_helix_starts() -> anyhow::Result<()> {
    let dir = project();
    let mut run = Run::configured(
        dir.path(),
        "notes.txt",
        ExplorerPosition::Left,
        fake_yazi(dir.path()),
        |config| config.editor.explorer.open_on_startup = true,
    )?;
    run.until("showed yazi", |app| shows(app, "yazi in ")).await;
    // the keys are the file's
    assert!(!run.app.editor.explorer.focused);
    run.press("d").await?;
    let (_, doc) = current_ref!(run.app.editor);
    assert_eq!("uy pens\n", doc.text().to_string());
    run.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn yazi_gets_the_themes_colors_and_hides_its_cursor_row_without_the_keys(
) -> anyhow::Result<()> {
    use helix_view::graphics::Color;
    let dir = project();
    let mut run = Run::new(dir.path(), "notes.txt", ExplorerPosition::Left)?;
    // yazi draws the file under its cursor in the theme's ui.menu.selected background
    let hovered = run.app.editor.theme.get("ui.menu.selected").bg;
    let Some(Color::Rgb(r, g, b)) = hovered else {
        panic!("the default theme's ui.menu.selected: {hovered:?}");
    };
    std::fs::write(dir.path().join("bin/hover"), format!("48;2;{r};{g};{b}"))?;
    run.press("<space>e").await?;
    run.until("showed yazi", |app| shows(app, "hovered")).await;
    let seen = std::fs::read_to_string(dir.path().join("bin/theme.seen"))?;
    let theme: toml::Table = seen.parse()?;
    assert_eq!(
        Some(format!("#{r:02x}{g:02x}{b:02x}").as_str()),
        theme["indicator"]["current"]["bg"].as_str(),
        "{seen}"
    );
    let row = screen_lines(&run.app)
        .iter()
        .position(|line| line.contains("hovered"))
        .unwrap() as u16;
    let bg = |app: &Application| app.screen()[(2, row)].bg;
    // with the keys: the row is highlighted
    assert_eq!(Color::Rgb(r, g, b), bg(&run.app));
    // without them: not
    run.press("<esc>").await?;
    run.until("hid the row", |app| bg(app) != Color::Rgb(r, g, b))
        .await;
    assert!(shows(&run.app, "hovered"));
    // back: again
    run.press("<space>e").await?;
    run.until("showed the row", |app| bg(app) == Color::Rgb(r, g, b))
        .await;
    run.close().await
}
