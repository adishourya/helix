//! The command palette (`space ?`): the commands worth looking up, in groups (Git, Code, Files
//! …), found by typing any words of a command's group, name or description in any order:
//! `git stage`, `stage hunk`, `close buffer`.
//!
//! Left out: the motions and edits everyone presses without looking (`h` `j` `k` `l`, word
//! moves, insert-mode keys), select mode's `extend_*` twins, and the typed commands that only
//! repeat a command already listed.

use helix_view::graphics::Style;

use super::MappableCommand;
use crate::keymap::ReverseKeymap;

/// The groups, in the order the palette lists them before anything is typed.
pub const GROUPS: &[&str] = &[
    "Files",
    "Buffers",
    "Search",
    "Code",
    "Git",
    "Go to",
    "Selection",
    "Edit",
    "Clipboard",
    "Windows",
    "View",
    "Folds",
    "Notebook",
    "Debug",
    "Shell",
    "Editor",
    "Other",
];

/// The short palette (`=`): the commands worth looking up and nothing they repeat, in the
/// order it lists them. No writing, buffers, search, selections, edits or the clipboard: those
/// are keys you know. The explorer stands for its pickers, inline diff for `preview_hunk`.
pub const LEAN: &[&str] = &[
    // Code
    "peek_definition",
    "hover",
    "rename_symbol",
    "code_action",
    "code_lens",
    "goto_reference",
    "goto_implementation",
    "goto_type_definition",
    "lsp_or_syntax_symbol_picker",
    "lsp_or_syntax_workspace_symbol_picker",
    "goto_next_problem",
    "goto_prev_problem",
    "diagnostics_picker",
    "workspace_diagnostics_picker",
    "lsp-restart",
    // Git
    "toggle_inline_diff",
    "stage_hunk",
    "unstage_hunk",
    "revert_hunk",
    "blame_line",
    "changed_file_picker",
    // Notebook
    "notebook_run_cell",
    "notebook_run_all",
    "notebook_run_above",
    "notebook_interrupt",
    "notebook_restart",
    "notebook_clear_outputs",
    "toggle_cell_outputs",
    "kernel-shutdown",
    // Folds
    "toggle_fold",
    "fold_all",
    "unfold_all",
    // Files
    "toggle_explorer",
    "file_picker",
    "global_search",
    "global_replace",
    "jumplist_picker",
];

/// Commands that are keys you press, not things you look up.
const LEFT_OUT: &[&str] = &[
    "no_op",
    "move_char_left",
    "move_char_right",
    "move_line_up",
    "move_line_down",
    "move_visual_line_up",
    "move_visual_line_down",
    "move_next_word_start",
    "move_prev_word_start",
    "move_next_word_end",
    "move_prev_word_end",
    "move_next_long_word_start",
    "move_prev_long_word_start",
    "move_next_long_word_end",
    "move_prev_long_word_end",
    "move_next_sub_word_start",
    "move_prev_sub_word_start",
    "move_next_sub_word_end",
    "move_prev_sub_word_end",
    "find_till_char",
    "find_next_char",
    "till_prev_char",
    "find_prev_char",
    "page_up",
    "page_down",
    "half_page_up",
    "half_page_down",
    "page_cursor_up",
    "page_cursor_down",
    "page_cursor_half_up",
    "page_cursor_half_down",
    "scroll_up",
    "scroll_down",
    "insert_mode",
    "append_mode",
    "normal_mode",
    "select_mode",
    "exit_select_mode",
    "command_mode",
    "command_palette",
    "quick_palette",
    "smart_tab",
    "insert_tab",
    "insert_newline",
    "insert_char_interactive",
    "append_char_interactive",
    "delete_char_backward",
    "delete_char_forward",
    "delete_word_backward",
    "delete_word_forward",
    "kill_to_line_start",
    "kill_to_line_end",
    "commit_undo_checkpoint",
    "goto_next_tabstop",
    "goto_prev_tabstop",
    "ensure_selections_forward",
    // typed commands that a listed command already does, without needing arguments
    "noop",
    "earlier",
    "later",
    "vsplit",
    "hsplit",
    "vsplit-new",
    "hsplit-new",
    "buffer-next",
    "buffer-previous",
    "run-cell",
    "run-all-cells",
    "kernel-interrupt",
    "kernel-restart",
    "clear-outputs",
    "yank-join",
    "clipboard-yank",
    "clipboard-yank-join",
    "primary-clipboard-yank",
    "primary-clipboard-yank-join",
    "clipboard-paste-after",
    "clipboard-paste-before",
    "clipboard-paste-replace",
    "primary-clipboard-paste-after",
    "primary-clipboard-paste-before",
    "primary-clipboard-paste-replace",
    "goto",
    "insert-output",
    "append-output",
    "pipe",
    "pipe-to",
];

