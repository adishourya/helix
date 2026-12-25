//! The file explorer: yazi, in a terminal in a sidebar beside the views. It isn't a split or a
//! buffer: [`crate::ui::EditorView`] keeps it and takes its columns off the views' area.
//! `space e` opens it or gives it the keys; `Esc` gives them back (in yazi's own prompts it is
//! yazi's), and so does `C-w`, which then goes on as the window prefix; `q` in yazi closes it.
//! It follows the file of the first split: yazi shows that file when the split's buffer changes.
//!
//! The yazi is the one that comes with helix (`cargo xtask yazi` builds and installs it), with
//! the user's own yazi config. Files opened in it open in helix: yazi opens a text file with
//! `$EDITOR` or `hx`, and for this yazi both are a little script that hands the file to helix
//! through a pipe.

use std::collections::HashMap;
use std::io::Read;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

use helix_core::Position;
use helix_view::editor::{Action, ExplorerPosition};
use helix_view::graphics::{CursorKind, Rect};
use helix_view::input::{KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use helix_view::{DocumentId, Editor, ViewId};
use tui::buffer::Buffer as Surface;

use crate::commands;
use crate::ui::terminal::Terminal;

mod yazi_theme;
use crate::{ctrl, key};

/// The sidebar's width in a screen `total` columns wide: as configured, at most half.
pub fn width(editor: &Editor, total: u16) -> u16 {
    editor.config().explorer.width.min(total / 2)
}

/// Where the explorer and the views go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// yazi: between the bufferline and the statuslines' row.
    pub sidebar: Rect,
    /// The views.
    pub views: Rect,
    /// On the right: the screen's last column, where the views beside it draw their scrollbar.
    pub scrollbar_x: Option<u16>,
}

/// The explorer's layout in `area`, the views' area (the bufferline and command line taken
/// off). The bars go past it: the statuslines of the views beside it go on under it (their row
/// is the last), and on the right their scrollbar is at the screen's edge.
pub fn layout(editor: &Editor, area: Rect) -> Layout {
    let config = editor.config();
    let width = width(editor, area.width);
    let height = area.height.saturating_sub(1);
    match config.explorer.position {
        ExplorerPosition::Left => Layout {
            sidebar: Rect::new(area.x, area.y, width, height),
            views: area.clip_left(width),
            scrollbar_x: None,
        },
        ExplorerPosition::Right => {
            let bar = u16::from(config.scrollbar);
            Layout {
                sidebar: Rect::new(area.right() - bar - width, area.y, width, height),
                views: area.clip_right(width + bar),
                scrollbar_x: (bar == 1).then(|| area.right() - 1),
            }
        }
    }
}

/// The folder of the first file helix opened (the one on the command line), if any.
fn first_file_dir(editor: &Editor) -> Option<PathBuf> {
    editor
        .documents()
        .filter_map(|doc| Some((doc.id(), doc.path()?)))
        .min_by_key(|(id, _)| *id)
        .and_then(|(_, path)| path.parent())
        .map(Path::to_path_buf)
}

/// The yazi that comes with helix: installed in helix's data folder by `cargo xtask yazi`, or,
/// running from a build tree, built in `target/yazi`.
pub fn bundled_yazi() -> Option<PathBuf> {
    let installed = helix_loader::data_dir().join("yazi/bin/yazi");
    if installed.is_file() {
        return Some(installed);
    }
    // target/release/hx → target/yazi/bin/yazi
    let exe = std::env::current_exe().ok()?;
    let built = exe.parent()?.parent()?.join("yazi/bin/yazi");
    built.is_file().then_some(built)
}

