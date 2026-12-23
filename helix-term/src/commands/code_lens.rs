//! Running code lenses: `space l`, or a click on one.

use std::path::{Path, PathBuf};
use std::time::Instant;

use helix_core::{Selection, Transaction};
use helix_event::{cancelable_future, TaskController};
use helix_lsp::{lsp, LanguageServerId};
use helix_view::{
    code_lens::{CodeLens, CodeLensAction},
    document::BufferRole,
    editor::Action,
    DocumentId, Editor,
};
use tokio::io::AsyncReadExt;

use super::Context;
use crate::{job, ui};

struct LensItem(CodeLens);

impl ui::menu::Item for LensItem {
    type Data = ();
    fn format(&self, _data: &Self::Data) -> tui::widgets::Row<'_> {
        self.0.title.as_str().into()
    }
}

/// Runs the code lens on the cursor's line, or lets you choose one if there are several.
pub fn code_lens(cx: &mut Context) {
    let (view, doc) = current_ref!(cx.editor);
    let text = doc.text().slice(..);
    let line = doc.selection(view.id).primary().cursor_line(text);
    let lenses: Vec<CodeLens> = doc
        .code_lenses
        .iter()
        .filter(|lens| lens.line(text) == line)
        .cloned()
        .collect();
    match lenses.len() {
        0 => cx.editor.set_status("No code lens on this line"),
        1 => run_lens(cx.editor, lenses.into_iter().next().unwrap()),
        _ => {
            let select = ui::Select::new(
                "Run",
                lenses.into_iter().map(LensItem),
                (),
                |editor, item, event| {
                    if event == ui::PromptEvent::Validate {
                        run_lens(editor, item.0.clone());
                    }
                },
            );
            cx.push_layer(Box::new(select));
        }
    }
}

pub fn run_lens(editor: &mut Editor, lens: CodeLens) {
    match lens.action {
        CodeLensAction::Shell { command, cwd } => run_shell(editor, command, &cwd),
        CodeLensAction::Lsp { server, lens } => run_lsp_lens(editor, server, *lens),
    }
}

fn run_lsp_lens(editor: &mut Editor, server: LanguageServerId, lens: lsp::CodeLens) {
    let Some(command) = lens.command else {
        return;
    };
    let arguments = command.arguments.clone().unwrap_or_default();
    match command.command.as_str() {
        // rust-analyzer's lenses run commands of its VS Code extension: do what they do.
        "rust-analyzer.runSingle" | "rust-analyzer.debugSingle" => {
            match arguments.first().and_then(runnable_command) {
                Some((command, cwd)) => run_shell(editor, command, &cwd),
                None => editor.set_error("Can't run this runnable"),
            }
        }
        // A reference count: (document, position, locations), from rust-analyzer and pyrefly.
        "rust-analyzer.showReferences"
        | "editor.action.showReferences"
        | "pyrefly.showReferences" => {
            let locations: Vec<lsp::Location> = arguments
                .get(2)
                .and_then(|locations| serde_json::from_value(locations.clone()).ok())
                .unwrap_or_default();
            let Some(offset_encoding) = editor
                .language_server_by_id(server)
                .map(|server| server.offset_encoding())
            else {
                return;
            };
            if locations.is_empty() {
                editor.set_status("No locations");
                return;
            }
            job::dispatch_blocking(move |editor, compositor| {
                super::lsp::show_locations(editor, compositor, locations, offset_encoding);
            });
        }
        _ => editor.execute_lsp_command(command, server),
    }
}

