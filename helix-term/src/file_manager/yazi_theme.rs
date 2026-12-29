//! yazi in helix's colors: a yazi config folder for the one beside helix, the user's own with its
//! `theme.toml` recolored from the helix theme. The shapes stay the user's (pills, separators,
//! symbols, icons); every color yazi draws its own parts in comes from the theme.

use std::path::{Path, PathBuf};

use helix_view::graphics::{Color, Style};
use helix_view::Theme;
use toml::{Table, Value};

/// The user's yazi config folder, as yazi finds it.
pub fn user_config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("YAZI_CONFIG_HOME") {
        return Some(PathBuf::from(dir));
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(config.join("yazi"))
}

/// A color as yazi reads it (ratatui's names; helix's `Gray` is the bright black).
fn color(color: Color) -> Option<String> {
    Some(match color {
        Color::Reset => "reset".into(),
        Color::Black => "black".into(),
        Color::Red => "red".into(),
        Color::Green => "green".into(),
        Color::Yellow => "yellow".into(),
        Color::Blue => "blue".into(),
        Color::Magenta => "magenta".into(),
        Color::Cyan => "cyan".into(),
        Color::Gray => "darkgray".into(),
        Color::LightRed => "lightred".into(),
        Color::LightGreen => "lightgreen".into(),
        Color::LightYellow => "lightyellow".into(),
        Color::LightBlue => "lightblue".into(),
        Color::LightMagenta => "lightmagenta".into(),
        Color::LightCyan => "lightcyan".into(),
        Color::LightGray => "gray".into(),
        Color::White => "white".into(),
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::Indexed(n) => n.to_string(),
    })
}

/// The colors yazi is drawn with, from the theme.
pub struct Colors {
    /// The file under yazi's cursor (`ui.menu.selected`).
    hovered: Style,
    text: Option<Color>,
    background: Option<Color>,
    muted: Option<Color>,
    faint: Option<Color>,
    line: Option<Color>,
    accent: Option<Color>,
    directory: Option<Color>,
    surface: Option<Color>,
    statusline: Style,
    normal: Style,
    select: Style,
    insert: Style,
    added: Option<Color>,
    removed: Option<Color>,
    info: Option<Color>,
    warning: Option<Color>,
    error: Option<Color>,
    constant: Option<Color>,
    keyword: Option<Color>,
    function: Option<Color>,
}

impl Colors {
    pub fn new(theme: &Theme) -> Self {
        let fg = |scope: &str| theme.get(scope).fg;
        let background = theme.get("ui.background");
        let mut hovered = theme.get("ui.menu.selected");
        if hovered.bg.is_none() {
            hovered.bg = theme.get("ui.selection").bg;
        }
        let statusline = theme.get("ui.statusline");
        let mode = |scope: &str| {
            let style = theme.get(scope);
            Style {
                fg: style.fg.or(statusline.fg),
                bg: style.bg.or(statusline.bg),
                ..style
            }
        };
        Self {
            hovered,
            text: fg("ui.text"),
            background: background.bg,
            muted: fg("comment").or(fg("ui.linenr")),
            faint: fg("ui.linenr"),
            line: fg("ui.window"),
            accent: hovered.bg,
            // Exactly: `ui.text` (its parent) is every file's color.
            directory: theme
                .try_get_exact("ui.text.directory")
                .and_then(|style| style.fg)
                .or(fg("type")),
            surface: theme.get("ui.cursorline").bg.or(statusline.bg),
            statusline,
            normal: mode("ui.statusline.normal"),
            select: mode("ui.statusline.select"),
            insert: mode("ui.statusline.insert"),
            added: fg("diff.plus"),
            removed: fg("diff.minus"),
            info: fg("info"),
            warning: fg("warning"),
            error: fg("error"),
            constant: fg("constant"),
            keyword: fg("keyword"),
            function: fg("function"),
        }
    }
}

impl Colors {
    /// The colors for an init.lua that draws things itself, as `YAZI_COLORS`: `text=#d1d1d1
    /// accent=#87c3ff … palette=#e394dc,#a8cc7c`. In shell, for the loop yazi runs in.
    pub fn env(&self) -> String {
        let mut out = Vec::new();
        for (name, value) in [
            ("text", self.text),
            ("muted", self.muted),
            ("faint", self.faint),
            ("accent", self.directory),
            ("hovered", self.hovered.fg.or(self.text)),
        ] {
            out.extend(value.and_then(color).map(|value| format!("{name}={value}")));
        }
        let mut palette: Vec<String> = [
            self.directory,
            self.function,
            self.keyword,
            self.constant,
            self.added,
            self.removed,
            self.warning,
            self.error,
        ]
        .into_iter()
        .flatten()
        .filter(|color| matches!(color, Color::Rgb(..)))
        .filter_map(color)
        .collect();
        palette.sort();
        palette.dedup();
        if !palette.is_empty() {
            out.push(format!("palette={}", palette.join(",")));
        }
        format!("export YAZI_COLORS='{}'\n", out.join(" "))
    }
}

