//! Running notebook cells in a Jupyter kernel.
//!
//! The kernel is started and talked to by a small Python bridge (`kernel_bridge.py`, run with
//! `python -c`) using `jupyter_client`, which comes with `ipykernel`. Helix and the bridge
//! exchange JSON lines over the bridge's stdin and stdout; see the script for the protocol.
//! Closing the bridge's stdin, e.g. when the kernel is dropped or Helix exits, shuts the
//! kernel down.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

use crate::DocumentId;

const BRIDGE: &str = include_str!("kernel_bridge.py");

/// A message from the bridge.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum KernelEvent {
    /// The kernel started or restarted.
    Ready,
    /// The kernel started running a request.
    Started { id: u64 },
    /// An nbformat output of a request.
    Output { id: u64, output: Value },
    /// The request's outputs so far should be cleared, before its next output if `wait`.
    ClearOutput {
        id: u64,
        #[serde(default)]
        wait: bool,
    },
    /// The request finished (or was aborted, after an error or a restart).
    Done {
        id: u64,
        status: String,
        #[serde(default)]
        execution_count: Option<u64>,
    },
    /// The bridge can't run a kernel, e.g. because ipykernel isn't installed.
    Fatal { message: String },
    /// The bridge stopped. Not sent by the bridge itself.
    #[serde(skip)]
    Exited,
}

/// A running kernel of a document.
#[derive(Debug)]
pub struct Kernel {
    requests: UnboundedSender<String>,
    next_id: u64,
    /// Queued and running requests, to the key of the cell they belong to.
    pub runs: HashMap<u64, u64>,
    /// Whether the kernel finished starting.
    pub ready: bool,
    /// Requests whose outputs are cleared once their next output arrives.
    pub clear_on_output: HashSet<u64>,
}

impl Kernel {
    /// Starts the bridge with `python` in `cwd`. Events are sent to `events` with `doc`.
    pub fn start(
        python: &[String],
        cwd: &Path,
        doc: DocumentId,
        events: UnboundedSender<(DocumentId, KernelEvent)>,
    ) -> anyhow::Result<Self> {
        let (program, args) = python
            .split_first()
            .ok_or_else(|| anyhow::anyhow!("no python configured"))?;
        let mut child = tokio::process::Command::new(program)
            .args(args)
            .args(["-u", "-c", BRIDGE])
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| anyhow::anyhow!("failed to run `{program}`: {err}"))?;

        let mut stdin = child.stdin.take().expect("stdin is piped");
        let (requests, mut requests_rx) = unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = requests_rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
            // Dropping stdin tells the bridge to shut the kernel down.
        });

        let stdout = child.stdout.take().expect("stdout is piped");
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                match serde_json::from_str::<KernelEvent>(&line) {
                    Ok(event) => {
                        let _ = events.send((doc, event));
                    }
                    Err(err) => {
                        log::warn!("unexpected message from the kernel bridge {line:?}: {err}")
                    }
                }
            }
            let _ = events.send((doc, KernelEvent::Exited));
            let _ = child.wait().await;
        });

        Ok(Self {
            requests,
            next_id: 1,
            runs: HashMap::new(),
            ready: false,
            clear_on_output: HashSet::new(),
        })
    }

    fn send(&self, request: Value) {
        let _ = self.requests.send(request.to_string() + "\n");
    }

    /// Queues `code` to run for the cell with `cell_key`. Returns the request's id.
    pub fn execute(&mut self, code: &str, cell_key: u64) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.runs.insert(id, cell_key);
        self.send(json!({"op": "execute", "id": id, "code": code}));
        id
    }

    pub fn interrupt(&self) {
        self.send(json!({"op": "interrupt"}));
    }

    /// Restarts the kernel, interrupting the running code and aborting queued code.
    pub fn restart(&mut self) {
        self.interrupt();
        self.send(json!({"op": "restart"}));
        self.ready = false;
    }
}

/// The command to run Python with: `setting` split at whitespace, or for `auto` the closest
/// `.venv` from `dir` upwards, then `$VIRTUAL_ENV`, then `python3`.
pub fn python_command(setting: &str, dir: &Path) -> Vec<String> {
    if setting != "auto" {
        return setting.split_whitespace().map(str::to_string).collect();
    }
    let venv_python = |venv: &Path| -> Option<PathBuf> {
        [
            venv.join("bin").join("python"),
            venv.join("Scripts").join("python.exe"),
        ]
        .into_iter()
        .find(|python| python.is_file())
    };
    let python = dir
        .ancestors()
        .find_map(|dir| venv_python(&dir.join(".venv")))
        .or_else(|| venv_python(Path::new(&std::env::var_os("VIRTUAL_ENV")?)))
        .map(|python| python.to_string_lossy().into_owned())
        .unwrap_or_else(|| "python3".to_string());
    vec![python]
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn parses_events() {
        let parse = |line: &str| serde_json::from_str::<KernelEvent>(line).unwrap();
        assert_eq!(KernelEvent::Ready, parse(r#"{"event": "ready"}"#));
        assert_eq!(
            KernelEvent::Started { id: 2 },
            parse(r#"{"event": "started", "id": 2}"#)
        );
        assert_eq!(
            KernelEvent::Done {
                id: 2,
                status: "ok".into(),
                execution_count: Some(5)
            },
            parse(r#"{"event": "done", "id": 2, "status": "ok", "execution_count": 5}"#)
        );
        assert_eq!(
            KernelEvent::Done {
                id: 3,
                status: "aborted".into(),
                execution_count: None
            },
            parse(r#"{"event": "done", "id": 3, "status": "aborted"}"#)
        );
        assert_eq!(
            KernelEvent::ClearOutput { id: 1, wait: true },
            parse(r#"{"event": "clear_output", "id": 1, "wait": true}"#)
        );
    }

    #[test]
    fn finds_python() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let notebooks = project.join("notebooks");
        std::fs::create_dir_all(&notebooks).unwrap();
        assert_eq!(
            vec!["custom", "-X", "dev"],
            python_command("custom -X dev", &notebooks)
        );

        let python = project.join(".venv").join("bin").join("python");
        std::fs::create_dir_all(python.parent().unwrap()).unwrap();
        std::fs::write(&python, "").unwrap();
        assert_eq!(
            vec![python.to_string_lossy().into_owned()],
            python_command("auto", &notebooks)
        );
    }
}