/// The shell command and directory of a rust-analyzer runnable (`cargo test ...`).
fn runnable_command(runnable: &serde_json::Value) -> Option<(String, PathBuf)> {
    let args = runnable.get("args")?;
    let strings = |key: &str| -> Vec<String> {
        args.get(key)
            .and_then(|v| v.as_array())
            .map(|values| {
                values
                    .iter()
                    .filter_map(|v| v.as_str().map(shell_word))
                    .collect()
            })
            .unwrap_or_default()
    };
    let cwd = args
        .get("cwd")
        .or_else(|| args.get("workspaceRoot"))
        .and_then(|v| v.as_str())
        .map(PathBuf::from)?;
    let mut command = String::new();
    if let Some(env) = args.get("environment").and_then(|v| v.as_object()) {
        for (key, value) in env {
            if let Some(value) = value.as_str() {
                command.push_str(&format!("{key}={} ", shell_word(value)));
            }
        }
    }
    match runnable.get("kind").and_then(|v| v.as_str()) {
        Some("cargo") => {
            let cargo = args
                .get("overrideCargo")
                .and_then(|v| v.as_str())
                .unwrap_or("cargo");
            command.push_str(cargo);
            for arg in strings("cargoArgs") {
                command.push(' ');
                command.push_str(&arg);
            }
            let executable = strings("executableArgs");
            if !executable.is_empty() {
                command.push_str(" --");
                for arg in executable {
                    command.push(' ');
                    command.push_str(&arg);
                }
            }
        }
        Some("shell") => {
            command.push_str(&shell_word(args.get("program")?.as_str()?));
            for arg in strings("args") {
                command.push(' ');
                command.push_str(&arg);
            }
        }
        _ => return None,
    }
    Some((command, cwd))
}

