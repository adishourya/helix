//! Running cells, against a fake kernel bridge (`notebook_kernel_fake.py`).

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use helix_term::application::Application;
use helix_view::doc;
use helix_view::notebook::CellStatus;

use super::*;

const FAKE_BRIDGE: &str = include_str!("notebook_kernel_fake.py");

/// A directory with a `python` that runs the fake bridge, or `None` without `python3`.
fn fake_python(dir: &Path, script: &str) -> Option<String> {
    helix_stdx::env::which("python3").ok()?;
    let bridge = dir.join("bridge.py");
    std::fs::write(&bridge, script).unwrap();
    let python = dir.join("python");
    // Ignores the arguments, which are the real bridge.
    std::fs::write(
        &python,
        format!("#!/bin/sh\nexec python3 -u {}\n", bridge.display()),
    )
    .unwrap();
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();
    Some(python.to_string_lossy().into_owned())
}

fn app_with(python: &str, path: &Path) -> anyhow::Result<Application> {
    let mut config = test_config();
    config.editor.notebook.python = python.to_string();
    AppBuilder::new()
        .with_config(config)
        .with_file(path, None)
        .build()
}

fn outputs(app: &Application, cell: usize) -> Vec<serde_json::Value> {
    doc!(app.editor).notebook.as_ref().unwrap().cells()[cell]
        .outputs
        .clone()
}

fn execution_count(app: &Application, cell: usize) -> Option<u64> {
    doc!(app.editor).notebook.as_ref().unwrap().cells()[cell].execution_count
}

fn notebook(dir: &Path, text: &str) -> std::path::PathBuf {
    let path = dir.join("test.ipynb");
    let mut file = std::fs::File::create(&path).unwrap();
    let cells: Vec<serde_json::Value> = text
        .split("\n# %%\n")
        .map(|source| {
            serde_json::json!({
                "cell_type": "code", "metadata": {}, "execution_count": null,
                "outputs": [], "source": source,
            })
        })
        .collect();
    let json =
        serde_json::json!({"cells": cells, "metadata": {}, "nbformat": 4, "nbformat_minor": 5});
    file.write_all(json.to_string().as_bytes()).unwrap();
    path
}