/// Whether the palette lists `name` (a static command's, or a typed one's without the `:`).
pub fn listed(name: &str) -> bool {
    // select mode's twins of the motions
    !(name.starts_with("extend_") || LEFT_OUT.contains(&name))
}

/// The group of a command, from its name: the first rule that fits.
pub fn group(name: &str) -> &'static str {
    let name = name.trim_end_matches('!').replace('-', "_");
    let has = |parts: &[&str]| parts.iter().any(|part| name.contains(part));
    let is = |names: &[&str]| names.contains(&name.as_str());
    if has(&["notebook", "cell", "kernel"]) {
        "Notebook"
    } else if has(&["fold"]) {
        "Folds"
    } else if has(&["dap_", "debug"]) {
        "Debug"
    } else if has(&["hunk", "blame", "diff", "changed_file"])
        || is(&[
            "goto_next_change",
            "goto_prev_change",
            "goto_first_change",
            "goto_last_change",
        ])
    {
        "Git"
    } else if has(&["explorer", "file", "directory"])
        || name.starts_with("write")
        || is(&[
            "open",
            "new",
            "read",
            "reload",
            "reload_all",
            "update",
            "move",
            "encoding",
            "line_ending",
        ])
    {
        "Files"
    } else if has(&["buffer"]) {
        "Buffers"
    } else if has(&[
        "definition",
        "declaration",
        "implementation",
        "reference",
        "symbol",
        "hover",
        "code_action",
        "diag",
        "problem",
        "signature",
        "lsp",
        "workspace",
        "format",
        "lens",
        "completion",
        "tree_sitter",
        "language",
    ]) {
        "Code"
    } else if has(&["shell", "run_shell", "suspend"]) {
        "Shell"
    } else if has(&["yank", "paste", "clipboard", "register"]) {
        "Clipboard"
    } else if has(&["search", "global_replace", "last_picker"]) {
        "Search"
    } else if has(&["align_view", "redraw", "theme"]) {
        "View"
    } else if has(&["view", "wclose", "wonly"])
        || name.starts_with("vsplit")
        || name.starts_with("hsplit")
    {
        "Windows"
    } else if has(&[
        "select",
        "selection",
        "keep_",
        "remove_",
        "trim_",
        "flip_",
        "collapse",
        "line_bounds",
    ]) || name.starts_with("rotate_selection")
    {
        "Selection"
    } else if has(&["goto", "jump", "match_brackets", "repeat_last_motion"])
        || name.starts_with("move_parent_node")
    {
        "Go to"
    } else if has(&[
        "insert",
        "append",
        "delete",
        "change",
        "replace",
        "indent",
        "comment",
        "case",
        "undo",
        "redo",
        "earlier",
        "later",
        "join",
        "surround",
        "increment",
        "decrement",
        "open_",
        "newline",
        "sort",
        "reflow",
        "reverse",
        "move_lines",
        "macro",
    ]) {
        "Edit"
    } else if has(&[
        "quit",
        "exit",
        "config",
        "option",
        "tutor",
        "log",
        "trust",
        "untrust",
        "exclude",
        "character_info",
        "echo",
    ]) {
        "Editor"
    } else {
        "Other"
    }
}

/// A command in the palette.
pub struct Item {
    pub command: MappableCommand,
    pub group: &'static str,
    /// What typing matches: the name, as written and in words, the group, the first line of
    /// the doc.
    search: String,
}

impl Item {
    pub fn new(command: MappableCommand) -> Self {
        let group = group(command.name());
        let words = command.name().replace(['_', '-'], " ");
        let doc = command.doc().lines().next().unwrap_or_default().to_string();
        // the name as written too (`:` and all), so `stage_hunk` and `:write-all` find themselves
        let mut item = Self {
            command,
            group,
            search: String::new(),
        };
        item.search = format!("{} {words} {group} {doc}", item.name());
        item
    }

    /// How it's written: `stage_hunk`, `:write`.
    pub fn name(&self) -> String {
        match &self.command {
            MappableCommand::Typable { name, .. } => format!(":{name}"),
            command => command.name().to_string(),
        }
    }

    pub fn search(&self) -> &str {
        &self.search
    }
}

