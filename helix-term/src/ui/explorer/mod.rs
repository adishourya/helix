//! The file explorer: a tree of the working directory in a sidebar beside the views. It isn't a
//! split or a buffer: [`crate::ui::EditorView`] keeps it and takes its columns off the views'
//! area. `space e` opens it or moves the keys to it; Esc gives them back to the editor.

pub mod git;
pub mod icons;
pub mod tree;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use helix_core::unicode::width::UnicodeWidthStr;
use helix_view::editor::{Action, ExplorerPosition};
use helix_view::graphics::{Modifier, Rect, Style};
use helix_view::input::{KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use helix_view::{DocumentId, Editor, ViewId};
use tui::buffer::Buffer as Surface;

use crate::commands;
use crate::compositor::{self, Compositor};
use crate::ui::confirm::{Choice, Confirm};
use crate::ui::{frame, Prompt, PromptEvent};
use crate::{ctrl, key, shift};

use tree::{Row, Tree};

/// How often the folders and git status are read again while the explorer is open.
const REFRESH_EVERY: Duration = Duration::from_secs(3);

pub struct Explorer {
    tree: Tree,
    selected: usize,
    scroll: usize,
    git: Option<git::Fetch>,
    last_refresh: Instant,
    /// Where it was last drawn, for the mouse.
    area: Rect,
    /// A path copied (`y`) or cut (`x`), for `p`.
    clipboard: Option<(PathBuf, bool)>,
    /// The file it last revealed for `follow`.
    followed: Option<PathBuf>,
    /// The view and buffer when it took the keys: when they change, the editor has them back.
    focus_from: Option<(ViewId, DocumentId)>,
    /// The git branch, read with the folders.
    branch: Option<String>,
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

/// The git branch the root is on: asked of a file in it, which git wants.
fn branch(editor: &Editor, tree: &Tree) -> Option<String> {
    let file = tree
        .rows()
        .iter()
        .find(|row| !row.entry.is_dir && row.depth == 0)?;
    let trust_full = editor
        .workspace_trust
        .query(
            &helix_loader::find_workspace_in(&tree.root).0,
            helix_loader::workspace_trust::TrustQuery::Git,
        )
        .is_trusted();
    editor
        .diff_providers
        .get_current_head_name(&file.entry.path, trust_full)
        .map(|name| name.load().to_string())
}

/// `style`'s text halfway to its background (dim, when they aren't RGB colors).
fn fade(style: Style) -> Style {
    use helix_view::graphics::Color;
    match (style.fg, style.bg) {
        (Some(Color::Rgb(r, g, b)), Some(Color::Rgb(br, bg, bb))) => {
            let mix = |c: u8, base: u8| ((u16::from(c) + u16::from(base)) / 2) as u8;
            style.fg(Color::Rgb(mix(r, br), mix(g, bg), mix(b, bb)))
        }
        _ => style.add_modifier(Modifier::DIM),
    }
}

/// The sidebar's width in a screen `total` columns wide: as configured, at most half.
pub fn width(editor: &Editor, total: u16) -> u16 {
    editor.config().explorer.width.min(total / 2)
}

/// Where the sidebar goes in `area` and what's left for the rest.
pub fn split(editor: &Editor, area: Rect) -> (Rect, Rect) {
    let width = width(editor, area.width);
    match editor.config().explorer.position {
        ExplorerPosition::Left => (area.with_width(width), area.clip_left(width)),
        ExplorerPosition::Right => (
            Rect::new(area.right() - width, area.y, width, area.height),
            area.clip_right(width),
        ),
    }
}

/// Like `name` but not taken in `dir`: `cart copy.rs`, `cart copy 2.rs`, …
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    if !path.exists() {
        return path;
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    (1..)
        .map(|n| match n {
            1 => dir.join(format!("{stem} copy{extension}")),
            n => dir.join(format!("{stem} copy {n}{extension}")),
        })
        .find(|path| !path.exists())
        .unwrap()
}

fn copy_recursively(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_recursively(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// Moves `from` to `to` as `:move` does (open buffers and language servers follow), with the
/// buffers inside a moved folder too.
fn move_path(editor: &mut Editor, from: &Path, to: &Path) -> anyhow::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let inside: Vec<(DocumentId, PathBuf)> = editor
        .documents()
        .filter_map(|doc| {
            let path = doc.path()?;
            let rest = path.strip_prefix(from).ok()?;
            (!rest.as_os_str().is_empty()).then(|| (doc.id(), to.join(rest)))
        })
        .collect();
    editor.move_path(from, to)?;
    for (id, path) in inside {
        editor.set_doc_path(id, &path);
    }
    Ok(())
}

/// Moves `path` to the trash (`gio trash` or `trash-put`), else deletes it. Its buffers close.
fn delete(editor: &mut Editor, path: &Path) -> anyhow::Result<()> {
    let trash = editor.config().explorer.trash;
    let trashed = [("gio", &["trash"][..]), ("trash-put", &[][..])]
        .iter()
        .filter(|_| trash)
        .find(|(program, _)| helix_stdx::env::which(program).is_ok())
        .map(|(program, args)| {
            std::process::Command::new(program)
                .args(*args)
                .arg(path)
                .status()
                .is_ok_and(|status| status.success())
        })
        .unwrap_or(false);
    if !trashed {
        if path.is_dir() {
            std::fs::remove_dir_all(path)?;
        } else {
            std::fs::remove_file(path)?;
        }
    }
    let gone: Vec<DocumentId> = editor
        .documents()
        .filter(|doc| doc.path().is_some_and(|p| p.starts_with(path)))
        .map(|doc| doc.id())
        .collect();
    for id in gone {
        let _ = editor.close_document(id, true);
    }
    Ok(())
}

/// Whether deleting goes to the trash.
fn has_trash() -> bool {
    ["gio", "trash-put"]
        .iter()
        .any(|program| helix_stdx::env::which(program).is_ok())
}

/// Runs `command` with its arguments' `{dir}` replaced, on its own.
fn spawn(command: &[String], dir: &Path) -> std::io::Result<()> {
    let Some((program, args)) = command.split_first() else {
        return Ok(());
    };
    let dir_text = dir.to_string_lossy();
    std::process::Command::new(program)
        .args(args.iter().map(|arg| arg.replace("{dir}", &dir_text)))
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
}

impl Explorer {
    pub fn new(editor: &Editor) -> Self {
        let root = editor
            .explorer
            .root
            .clone()
            .or_else(|| first_file_dir(editor))
            .unwrap_or_else(helix_stdx::env::current_working_dir);
        let config = editor.config();
        let git = config
            .explorer
            .git
            .then(|| git::Fetch::start(editor, root.clone()));
        let tree = Tree::new(root, config.explorer.hidden);
        let branch = config.explorer.git.then(|| branch(editor, &tree)).flatten();
        Self {
            branch,
            tree,
            selected: 0,
            scroll: 0,
            git,
            last_refresh: Instant::now(),
            area: Rect::default(),
            clipboard: None,
            followed: None,
            focus_from: None,
        }
    }

    fn row(&self) -> Option<&Row> {
        self.tree.rows().get(self.selected)
    }

    /// The folder new files go in: the selected folder, or the selected file's.
    fn target_dir(&self) -> PathBuf {
        match self.row() {
            Some(row) if row.entry.is_dir => row.entry.path.clone(),
            Some(row) => row
                .entry
                .path
                .parent()
                .map_or_else(|| self.tree.root.clone(), Path::to_path_buf),
            None => self.tree.root.clone(),
        }
    }

    fn select(&mut self, index: usize) {
        self.selected = index.min(self.tree.rows().len().saturating_sub(1));
    }

    fn select_path(&mut self, path: &Path) {
        if let Some(index) = self.tree.reveal(path) {
            self.selected = index;
        }
    }

    /// Reads the folders and git status again, keeping the selected path.
    fn refresh(&mut self, editor: &Editor) {
        let selected = self.row().map(|row| row.entry.path.clone());
        self.tree.refresh();
        if editor.config().explorer.git {
            self.git = Some(git::Fetch::start(editor, self.tree.root.clone()));
            self.branch = branch(editor, &self.tree);
        }
        self.last_refresh = Instant::now();
        match selected.and_then(|path| self.tree.index_of(&path)) {
            Some(index) => self.selected = index,
            None => self.select(self.selected),
        }
    }

    /// Catches up with the editor before drawing: what commands asked for, the hidden files
    /// setting, the current buffer (with `follow`), and whether it still has the keys.
    fn sync(&mut self, editor: &mut Editor) {
        let config = editor.config();
        if std::mem::take(&mut editor.explorer.refresh)
            || self.last_refresh.elapsed() >= REFRESH_EVERY
        {
            self.refresh(editor);
        }
        if let Some(path) = editor.explorer.reveal.take() {
            self.select_path(&path);
        }
        self.tree.set_filter(&editor.explorer.filter);
        self.select(self.selected);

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

        if config.explorer.follow {
            let current = editor
                .document(view.doc)
                .and_then(|doc| doc.path().map(Path::to_path_buf));
            if current != self.followed {
                if let Some(path) = &current {
                    self.select_path(path);
                }
                self.followed = current;
            }
        }
    }

    fn open(&mut self, cx: &mut commands::Context, path: &Path, action: Action) {
        match cx.editor.open(path, action) {
            Ok(_) => {
                cx.editor.explorer.focused = false;
                self.focus_from = None;
                self.followed = Some(path.to_path_buf());
            }
            Err(err) => cx
                .editor
                .set_error(format!("Can't open {}: {err}", path.display())),
        }
    }

    /// Enter on a row: a folder opens or closes, a file opens in the current view.
    fn activate(&mut self, cx: &mut commands::Context, action: Action) {
        let Some(row) = self.row().cloned() else {
            return;
        };
        if row.entry.is_dir {
            if row.expanded {
                self.tree.collapse(&row.entry.path);
            } else {
                self.tree.expand(&row.entry.path);
            }
        } else {
            self.open(cx, &row.entry.path, action);
        }
    }

    /// The keys, when it has them. Keys it doesn't use go on to the editor (`:`, `space` …).
    pub fn handle_key(&mut self, key: KeyEvent, cx: &mut commands::Context) -> bool {
        let page = (self.area.height / 2).max(1) as usize;
        let last = self.tree.rows().len().saturating_sub(1);
        match key {
            key!('j') | key!(Down) => self.select(self.selected + 1),
            key!('k') | key!(Up) => self.select(self.selected.saturating_sub(1)),
            ctrl!('d') | key!(PageDown) => self.select(self.selected + page),
            ctrl!('u') | key!(PageUp) => self.select(self.selected.saturating_sub(page)),
            key!('g') | key!(Home) => self.select(0),
            key!('G') | shift!('G') | key!(End) => self.select(last),
            key!('h') | key!(Left) => {
                if let Some(row) = self.row().cloned() {
                    if row.expanded {
                        self.tree.collapse(&row.entry.path);
                    } else if let Some(parent) = row.entry.path.parent() {
                        if let Some(index) = self.tree.index_of(parent) {
                            self.selected = index;
                        }
                    }
                }
            }
            key!('l') | key!(Right) => match self.row().cloned() {
                Some(row) if row.entry.is_dir && !row.expanded => self.tree.expand(&row.entry.path),
                Some(row) if row.entry.is_dir => self.select(self.selected + 1),
                Some(_) => self.activate(cx, Action::Replace),
                None => {}
            },
            key!(Enter) => self.activate(cx, Action::Replace),
            key!('v') => self.activate(cx, Action::VerticalSplit),
            key!('s') => self.activate(cx, Action::HorizontalSplit),
            key!('a') => self.prompt_new(cx),
            key!('r') => self.prompt_rename(cx),
            key!('d') => self.confirm_delete(cx),
            key!('y') | key!('x') => {
                if let Some(row) = self.row() {
                    let cut = key == key!('x');
                    let path = row.entry.path.clone();
                    cx.editor.set_status(format!(
                        "{} {}: p puts it in a folder",
                        if cut { "Cut" } else { "Copied" },
                        row.entry.name
                    ));
                    self.clipboard = Some((path, cut));
                }
            }
            key!('p') => self.paste(cx),
            key!('Y') | shift!('Y') => {
                if let Some(row) = self.row() {
                    let path = row.entry.path.clone();
                    let shown = path.strip_prefix(&self.tree.root).unwrap_or(&path);
                    let text = shown.to_string_lossy().into_owned();
                    match cx.editor.registers.write('+', vec![text.clone()]) {
                        Ok(()) => cx.editor.set_status(format!("Copied {text}")),
                        Err(err) => cx.editor.set_error(err.to_string()),
                    }
                }
            }
            key!('/') => self.prompt_filter(cx),
            key!('.') => {
                let show = !self.tree.show_hidden;
                self.tree.set_show_hidden(show);
                cx.editor.set_status(if show {
                    "Showing hidden files"
                } else {
                    "Hiding hidden files"
                });
            }
            key!('R') | shift!('R') => {
                self.refresh(cx.editor);
                cx.editor.set_status("Refreshed");
            }
            key!('o') => {
                if let Some(row) = self.row() {
                    if let Err(err) = spawn(
                        &[
                            "xdg-open".into(),
                            row.entry.path.to_string_lossy().into_owned(),
                        ],
                        &self.target_dir(),
                    ) {
                        cx.editor.set_error(format!("xdg-open: {err}"));
                    }
                }
            }
            key!('-') => {
                let command = cx.editor.config().explorer.external.clone();
                if let Err(err) = spawn(&command, &self.target_dir()) {
                    cx.editor.set_error(format!("{}: {err}", command.join(" ")));
                }
            }
            key!(Esc) => {
                if !cx.editor.explorer.filter.is_empty() {
                    cx.editor.explorer.filter.clear();
                } else {
                    cx.editor.explorer.focused = false;
                }
            }
            key!('q') => {
                cx.editor.explorer.open = false;
                cx.editor.explorer.focused = false;
            }
            _ => return false,
        }
        true
    }

    fn push_prompt(cx: &mut commands::Context, prompt: Prompt) {
        cx.callback
            .push(Box::new(move |compositor: &mut Compositor, _| {
                compositor.push(Box::new(prompt));
            }));
    }

    fn prompt_new(&mut self, cx: &mut commands::Context) {
        let dir = self.target_dir();
        let shown = dir
            .strip_prefix(&self.tree.root)
            .unwrap_or(&dir)
            .display()
            .to_string();
        let label = if shown.is_empty() {
            "new (end with / for a folder): ".to_string()
        } else {
            format!("new in {shown}/: ")
        };
        let prompt = Prompt::new(
            label.into(),
            None,
            |_, _| Vec::new(),
            move |cx, input, event| {
                if event != PromptEvent::Validate || input.trim().is_empty() {
                    return;
                }
                let path = dir.join(input.trim());
                let created = if input.ends_with('/') {
                    std::fs::create_dir_all(&path)
                } else {
                    path.parent()
                        .map_or(Ok(()), std::fs::create_dir_all)
                        .and_then(|()| std::fs::File::create_new(&path).map(|_| ()))
                };
                match created {
                    Ok(()) => {
                        cx.editor.explorer.refresh = true;
                        cx.editor.explorer.reveal = Some(path.clone());
                        if !input.ends_with('/') {
                            if let Err(err) = cx.editor.open(&path, Action::Replace) {
                                cx.editor.set_error(err.to_string());
                            } else {
                                cx.editor.explorer.focused = false;
                            }
                        }
                    }
                    Err(err) => cx
                        .editor
                        .set_error(format!("Can't create {}: {err}", path.display())),
                }
            },
        );
        Self::push_prompt(cx, prompt);
    }

    fn prompt_rename(&mut self, cx: &mut commands::Context) {
        let Some(row) = self.row().cloned() else {
            return;
        };
        let from = row.entry.path.clone();
        let parent = from.parent().map(Path::to_path_buf).unwrap_or_default();
        let prompt = Prompt::new(
            "rename: ".into(),
            None,
            |_, _| Vec::new(),
            move |cx, input, event| {
                if event != PromptEvent::Validate || input.trim().is_empty() {
                    return;
                }
                let to = parent.join(input.trim());
                if to.exists() {
                    cx.editor
                        .set_error(format!("{} already exists", to.display()));
                    return;
                }
                match move_path(cx.editor, &from, &to) {
                    Ok(()) => {
                        cx.editor.explorer.refresh = true;
                        cx.editor.explorer.reveal = Some(to);
                    }
                    Err(err) => cx.editor.set_error(format!("Can't rename: {err}")),
                }
            },
        )
        .with_line(row.entry.name.clone(), cx.editor);
        Self::push_prompt(cx, prompt);
    }

    fn prompt_filter(&mut self, cx: &mut commands::Context) {
        let prompt = Prompt::new(
            "filter: ".into(),
            None,
            |_, _| Vec::new(),
            |cx, input, event| match event {
                PromptEvent::Update | PromptEvent::Validate => {
                    cx.editor.explorer.filter = input.to_string();
                }
                PromptEvent::Abort => cx.editor.explorer.filter.clear(),
            },
        )
        .with_line(cx.editor.explorer.filter.clone(), cx.editor);
        Self::push_prompt(cx, prompt);
    }

    fn confirm_delete(&mut self, cx: &mut commands::Context) {
        let Some(row) = self.row().cloned() else {
            return;
        };
        let path = row.entry.path.clone();
        let what = if row.entry.is_dir { "folder" } else { "file" };
        let lines = vec![if cx.editor.config().explorer.trash && has_trash() {
            format!("The {what} goes to the trash.")
        } else {
            format!("The {what} is deleted for good.")
        }];
        let card = Confirm::new(
            "explorer-delete",
            format!("Delete {}?", row.entry.name),
            lines,
            vec![
                Choice::new(
                    'y',
                    "Delete",
                    move |cx: &mut compositor::Context| match delete(cx.editor, &path) {
                        Ok(()) => cx.editor.explorer.refresh = true,
                        Err(err) => cx.editor.set_error(format!("Can't delete: {err}")),
                    },
                ),
                Choice::cancel('n', "Keep"),
            ],
        );
        cx.callback
            .push(Box::new(move |compositor: &mut Compositor, _| {
                compositor.push(Box::new(card));
            }));
    }

    fn paste(&mut self, cx: &mut commands::Context) {
        let Some((from, cut)) = self.clipboard.clone() else {
            cx.editor.set_status("Nothing copied: y copies, x cuts");
            return;
        };
        let dir = self.target_dir();
        if cut && dir.starts_with(&from) {
            cx.editor.set_error("Can't move a folder into itself");
            return;
        }
        let name = from
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let to = free_name(&dir, &name);
        let result = if cut {
            move_path(cx.editor, &from, &to)
        } else {
            copy_recursively(&from, &to).map_err(Into::into)
        };
        match result {
            Ok(()) => {
                if cut {
                    self.clipboard = None;
                }
                self.refresh(cx.editor);
                self.select_path(&to);
            }
            Err(err) => cx.editor.set_error(format!("Can't paste: {err}")),
        }
    }

    pub fn handle_mouse(&mut self, event: &MouseEvent, cx: &mut commands::Context) -> bool {
        let inside = self.area.x <= event.column
            && event.column < self.area.right()
            && self.area.y <= event.row
            && event.row < self.area.bottom();
        if !inside {
            return false;
        }
        match event.kind {
            MouseEventKind::ScrollDown => {
                let max = self.tree.rows().len().saturating_sub(1);
                self.scroll = (self.scroll + 3).min(max);
            }
            MouseEventKind::ScrollUp => self.scroll = self.scroll.saturating_sub(3),
            MouseEventKind::Down(MouseButton::Left) => {
                cx.editor.explorer.focused = true;
                // Below the header row.
                let Some(row) = (event.row - self.area.y).checked_sub(1) else {
                    return true;
                };
                let index = self.scroll + row as usize;
                if index < self.tree.rows().len() {
                    self.selected = index;
                    self.activate(cx, Action::Replace);
                }
            }
            _ => {}
        }
        true
    }

    /// Draws it in `area` (its whole column, from the top to the statusline's row).
    pub fn render(&mut self, area: Rect, surface: &mut Surface, editor: &mut Editor) {
        self.sync(editor);
        self.area = area;
        let theme = &editor.theme;
        let config = editor.config();
        let focused = editor.explorer.focused;
        let background = theme
            .try_get_exact("ui.sidebar")
            .unwrap_or_else(|| theme.get("ui.background"));
        surface.clear_with(area, background);
        if area.height < 2 || area.width < 4 {
            return;
        }
        // A line between it and the views, as between splits.
        let edge = match config.explorer.position {
            ExplorerPosition::Left => area.right() - 1,
            ExplorerPosition::Right => area.x,
        };
        let line_style = background.patch(theme.get("ui.window"));
        for y in area.top()..area.bottom() {
            surface.set_stringn(edge, y, "│", 1, line_style);
        }
        let area = match config.explorer.position {
            ExplorerPosition::Left => area.clip_right(1),
            ExplorerPosition::Right => area.clip_left(1),
        };
        self.area = area;
        let text = background.patch(theme.get("ui.text"));
        // Faded by color: terminals don't all draw the dim attribute.
        // Without a background, so the selected and current rows' backgrounds show through.
        let faded = Style {
            bg: None,
            ..fade(text)
        };
        let dim = faded;
        let guide = Style {
            bg: None,
            ..frame::rule_style(theme, background)
        };
        let accent = frame::accent_color(theme);
        let nerd = config.explorer.icons;
        let inner = Rect::new(
            area.x + 1,
            area.y,
            area.width.saturating_sub(2),
            area.height,
        );

        // -- Header: the folder and its branch.
        let root_name = self
            .tree
            .root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.tree.root.display().to_string());
        let mut x = inner.x;
        if nerd {
            let folder = icons::icon(&root_name, true, true);
            x = surface
                .set_stringn(x, area.y, folder.0, 2, text.fg(icons::color(folder)))
                .0
                + 1;
        }
        x = surface
            .set_stringn(
                x,
                area.y,
                &root_name.to_uppercase(),
                inner.right().saturating_sub(x) as usize,
                text.add_modifier(Modifier::BOLD),
            )
            .0;
        if let Some(branch) = &self.branch {
            let label = if nerd {
                format!("  \u{e725} {branch}")
            } else {
                format!("  {branch}")
            };
            surface.set_stringn(
                x,
                area.y,
                &label,
                inner.right().saturating_sub(x) as usize,
                dim,
            );
        }

        // -- The bottom row: the filter, or what's copied.
        let footer = if !self.tree.filter().is_empty() {
            Some(format!("/ {}", self.tree.filter()))
        } else {
            self.clipboard.as_ref().map(|(path, cut)| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                format!("{} {name}", if *cut { "cut:" } else { "copied:" })
            })
        };
        let rows_area = Rect::new(
            area.x,
            area.y + 1,
            area.width,
            area.height.saturating_sub(1 + footer.is_some() as u16),
        );
        if let Some(footer) = &footer {
            let style = accent.map_or(text, |color| text.fg(color));
            surface.set_stringn(
                inner.x,
                area.bottom() - 1,
                footer,
                inner.width as usize,
                style,
            );
        }

        // -- The rows.
        let height = rows_area.height as usize;
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if height > 0 && self.selected >= self.scroll + height {
            self.scroll = self.selected + 1 - height;
        }
        self.scroll = self
            .scroll
            .min(self.tree.rows().len().saturating_sub(height.max(1)).max(0));
        let current = editor
            .document(editor.tree.get(editor.tree.focus).doc)
            .and_then(|doc| doc.path().map(Path::to_path_buf));
        let statuses = self.git.as_mut().map(|git| git.statuses());
        let selected_style = background.patch(theme.get("ui.menu.selected"));
        let current_style = background.patch(theme.get("ui.cursorline.primary"));
        for (i, row) in self
            .tree
            .rows()
            .iter()
            .enumerate()
            .skip(self.scroll)
            .take(height)
        {
            let y = rows_area.y + (i - self.scroll) as u16;
            let line = Rect::new(area.x, y, area.width, 1);
            let is_current = current.as_deref() == Some(row.entry.path.as_path());
            if focused && i == self.selected {
                frame::selection_bar(surface, line, selected_style, accent);
            } else if is_current {
                surface.set_style(line, current_style);
            }
            let mut x = inner.x;
            for _ in 0..row.depth {
                surface.set_stringn(x, y, "│ ", 2, guide);
                x += 2;
            }
            let room = |x: u16| inner.right().saturating_sub(x) as usize;
            if row.entry.is_dir {
                let chevron = match (nerd, row.expanded) {
                    (true, true) => "\u{f078} ",
                    (true, false) => "\u{f054} ",
                    (false, true) => "▾ ",
                    (false, false) => "▸ ",
                };
                x = surface.set_stringn(x, y, chevron, room(x), dim).0;
            } else {
                x += 2;
            }
            if nerd {
                let icon = icons::icon(&row.entry.name, row.entry.is_dir, row.expanded);
                let mut style = Style::default().fg(icons::color(icon));
                if row.entry.ignored {
                    style = faded;
                }
                x = surface.set_stringn(x, y, icon.0, room(x), style).0;
                x += 1;
            }
            let status = statuses.as_ref().and_then(|statuses| {
                if row.entry.is_dir {
                    statuses.folder(&row.entry.path)
                } else {
                    statuses.file(&row.entry.path)
                }
            });
            // The theme's text color, not the terminal's own.
            let mut name_style = Style { bg: None, ..text };
            if let Some(color) = status.and_then(|status| theme.get(status.scope()).fg) {
                name_style = name_style.fg(color);
            }
            if row.entry.ignored {
                name_style = faded;
            }
            if is_current {
                name_style = name_style.add_modifier(Modifier::BOLD);
            }
            // On the selection, its own text color: a git color on it can be unreadable.
            let on_selection = focused && i == self.selected && selected_style.fg.is_some();
            if on_selection {
                name_style.fg = selected_style.fg;
            }
            // The status at the right edge: a letter for files, a dot for folders.
            let mark = status.map(|status| {
                if row.entry.is_dir {
                    "●"
                } else {
                    status.letter()
                }
            });
            let mark_width = mark.map_or(0, |mark| mark.width() as u16 + 1);
            let name_room = inner.right().saturating_sub(x + mark_width) as usize;
            let name = frame::fit(&row.entry.name, name_room);
            surface.set_stringn(x, y, &name, name_room, name_style);
            if let (Some(mark), Some(status)) = (mark, status) {
                let mut style = Style::default();
                if let Some(color) = theme.get(status.scope()).fg {
                    style = style.fg(color);
                }
                if on_selection {
                    style.fg = selected_style.fg;
                }
                surface.set_string(inner.right() - mark.width() as u16, y, mark, style);
            }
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

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn a_pasted_copy_gets_a_free_name() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(dir.path().join("cart.rs"), free_name(dir.path(), "cart.rs"));
        std::fs::write(dir.path().join("cart.rs"), "").unwrap();
        assert_eq!(
            dir.path().join("cart copy.rs"),
            free_name(dir.path(), "cart.rs")
        );
        std::fs::write(dir.path().join("cart copy.rs"), "").unwrap();
        assert_eq!(
            dir.path().join("cart copy 2.rs"),
            free_name(dir.path(), "cart.rs")
        );
        assert_eq!(
            dir.path().join("Makefile"),
            free_name(dir.path(), "Makefile")
        );
    }
}