/// What yazi runs as `hx` and `$EDITOR`: it hands the files to the helix around it.
const OPEN_IN_HELIX: &str = r#"#!/bin/sh
# yazi opens files with this: they open in the helix it runs in.
for f in "$@"; do
  case "$f" in
    -*) ;;
    /*) printf '%s\n' "$f" ;;
    *) printf '%s\n' "$PWD/$f" ;;
  esac
done > "$HELIX_EXPLORER_PIPE"
"#;

/// The way from yazi to helix: a folder with the `hx` script and a pipe it writes the files
/// to, which a thread reads.
struct Bridge {
    dir: PathBuf,
    pipe: PathBuf,
    opened: Receiver<PathBuf>,
    stop: Arc<AtomicBool>,
}

impl Bridge {
    fn new() -> std::io::Result<Self> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "helix-explorer-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir)?;
        let script = dir.join("hx");
        std::fs::write(&script, OPEN_IN_HELIX)?;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
        let pipe = dir.join("open");
        let c_path = std::ffi::CString::new(pipe.as_os_str().as_encoded_bytes())
            .map_err(std::io::Error::other)?;
        // SAFETY: a valid, NUL-terminated path.
        if unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let (tx, opened) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let reader = (pipe.clone(), stop.clone());
        let redraw = helix_event::redraw_requester();
        std::thread::Builder::new()
            .name("explorer pipe".into())
            .spawn(move || read_pipe(&reader.0, &reader.1, tx, redraw))?;
        Ok(Self {
            dir,
            pipe,
            opened,
            stop,
        })
    }
}

/// Reads the files the script writes, until `stop`.
fn read_pipe(pipe: &Path, stop: &AtomicBool, tx: Sender<PathBuf>, redraw: impl Fn()) {
    loop {
        // Waits for a writer.
        let Ok(mut file) = std::fs::File::open(pipe) else {
            return;
        };
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let mut text = String::new();
        let _ = file.read_to_string(&mut text);
        for line in text.lines().filter(|line| !line.is_empty()) {
            if tx.send(PathBuf::from(line)).is_err() {
                return;
            }
        }
        redraw();
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wakes the reader waiting for a writer, which then sees `stop`.
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&self.pipe);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[derive(Default)]
pub struct Explorer {
    terminal: Option<Terminal>,
    bridge: Option<Bridge>,
    /// Where yazi is drawn, for the mouse and the cursor.
    area: Rect,
    /// yazi couldn't start, or has quit: the editor view lets it go.
    finished: bool,
    /// The view and buffer when it took the keys: when they change, the editor has them back.
    focus_from: Option<(ViewId, DocumentId)>,
    /// yazi's client id, for `ya emit-to`.
    id: u64,
    /// `ya`, to tell yazi which file to show.
    ya: Option<PathBuf>,
    /// The file yazi was last told to show (or started on).
    followed: Option<PathBuf>,
    /// The helix theme yazi's colors come from, and the background of the file under its
    /// cursor, hidden while the editor has the keys.
    theme: String,
    hovered: Option<helix_view::graphics::Color>,
}

/// The file of the first split (top left): the one the explorer follows.
fn followed_file(editor: &Editor) -> Option<PathBuf> {
    let (_, view) = editor.tree.traverse().next()?;
    editor.document(view.doc)?.path().map(Path::to_path_buf)
}

impl Explorer {
    /// Whether it is done (yazi quit or didn't start): the next `space e` starts a new one.
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// Starts yazi in a terminal `area` big.
    fn start(&mut self, editor: &mut Editor, area: Rect) -> anyhow::Result<()> {
        let dir = editor
            .explorer
            .root
            .clone()
            .or_else(|| first_file_dir(editor))
            .unwrap_or_else(helix_stdx::env::current_working_dir);
        // yazi starts on the first split's file (in its folder), else in the folder.
        let followed = followed_file(editor).filter(|file| file.is_file());
        let entry = followed.clone().unwrap_or_else(|| dir.clone());
        let bridge = Bridge::new()?;
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let id = (std::process::id() as u64) << 16 | COUNT.fetch_add(1, Ordering::Relaxed) as u64;
        let configured = editor.config().explorer.command.clone();
        let (program, mut args) = match configured.split_first() {
            Some((program, args)) => (PathBuf::from(program), args.to_vec()),
            None => {
                let yazi = match bundled_yazi() {
                    Some(yazi) => yazi,
                    None => {
                        let yazi = helix_stdx::env::which("yazi").map_err(|_| {
                            anyhow::anyhow!("no yazi: `cargo xtask yazi` builds helix's own")
                        })?;
                        editor.set_status(
                            "Using the yazi on PATH: `cargo xtask yazi` installs helix's own",
                        );
                        yazi
                    }
                };
                let cwd_file = bridge.dir.join("cwd");
                (
                    yazi,
                    vec![
                        format!("--cwd-file={}", cwd_file.display()),
                        format!("--client-id={id}"),
                    ],
                )
            }
        };
        args.push(entry.to_string_lossy().into_owned());
        // The `ya` beside it, else on PATH.
        let ya = program
            .parent()
            .map(|bin| bin.join("ya"))
            .filter(|ya| ya.is_file())
            .or_else(|| helix_stdx::env::which("ya").ok());

        // The user's yazi config, its colors the theme's.
        let colors = yazi_theme::Colors::new(&editor.theme);
        let config_dir = bridge.dir.join("yazi");
        yazi_theme::write_config(&config_dir, &colors)?;

        let script = bridge.dir.join("hx").to_string_lossy().into_owned();
        // The script first, as `hx`; then the bundled yazi's `ya`, for plugins.
        let mut path = vec![bridge.dir.clone()];
        if let Some(bin) = program.parent().filter(|bin| !bin.as_os_str().is_empty()) {
            path.push(bin.to_path_buf());
        }
        path.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        let env = HashMap::from([
            (
                "PATH".to_string(),
                std::env::join_paths(path)?.to_string_lossy().into_owned(),
            ),
            // One column, as `yy` (`YAZI_SOLO=1 yazi`): an init.lua can look at it.
            ("YAZI_SOLO".to_string(), "1".to_string()),
            (
                "YAZI_CONFIG_HOME".to_string(),
                config_dir.to_string_lossy().into_owned(),
            ),
            ("EDITOR".to_string(), script.clone()),
            ("VISUAL".to_string(), script),
            (
                "HELIX_EXPLORER_PIPE".to_string(),
                bridge.pipe.to_string_lossy().into_owned(),
            ),
        ]);
        let terminal = Terminal::spawn(
            &program.to_string_lossy(),
            &args,
            &dir,
            env,
            area.width,
            area.height,
        )?;
        self.terminal = Some(terminal);
        self.bridge = Some(bridge);
        self.id = id;
        self.ya = ya;
        self.followed = followed;
        self.theme = editor.theme.name().to_string();
        self.hovered = colors.hovered.bg;
        Ok(())
    }

    /// Catches up with yazi and the editor before drawing: files to open, yazi quitting, and
    /// whether it still has the keys.
    fn sync(&mut self, editor: &mut Editor) {
        if let Some(bridge) = &self.bridge {
            let opened: Vec<PathBuf> = bridge.opened.try_iter().collect();
            for path in opened {
                match editor.open(&path, Action::Replace) {
                    Ok(_) => {
                        editor.explorer.focused = false;
                        self.focus_from = None;
                    }
                    Err(err) => editor.set_error(format!("Can't open {}: {err}", path.display())),
                }
            }
        }
        if self.terminal.as_ref().is_some_and(Terminal::exited) {
            // `q`: closed, and next time it starts where yazi was.
            if let Some(bridge) = &self.bridge {
                if let Ok(dir) = std::fs::read_to_string(bridge.dir.join("cwd")) {
                    let dir = PathBuf::from(dir.trim_end());
                    if dir.is_dir() {
                        editor.explorer.root = Some(dir);
                    }
                }
            }
            editor.explorer.open = false;
            editor.explorer.focused = false;
            self.finished = true;
            // This frame still has it: the next gives the views its columns.
            helix_event::request_redraw();
            return;
        }

        self.follow(editor);

        let view = editor.tree.get(editor.tree.focus);
        let here = (view.id, view.doc);
        if editor.explorer.focused {
            match self.focus_from {
                None => self.focus_from = Some(here),
                // Something else took the editor somewhere (a picker, a jump): it has the keys.
                Some(from)
                    if from != here || editor.mode() != helix_view::document::Mode::Normal =>
                {
                    editor.explorer.focused = false;
                    self.focus_from = None;
                }
                Some(_) => {}
            }
        } else {
            self.focus_from = None;
        }
    }

    /// Shows the first split's file in yazi when it isn't the one it showed last.
    fn follow(&mut self, editor: &Editor) {
        let Some(file) = followed_file(editor) else {
            return;
        };
        if self.followed.as_ref() == Some(&file) {
            return;
        }
        self.followed = Some(file.clone());
        let Some(ya) = self.ya.clone() else {
            return;
        };
        let id = self.id.to_string();
        // Not waited for here: ya talks to yazi over its socket.
        std::thread::spawn(move || {
            let _ = std::process::Command::new(ya)
                .args(["emit-to", &id, "reveal"])
                .arg(file)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        });
    }

    /// The keys, when it has them: all go to yazi but `C-w`, which gives them back to the
    /// editor and goes on to it (`C-w l` and the rest), and `Esc`, which gives them back
    /// unless yazi is asking for something (its prompts show the cursor; there `Esc` is
    /// yazi's, to cancel).
    pub fn handle_key(&mut self, key: KeyEvent, cx: &mut commands::Context) -> bool {
        if key == ctrl!('w') {
            cx.editor.explorer.focused = false;
            return false;
        }
        let prompting = self
            .terminal
            .as_ref()
            .is_some_and(|terminal| terminal.cursor(self.area).0.is_some());
        if key == key!(Esc) && !prompting {
            cx.editor.explorer.focused = false;
            return true;
        }
        if let Some(terminal) = &self.terminal {
            terminal.key(key);
        }
        true
    }

    pub fn handle_paste(&mut self, text: &str) {
        if let Some(terminal) = &self.terminal {
            terminal.paste(text);
        }
    }

    pub fn handle_mouse(&mut self, event: &MouseEvent, cx: &mut commands::Context) -> bool {
        let area = self.area;
        let inside = area.x <= event.column
            && event.column < area.right()
            && area.y <= event.row
            && event.row < area.bottom();
        if !inside {
            // A click in the editor gives it the keys.
            if matches!(event.kind, MouseEventKind::Down(MouseButton::Left)) {
                cx.editor.explorer.focused = false;
            }
            return false;
        }
        if matches!(event.kind, MouseEventKind::Down(_)) {
            cx.editor.explorer.focused = true;
        }
        if let Some(terminal) = &self.terminal {
            terminal.mouse(event, event.column - area.x, event.row - area.y);
        }
        true
    }

    /// Where the cursor is, when yazi shows one (in its prompts) and has the keys.
    pub fn cursor(&self, editor: &Editor) -> (Option<Position>, CursorKind) {
        match &self.terminal {
            Some(terminal) if editor.explorer.focused => terminal.cursor(self.area),
            _ => (None, CursorKind::Hidden),
        }
    }

    /// Draws it in `area` (its whole column, from the top to the statusline's row).
    pub fn render(&mut self, area: Rect, surface: &mut Surface, editor: &mut Editor) {
        let theme = &editor.theme;
        let background = theme
            .try_get_exact("ui.sidebar")
            .unwrap_or_else(|| theme.get("ui.background"));
        let text = background.patch(theme.get("ui.text"));
        surface.clear_with(area, background);
        if area.height < 2 || area.width < 4 {
            return;
        }
        self.area = area;

        // Another theme: yazi again, in its colors (on the same file).
        if self.terminal.is_some() && self.theme != editor.theme.name() {
            self.terminal = None;
            self.bridge = None;
        }
        if self.terminal.is_none() && !self.finished {
            if let Err(err) = self.start(editor, area) {
                editor.set_error(format!("The explorer can't start: {err}"));
                editor.explorer.open = false;
                editor.explorer.focused = false;
                self.finished = true;
                helix_event::request_redraw();
                return;
            }
        }
        self.sync(editor);
        if let Some(terminal) = &mut self.terminal {
            terminal.resize(area.width, area.height);
            // While the editor has the keys, no file is under yazi's cursor.
            let hide = self.hovered.filter(|_| !editor.explorer.focused);
            terminal.render(area, surface, text, hide);
        }
    }
}

/// `space e`: opens the explorer and gives it the keys; again, gives them back to the editor.
pub fn toggle(editor: &mut Editor) {
    let state = &mut editor.explorer;
    if !state.open {
        state.open = true;
        state.focused = true;
    } else {
        state.focused = !state.focused;
    }
}

/// Moves the keys into the explorer when it is on that side of the views, or out of it.
/// Whether it did.
pub fn focus_across(editor: &mut Editor, toward: ExplorerPosition) -> bool {
    if !editor.explorer.open {
        return false;
    }
    let side = editor.config().explorer.position;
    if editor.explorer.focused {
        // Out of it, away from its side.
        if side != toward {
            editor.explorer.focused = false;
        }
        return true;
    }
    if side == toward
        && editor
            .tree
            .find_split_in_direction(
                editor.tree.focus,
                match toward {
                    ExplorerPosition::Left => helix_view::tree::Direction::Left,
                    ExplorerPosition::Right => helix_view::tree::Direction::Right,
                },
            )
            .is_none()
    {
        editor.explorer.focused = true;
        return true;
    }
    false
}