/// What the palette's columns draw with.
pub struct Data {
    pub keymap: ReverseKeymap,
    pub group_style: Style,
}

/// The palette's commands: the listed ones, by group and then name.
pub fn items(commands: impl Iterator<Item = MappableCommand>) -> Vec<Item> {
    let mut items: Vec<Item> = commands
        .filter(|command| listed(command.name()))
        .map(Item::new)
        .collect();
    let rank = |group: &str| {
        GROUPS
            .iter()
            .position(|g| *g == group)
            .unwrap_or(GROUPS.len())
    };
    items.sort_by(|a, b| (rank(a.group), a.command.name()).cmp(&(rank(b.group), b.command.name())));
    items
}

/// The short palette's commands, in [`LEAN`]'s order.
pub fn lean_items(commands: impl Iterator<Item = MappableCommand>) -> Vec<Item> {
    let mut items: Vec<(usize, Item)> = commands
        .filter_map(|command| {
            let index = LEAN.iter().position(|name| *name == command.name())?;
            Some((index, Item::new(command)))
        })
        .collect();
    items.sort_by_key(|(index, _)| *index);
    items.into_iter().map(|(_, item)| item).collect()
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn commands_go_in_the_groups_people_look_in() {
        for (name, expected) in [
            ("stage_hunk", "Git"),
            ("blame_line", "Git"),
            ("goto_next_change", "Git"),
            ("toggle_inline_diff", "Git"),
            ("changed_file_picker", "Git"),
            ("file_picker", "Files"),
            ("toggle_explorer", "Files"),
            ("write-all", "Files"),
            ("reload", "Files"),
            ("buffer_picker", "Buffers"),
            ("buffer-close-others", "Buffers"),
            ("goto_definition", "Code"),
            ("peek_definition", "Code"),
            ("rename_symbol", "Code"),
            ("goto_next_problem", "Code"),
            ("lsp-restart", "Code"),
            ("global_search", "Search"),
            ("global_replace", "Search"),
            ("yank_to_clipboard", "Clipboard"),
            ("paste_clipboard_after", "Clipboard"),
            ("vsplit", "Windows"),
            ("jump_view_left", "Windows"),
            ("align_view_center", "View"),
            ("theme", "View"),
            ("split_selection", "Selection"),
            ("keep_primary_selection", "Selection"),
            ("goto_line", "Go to"),
            ("jump_backward", "Go to"),
            ("toggle_comments", "Edit"),
            ("surround_add", "Edit"),
            ("move_lines_up", "Edit"),
            ("notebook_run_cell", "Notebook"),
            ("toggle_fold", "Folds"),
            ("toggle_cell_outputs", "Notebook"),
            ("dap_launch", "Debug"),
            ("shell_pipe", "Shell"),
            ("quit-all", "Editor"),
            ("jumplist_picker", "Go to"),
            ("kernel-shutdown", "Notebook"),
            ("config-open", "Editor"),
        ] {
            assert_eq!(expected, group(name), "{name}");
        }
    }

    #[test]
    fn plain_motions_and_select_twins_are_left_out() {
        for name in [
            "move_char_left",
            "move_visual_line_down",
            "extend_line_up",
            "page_down",
        ] {
            assert!(!listed(name), "{name}");
        }
        for name in [
            "goto_definition",
            "move_lines_up",
            "move_parent_node_end",
            "write",
        ] {
            assert!(listed(name), "{name}");
        }
    }

    #[test]
    fn the_short_palette_names_real_commands_once() {
        let names: Vec<String> = MappableCommand::STATIC_COMMAND_LIST
            .iter()
            .map(|command| command.name().to_string())
            .chain(
                super::super::typed::TYPABLE_COMMAND_LIST
                    .iter()
                    .map(|command| command.name.to_string()),
            )
            .collect();
        for (i, name) in LEAN.iter().enumerate() {
            assert!(names.iter().any(|n| n == name), "no command {name}");
            assert!(!LEAN[..i].contains(name), "{name} twice");
            assert_ne!("Other", group(name), "{name}");
        }
    }

    #[test]
    fn every_listed_command_has_a_group() {
        let names = MappableCommand::STATIC_COMMAND_LIST
            .iter()
            .map(|command| command.name().to_string())
            .chain(
                super::super::typed::TYPABLE_COMMAND_LIST
                    .iter()
                    .map(|command| command.name.to_string()),
            )
            .filter(|name| listed(name));
        let other: Vec<String> = names.filter(|name| group(name) == "Other").collect();
        assert!(other.is_empty(), "no group: {other:?}");
    }
}