fn shell_word(text: &str) -> String {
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

/// Runs a shell command: in the terminal of `editor.code-lens.terminal`, or in the `[run]`
/// buffer, in a split below, where its output streams in. A new run stops the one before.
pub fn run_shell(editor: &mut Editor, command: String, cwd: &Path) {
    let config = editor.config();
    let shell = config.shell.clone();
    if shell.is_empty() {
        editor.set_error("No shell set (`editor.shell`)");
        return;
    }
    if !config.code_lens.terminal.is_empty() {
        let terminal = &config.code_lens.terminal;
        let script = format!("cd {} && {command}", shell_word(&cwd.to_string_lossy()));
        let spawned = std::process::Command::new(&terminal[0])
            .args(&terminal[1..])
            .args(&shell)
            .arg(script)
            .current_dir(cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match spawned {
            Ok(_) => editor.set_status(format!("Running {command}")),
            Err(err) => editor.set_error(format!("Failed to start {}: {err}", terminal[0])),
        }
        return;
    }

    let source_view = editor.tree.focus;
    let existing = editor
        .documents()
        .find(|doc| matches!(doc.role, Some(BufferRole::Run(_))))
        .map(|doc| doc.id());
    let doc_id = match existing {
        Some(doc) => {
            if !editor.tree.views().any(|(view, _)| view.doc == doc) {
                editor.switch(doc, Action::HorizontalSplit);
            }
            doc
        }
        None => {
            let doc = editor.new_file(Action::HorizontalSplit);
            doc_mut!(editor, &doc).role = Some(BufferRole::Run(TaskController::new()));
            doc
        }
    };
    editor.focus(source_view);
    let header = format!("$ {command}\n\n");
    replace_text(editor, doc_id, &header);

    // Stops the previous run (dropping its child kills it).
    let Some(BufferRole::Run(controller)) = &mut doc_mut!(editor, &doc_id).role else {
        return;
    };
    let cancel = controller.restart();

    let mut child = match tokio::process::Command::new(&shell[0])
        .args(&shell[1..])
        .arg(&command)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(child) => child,
        Err(err) => {
            append_text(editor, doc_id, &format!("failed to start: {err}\n"));
            return;
        }
    };
    let started = Instant::now();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    for mut stream in [
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>),
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut buf = vec![0; 8192];
            while let Ok(n) = stream.read(&mut buf).await {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);

    tokio::spawn(async move {
        let output = async {
            let mut pending = Vec::new();
            loop {
                // Batch what comes within a few milliseconds into one edit.
                let chunk =
                    tokio::time::timeout(std::time::Duration::from_millis(30), rx.recv()).await;
                match chunk {
                    Ok(Some(bytes)) => {
                        pending.extend_from_slice(&bytes);
                        if pending.len() < 64 * 1024 {
                            continue;
                        }
                    }
                    Ok(None) => break,
                    Err(_timeout) => {}
                }
                if !pending.is_empty() {
                    let text = String::from_utf8_lossy(&std::mem::take(&mut pending)).into_owned();
                    job::dispatch(move |editor, _| append_text(editor, doc_id, &text)).await;
                }
            }
            if !pending.is_empty() {
                let text = String::from_utf8_lossy(&pending).into_owned();
                job::dispatch(move |editor, _| append_text(editor, doc_id, &text)).await;
            }
            child.wait().await
        };
        let footer = match cancelable_future(output, &cancel).await {
            Some(Ok(status)) => {
                let time = started.elapsed().as_secs_f64();
                match status.code() {
                    Some(code) => format!("\n[exited with {code} after {time:.1}s]\n"),
                    None => format!("\n[killed after {time:.1}s]\n"),
                }
            }
            Some(Err(err)) => format!("\n[{err}]\n"),
            // Another run took over (dropping the child kills it).
            None => return,
        };
        job::dispatch(move |editor, _| append_text(editor, doc_id, &footer)).await;
    });
}

fn replace_text(editor: &mut Editor, doc_id: DocumentId, text: &str) {
    let Some(view_id) = editor
        .tree
        .views()
        .find(|(view, _)| view.doc == doc_id)
        .map(|(view, _)| view.id)
    else {
        return;
    };
    let Some(doc) = editor.documents.get_mut(&doc_id) else {
        return;
    };
    let len = doc.text().len_chars();
    let transaction = Transaction::change(doc.text(), std::iter::once((0, len, Some(text.into()))))
        .with_selection(Selection::point(text.chars().count()));
    doc.apply(&transaction, view_id);
    doc.append_changes_to_history(editor.tree.get_mut(view_id));
    doc.reset_modified();
}

/// Appends to the `[run]` buffer, following the output if its cursor is at the end.
fn append_text(editor: &mut Editor, doc_id: DocumentId, text: &str) {
    let views: Vec<_> = editor
        .tree
        .views()
        .filter(|(view, _)| view.doc == doc_id)
        .map(|(view, _)| view.id)
        .collect();
    let Some(&view_id) = views.first() else {
        return;
    };
    let Some(doc) = editor.documents.get_mut(&doc_id) else {
        return;
    };
    let end = doc.text().len_chars();
    let following: Vec<_> = views
        .iter()
        .copied()
        .filter(|&view| {
            doc.selection(view).primary().cursor(doc.text().slice(..)) >= end.saturating_sub(1)
        })
        .collect();
    let transaction =
        Transaction::change(doc.text(), std::iter::once((end, end, Some(text.into()))));
    doc.apply(&transaction, view_id);
    let new_end = doc.text().len_chars();
    for &view in &following {
        doc.set_selection(view, Selection::point(new_end));
    }
    doc.append_changes_to_history(editor.tree.get_mut(view_id));
    doc.reset_modified();
    for view in following {
        editor.ensure_cursor_in_view(view);
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use serde_json::json;

    #[test]
    fn rust_analyzer_runnables_become_cargo_commands() {
        let runnable = json!({
            "label": "test tests::it_works",
            "kind": "cargo",
            "args": {
                "workspaceRoot": "/home/me/crate",
                "cwd": "/home/me/crate",
                "cargoArgs": ["test", "--package", "demo", "--lib"],
                "executableArgs": ["tests::it_works", "--exact", "--show-output"],
                "environment": {"RUST_BACKTRACE": "short"},
            },
        });
        assert_eq!(
            runnable_command(&runnable),
            Some((
                "RUST_BACKTRACE=short cargo test --package demo --lib -- tests::it_works --exact --show-output"
                    .to_string(),
                PathBuf::from("/home/me/crate")
            ))
        );
        let shell = json!({
            "kind": "shell",
            "args": {"cwd": "/w", "program": "cargo", "args": ["run", "--bin", "my app"]},
        });
        assert_eq!(
            runnable_command(&shell),
            Some(("cargo run --bin 'my app'".to_string(), PathBuf::from("/w")))
        );
    }
}