/// Sets `table.section.key`'s colors, keeping what else the user gave it (bold, …).
fn paint(theme: &mut Table, section: &str, key: &str, fg: Option<Color>, bg: Option<Color>) {
    let section = theme
        .entry(section)
        .or_insert_with(|| Value::Table(Table::new()));
    let Value::Table(section) = section else {
        return;
    };
    let entry = section
        .entry(key)
        .or_insert_with(|| Value::Table(Table::new()));
    if !entry.is_table() {
        *entry = Value::Table(Table::new());
    }
    let Value::Table(style) = entry else {
        return;
    };
    for (name, color) in [("fg", fg), ("bg", bg)] {
        match color.and_then(self::color) {
            Some(color) => {
                style.insert(name.into(), Value::String(color));
            }
            None => {
                style.remove(name);
            }
        }
    }
    // A color now marks it, not swapping fg and bg.
    style.remove("reversed");
}

/// The user's yazi theme (`user`, the text of their `theme.toml`, if any) in `colors`.
pub fn theme_toml(colors: &Colors, user: Option<&str>) -> String {
    let mut theme: Table = user.and_then(|text| text.parse().ok()).unwrap_or_default();
    // A flavor would color it again.
    theme.remove("flavor");
    let c = colors;
    let paint = &mut |section: &str, key: &str, fg: Option<Color>, bg: Option<Color>| {
        paint(&mut theme, section, key, fg, bg)
    };
    paint("app", "overall", c.text, None);
    paint("mgr", "cwd", c.directory, None);
    paint("mgr", "find_keyword", c.warning, None);
    paint("mgr", "find_position", c.info, Some(Color::Reset));
    paint("mgr", "symlink_target", c.muted, None);
    paint("mgr", "marker_copied", c.added, None);
    paint("mgr", "marker_cut", c.removed, None);
    paint("mgr", "marker_marked", c.info, None);
    paint("mgr", "marker_selected", c.warning, None);
    paint("mgr", "count_copied", c.background, c.added);
    paint("mgr", "count_cut", c.background, c.removed);
    paint("mgr", "count_selected", c.background, c.warning);
    paint("mgr", "border_style", c.line, None);
    paint("tabs", "active", c.normal.fg, c.normal.bg);
    paint("tabs", "inactive", c.statusline.fg, c.statusline.bg);
    paint("mode", "normal_main", c.normal.fg, c.normal.bg);
    paint("mode", "normal_alt", c.statusline.fg, c.statusline.bg);
    paint("mode", "select_main", c.select.fg, c.select.bg);
    paint("mode", "select_alt", c.statusline.fg, c.statusline.bg);
    paint("mode", "unset_main", c.insert.fg, c.insert.bg);
    paint("mode", "unset_alt", c.statusline.fg, c.statusline.bg);
    paint("indicator", "parent", None, c.surface);
    paint("indicator", "current", c.hovered.fg, c.hovered.bg);
    paint("indicator", "preview", None, c.surface);
    paint("status", "overall", c.text, None);
    paint("status", "perm_sep", c.line, None);
    paint("status", "perm_type", c.directory, None);
    paint("status", "perm_read", c.faint, None);
    paint("status", "perm_write", c.faint, None);
    paint("status", "perm_exec", c.added, None);
    paint("status", "progress_label", c.text, None);
    paint("status", "progress_normal", c.accent, c.surface);
    paint("status", "progress_error", c.error, c.surface);
    for section in [
        "which", "confirm", "spot", "pick", "input", "cmp", "tasks", "help",
    ] {
        paint(section, "border", c.line, None);
    }
    paint("which", "cand", c.function, None);
    paint("which", "rest", c.muted, None);
    paint("which", "desc", c.keyword, None);
    paint("which", "separator_style", c.muted, None);
    paint("confirm", "title", c.text, None);
    paint("confirm", "btn_yes", c.hovered.fg, c.hovered.bg);
    paint("spot", "title", c.text, None);
    paint("spot", "tbl_col", c.directory, None);
    paint("spot", "tbl_cell", c.hovered.fg, c.hovered.bg);
    paint("pick", "active", c.hovered.fg, c.hovered.bg);
    paint("input", "title", c.text, None);
    paint("input", "selected", c.hovered.fg, c.hovered.bg);
    paint("notify", "title_info", c.info, None);
    paint("notify", "title_warn", c.warning, None);
    paint("notify", "title_error", c.error, None);

    // What kind each file is, by its name's color: yazi's own rules in the theme's colors.
    let rule = |key: &str, glob: &str, fg: Option<Color>, bg: Option<Color>, is: Option<&str>| {
        let mut rule = Table::new();
        rule.insert(key.into(), Value::String(glob.into()));
        if let Some(is) = is {
            rule.insert("is".into(), Value::String(is.into()));
        }
        if let Some(fg) = fg.and_then(color) {
            rule.insert("fg".into(), Value::String(fg));
        }
        if let Some(bg) = bg.and_then(color) {
            rule.insert("bg".into(), Value::String(bg));
        }
        Value::Table(rule)
    };
    let archive = "**/application/{zip,rar,7z*,tar,gzip,xz,zstd,bzip*,lzma,compress,archive,cpio,arj,xar,ms-cab*}";
    let rules = vec![
        rule("mime", "**/image/*", c.constant, None, None),
        rule("mime", "**/{audio,video}/*", c.keyword, None, None),
        rule("mime", archive, c.error, None, None),
        rule(
            "mime",
            "**/application/{pdf,doc,rtf}",
            c.function,
            None,
            None,
        ),
        rule("mime", "vfs/{absent,stale}", c.muted, None, None),
        rule("url", "*", None, c.error, Some("orphan")),
        rule("url", "*", c.added, None, Some("exec")),
        rule("url", "*", None, c.error, Some("dummy")),
        rule("url", "*/", None, c.error, Some("dummy")),
        rule("url", "*/", c.directory, None, None),
    ];
    let mut filetype = Table::new();
    filetype.insert("rules".into(), Value::Array(rules));
    theme.insert("filetype".into(), Value::Table(filetype));

    format!(
        "# Made by helix from its theme for the yazi beside it; yours is {}.\n{}",
        user_config_dir()
            .map(|dir| dir.join("theme.toml").display().to_string())
            .unwrap_or_else(|| "theme.toml".into()),
        toml::to_string(&theme).unwrap_or_default()
    )
}