#[tokio::test(flavor = "multi_thread")]
async fn run_cell_shows_and_saves_outputs() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let Some(python) = fake_python(dir.path(), FAKE_BRIDGE) else {
        return Ok(());
    };
    let path = notebook(dir.path(), "print('hi')\n# %%\nprint('there')");
    let mut app = app_with(&python, &path)?;
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("j:run-cell<ret>"),
                Some(&|app| {
                    // The two parts of the stream were merged.
                    assert_eq!(
                        vec![serde_json::json!({"output_type": "stream", "name": "stdout", "text": "hi\n"})],
                        outputs(app, 0)
                    );
                    assert_eq!(Some(1), execution_count(app, 0));
                    assert_eq!(None, execution_count(app, 1));
                    assert!(doc!(app.editor).is_modified());
                    let screen = screen_lines(app);
                    assert!(screen.iter().any(|line| line.ends_with("─ [1]")), "{screen:#?}");
                    assert!(screen.iter().any(|line| line.ends_with("│ hi")), "{screen:#?}");
                }),
            ),
            (
                Some(":w<ret>"),
                Some(&|app| assert!(!doc!(app.editor).is_modified())),
            ),
        ],
        false,
    )
    .await?;
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    assert_eq!(1, json["cells"][0]["execution_count"]);
    assert_eq!(
        serde_json::json!(["hi\n"]),
        json["cells"][0]["outputs"][0]["text"]
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn run_all_with_errors_and_aborts() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let Some(python) = fake_python(dir.path(), FAKE_BRIDGE) else {
        return Ok(());
    };
    let path = notebook(
        dir.path(),
        "print('a')\n# %%\nraise\n# %%\nx = 1 #abort\n# %%\nclear",
    );
    let mut app = app_with(&python, &path)?;
    test_key_sequence(
        &mut app,
        Some(":run-all-cells<ret>"),
        Some(&|app| {
            assert_eq!(Some(1), execution_count(app, 0));
            assert_eq!("error", outputs(app, 1)[0]["output_type"]);
            assert_eq!(Some(2), execution_count(app, 1));
            // Aborted: no outputs or count.
            assert!(outputs(app, 2).is_empty());
            assert_eq!(None, execution_count(app, 2));
            // `clear_output(wait=True)` cleared the output when the next one arrived.
            assert_eq!(serde_json::json!("b\n"), outputs(app, 3)[0]["text"]);
            assert_eq!(1, outputs(app, 3).len());
            let cells = doc!(app.editor).notebook.as_ref().unwrap().cells().to_vec();
            assert!(cells.iter().all(|cell| cell.status == CellStatus::Idle));
            let screen = screen_lines(app);
            assert!(
                screen
                    .iter()
                    .any(|line| line.ends_with("│ ValueError: bad")),
                "{screen:#?}"
            );
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn interrupt_and_edit_while_running() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let Some(python) = fake_python(dir.path(), FAKE_BRIDGE) else {
        return Ok(());
    };
    let path = notebook(dir.path(), "x = 1\n# %%\nsleep");
    let mut app = app_with(&python, &path)?;
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("ge:run-cell<ret>"),
                Some(&|app| {
                    let notebook = doc!(app.editor).notebook.as_ref().unwrap();
                    assert_eq!(CellStatus::Running, notebook.cells()[1].status);
                    let screen = screen_lines(app);
                    assert!(
                        screen.iter().any(|line| line.ends_with("─ [*]")),
                        "{screen:#?}"
                    );
                }),
            ),
            // Typing above the running cell keeps its outputs attached to it.
            (Some("ggjOimport os<esc>"), None),
            (
                Some(":kernel-interrupt<ret>"),
                Some(&|app| {
                    assert_eq!("KeyboardInterrupt", outputs(app, 1)[0]["ename"]);
                    assert!(outputs(app, 0).is_empty());
                }),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn scripts_run_without_saving_outputs() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let Some(python) = fake_python(dir.path(), FAKE_BRIDGE) else {
        return Ok(());
    };
    let path = dir.path().join("script.py");
    std::fs::write(&path, "import os\n#%%\nprint('x')\n")?;
    let mut app = app_with(&python, &path)?;
    test_key_sequence(
        &mut app,
        Some("ge:run-cell<ret>"),
        Some(&|app| {
            assert_eq!(serde_json::json!("x\n"), outputs(app, 1)[0]["text"]);
            assert!(!doc!(app.editor).is_modified());
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn run_and_next_adds_a_cell() -> anyhow::Result<()> {
    use helix_core::hashmap;
    use helix_term::keymap;
    use helix_view::document::Mode;

    let dir = tempfile::tempdir()?;
    let Some(python) = fake_python(dir.path(), FAKE_BRIDGE) else {
        return Ok(());
    };
    let path = notebook(dir.path(), "print('a')\n# %%\nprint('b')");
    let mut config = test_config();
    config.editor.notebook.python = python;
    config.keys.insert(
        Mode::Normal,
        keymap!({"Normal mode" "C-r" => notebook_run_cell_and_next,}),
    );
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_file(&path, None)
        .build()?;
    test_key_sequence(
        &mut app,
        Some("j<C-r><C-r>"),
        Some(&|app| {
            let doc = doc!(app.editor);
            assert_eq!(Some(2), execution_count(app, 1));
            assert_eq!(3, doc.notebook.as_ref().unwrap().cells().len());
            let text = doc.text().to_string();
            assert!(text.ends_with("print('b')\n\n# %%\n"), "{text:?}");
            // The cursor is in the new cell.
            let cursor = doc
                .selection(helix_view::view!(app.editor).id)
                .primary()
                .cursor(doc.text().slice(..));
            assert_eq!(doc.text().len_lines() - 1, doc.text().char_to_line(cursor));
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_ipykernel_is_reported() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let fatal = r#"
import json, sys
print(json.dumps({"event": "fatal", "message": "ipykernel is not installed for python"}), flush=True)
sys.exit(1)
"#;
    let Some(python) = fake_python(dir.path(), fatal) else {
        return Ok(());
    };
    let path = notebook(dir.path(), "print('a')");
    let mut app = app_with(&python, &path)?;
    test_key_sequence(
        &mut app,
        Some(":run-cell<ret>"),
        Some(&|app| {
            let (message, severity) = app.editor.get_status().unwrap();
            assert_eq!(&helix_view::editor::Severity::Error, severity);
            assert!(message.contains("ipykernel is not installed"), "{message}");
            assert!(app.editor.kernels.is_empty());
            let notebook = doc!(app.editor).notebook.as_ref().unwrap();
            assert_eq!(CellStatus::Idle, notebook.cells()[0].status);
        }),
        false,
    )
    .await
}

/// Runs cells in a real IPython kernel with the real bridge, if `HELIX_TEST_KERNEL_PYTHON` is a
/// Python with ipykernel and matplotlib installed (e.g. `.venv/bin/python` after
/// `uv pip install ipykernel matplotlib`).
#[tokio::test(flavor = "multi_thread")]
async fn real_kernel() -> anyhow::Result<()> {
    let Some(python) = std::env::var_os("HELIX_TEST_KERNEL_PYTHON") else {
        return Ok(());
    };
    let dir = tempfile::tempdir()?;
    let path = notebook(
        dir.path(),
        "x = 41\nx + 1\n# %%\nimport matplotlib.pyplot as plt\nplt.plot([1, 2, 3])\nplt.show()\n# %%\nprint(undefined)",
    );
    let mut app = app_with(&python.to_string_lossy(), &path)?;

    use helix_view::input::parse_macro;
    use tokio_stream::wrappers::UnboundedReceiverStream;
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut events = UnboundedReceiverStream::new(rx);
    for key in parse_macro(":run-all-cells<ret>")? {
        tx.send(Ok(termina::event::Event::Key(key.into())))?;
    }
    // Starting a kernel takes a moment: wait for all cells to finish.
    for _ in 0..100 {
        app.event_loop_until_idle(&mut events).await;
        if execution_count(&app, 2).is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert_eq!(
        serde_json::json!("42"),
        outputs(&app, 0)[0]["data"]["text/plain"]
    );
    assert!(outputs(&app, 1)[0]["data"]["image/png"].is_string());
    assert_eq!("NameError", outputs(&app, 2)[0]["ename"]);
    assert_eq!(Some(3), execution_count(&app, 2));
    Ok(())
}
