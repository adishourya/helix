//! Code lenses: actions shown on a virtual line above the line they belong to, like `▶ Run`
//! above a script's main block or `3 references` above a function.
//!
//! They come from language servers (`textDocument/codeLens`) and from the language's
//! `runnables.scm` query, whose matches run the shell commands in its `runnables` table.

use std::path::PathBuf;

use helix_core::{text_annotations::LineAnnotation, RopeSlice};
use helix_lsp::{lsp, LanguageServerId};

#[derive(Debug, Clone)]
pub struct CodeLens {
    /// A position in the lens' line, moved along with edits.
    pub pos: usize,
    pub title: String,
    pub action: CodeLensAction,
}

#[derive(Debug, Clone)]
pub enum CodeLensAction {
    /// A language server's lens, with its command once it is resolved.
    Lsp {
        server: LanguageServerId,
        lens: Box<lsp::CodeLens>,
    },
    /// A shell command, from the language's `runnables`.
    Shell { command: String, cwd: PathBuf },
}

impl CodeLens {
    pub fn line(&self, text: RopeSlice) -> usize {
        text.char_to_line(self.pos.min(text.len_chars()))
    }
}

/// The lines with lenses, each once, in order.
pub fn lens_lines(lenses: &[CodeLens], text: RopeSlice) -> Vec<usize> {
    let mut lines: Vec<usize> = lenses.iter().map(|lens| lens.line(text)).collect();
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// Reserves a row above each line with lenses: below the line before it. The lenses of the
/// first line go at its end instead.
pub struct CodeLensAnnotations {
    /// The last character (the line break) of the lines before lines with lenses.
    anchors: Vec<usize>,
    next: usize,
    pending: usize,
}

impl CodeLensAnnotations {
    pub fn new(lenses: &[CodeLens], text: RopeSlice) -> Self {
        let anchors = lens_lines(lenses, text)
            .into_iter()
            .filter(|&line| line > 0)
            .map(|line| text.line_to_char(line) - 1)
            .collect();
        Self {
            anchors,
            next: 0,
            pending: 0,
        }
    }

    fn next_anchor(&self) -> usize {
        self.anchors.get(self.next).copied().unwrap_or(usize::MAX)
    }
}

impl LineAnnotation for CodeLensAnnotations {
    fn reset_pos(&mut self, char_idx: usize) -> usize {
        self.next = self.anchors.partition_point(|&anchor| anchor < char_idx);
        self.pending = 0;
        self.next_anchor()
    }

    fn skip_concealed_anchors(&mut self, conceal_end_char_idx: usize) -> usize {
        // The lenses of folded lines are hidden with them, but for the line after the fold:
        // its lens row comes after the fold's line.
        while let Some(&anchor) = self.anchors.get(self.next) {
            if anchor >= conceal_end_char_idx {
                break;
            }
            if anchor + 1 == conceal_end_char_idx {
                self.pending = 1;
            }
            self.next += 1;
        }
        self.next_anchor()
    }

    fn process_anchor(
        &mut self,
        _grapheme: &helix_core::doc_formatter::FormattedGrapheme,
    ) -> usize {
        if self.next < self.anchors.len() {
            self.pending = 1;
            self.next += 1;
        }
        self.next_anchor()
    }

    fn insert_virtual_lines(
        &mut self,
        _line_end_char_idx: usize,
        _line_end_visual_pos: helix_core::Position,
        _doc_line: usize,
    ) -> helix_core::Position {
        helix_core::Position::new(std::mem::take(&mut self.pending), 0)
    }
}

/// Fills a runnable's command template: `{file}`, `{dir}` and `{root}` (shell-quoted paths),
/// `{name}`, `{path}` (the names of the enclosing definitions and the runnable's, joined by
/// `::`, as in pytest's and cargo's test paths) and `{line}` (1-based).
pub fn expand_command(
    template: &str,
    file: &std::path::Path,
    root: &std::path::Path,
    name: &str,
    path: &str,
    line: usize,
) -> String {
    let quote = |path: &std::path::Path| shell_quote(&path.to_string_lossy());
    let dir = file.parent().unwrap_or(root);
    let mut out = String::with_capacity(template.len() + 64);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        match &after[..end] {
            "file" => out.push_str(&quote(file)),
            "dir" => out.push_str(&quote(dir)),
            "root" => out.push_str(&quote(root)),
            "name" => out.push_str(&shell_quote(name)),
            "path" => out.push_str(&shell_quote(path)),
            "line" => out.push_str(&(line + 1).to_string()),
            other => {
                out.push('{');
                out.push_str(other);
                out.push('}');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Quotes `text` for a POSIX shell when it needs it.
fn shell_quote(text: &str) -> String {
    if !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c))
    {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use std::path::Path;

    #[test]
    fn commands_are_expanded() {
        let file = Path::new("/home/me/my project/test_shapes.py");
        let root = Path::new("/home/me/my project");
        assert_eq!(
            expand_command(
                "python3 -m pytest {file}::{path}",
                file,
                root,
                "test_area",
                "TestSquare::test_area",
                9
            ),
            "python3 -m pytest '/home/me/my project/test_shapes.py'::TestSquare::test_area"
        );
        assert_eq!(
            expand_command("cd {dir} && echo {line} {unknown}", file, root, "", "", 9),
            "cd '/home/me/my project' && echo 10 {unknown}"
        );
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }
}