/// The user's `yazi.toml`, with files opened by `$EDITOR` in the background: that `hx` hands
/// them over and is done, so yazi needn't leave the screen to it.
fn yazi_toml(user: Option<&str>) -> String {
    let mut config: Table = user.and_then(|text| text.parse().ok()).unwrap_or_default();
    let opener = config
        .entry("opener")
        .or_insert_with(|| Value::Table(Table::new()));
    if let Value::Table(opener) = opener {
        let edit: Value = toml::from_str::<Table>(
            r#"edit = [{ run = '"$EDITOR" %s', desc = "Open in helix", for = "unix" }]"#,
        )
        .expect("valid")["edit"]
            .clone();
        opener.insert("edit".into(), edit);
    }
    toml::to_string(&config).unwrap_or_default()
}

/// Makes `dir` a yazi config folder: the user's files, linked, and the theme made from
/// `colors`.
pub fn write_config(dir: &Path, colors: &Colors) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let user = user_config_dir();
    let (mut user_theme, mut user_config) = (None, None);
    if let Some(user) = user.as_deref().filter(|user| user.is_dir()) {
        for entry in std::fs::read_dir(user)?.flatten() {
            let name = entry.file_name();
            if name == "theme.toml" {
                user_theme = std::fs::read_to_string(entry.path()).ok();
                continue;
            }
            if name == "yazi.toml" {
                user_config = std::fs::read_to_string(entry.path()).ok();
                continue;
            }
            let _ = std::os::unix::fs::symlink(entry.path(), dir.join(&name));
        }
    }
    std::fs::write(dir.join("yazi.toml"), yazi_toml(user_config.as_deref()))?;
    std::fs::write(
        dir.join("theme.toml"),
        theme_toml(colors, user_theme.as_deref()),
    )
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn the_users_shapes_stay_the_colors_are_the_themes() {
        let theme: Theme = toml::from_str::<toml::Value>(
            r##"
            "ui.background" = { bg = "#101010" }
            "ui.text" = "#d1d1d1"
            "ui.menu.selected" = { fg = "white", bg = "#194176" }
            "ui.statusline" = { fg = "#cccccc", bg = "#1c1c1c" }
            "ui.statusline.normal" = { fg = "#cccccc", bg = "#333333" }
            "diff.plus" = "#4ca988"
            "type" = "#87c3ff"
            "##,
        )
        .unwrap()
        .into();
        let user = r##"
            [mgr]
            cwd = { fg = "cyan", bold = true }
            marker_symbol = "┃"
            [indicator]
            current = { reversed = true }
            padding = { open = "", close = "" }
        "##;
        let out: Table = theme_toml(&Colors::new(&theme), Some(user))
            .parse()
            .unwrap();
        let get = |section: &str, key: &str| out[section][key].clone();
        // the user's: the bold, the symbol, the pill
        assert_eq!(Value::Boolean(true), get("mgr", "cwd")["bold"]);
        assert_eq!(Value::String("┃".into()), get("mgr", "marker_symbol"));
        assert_eq!(
            Value::String("".into()),
            get("indicator", "padding")["open"]
        );
        // the theme's: every color
        assert_eq!(Value::String("#87c3ff".into()), get("mgr", "cwd")["fg"]);
        let current = get("indicator", "current");
        assert_eq!(Value::String("#194176".into()), current["bg"]);
        assert_eq!(Value::String("white".into()), current["fg"]);
        assert!(current.get("reversed").is_none());
        assert_eq!(
            Value::String("#333333".into()),
            get("mode", "normal_main")["bg"]
        );
        // directories in the theme's color, as yazi's last rule
        let rules = out["filetype"]["rules"].as_array().unwrap();
        assert_eq!(
            Some("#87c3ff"),
            rules.last().unwrap()["fg"].as_str(),
            "{rules:?}"
        );
    }
}
