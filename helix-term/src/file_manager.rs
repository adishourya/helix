//! yazi beside a client of the server (`editor.server.yazi`), in a block of the Rex window the
//! client is in. Its files open in that client (see `server::SERVER`), and it goes when the
//! client does.

use std::collections::BTreeMap;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use anyhow::{Context, Result};
use helix_view::editor::{Side, YaziConfig};
use helix_view::Theme;
use serde_json::{json, Value};

mod yazi_theme;

/// The block beside the client there is now.
struct Block {
    session: String,
    id: String,
    /// yazi's, for `ya`.
    client_id: String,
}

enum Beside {
    Nothing,
    /// Being made. It isn't wanted any more if this changes meanwhile.
    Coming(u64),
    Open(Block),
}

static BESIDE: Mutex<(u64, Beside)> = Mutex::new((0, Beside::Nothing));

fn rex(env: &BTreeMap<String, String>) -> Command {
    let program = env
        .get("REX_BIN_DIR")
        .map(|dir| Path::new(dir).join("rex"))
        .filter(|rex| rex.is_file())
        .unwrap_or_else(|| "rex".into());
    let mut command = Command::new(program);
    command.arg("--autostart=false").stdin(Stdio::null());
    match env.get("REX_SERVER") {
        Some(server) => command.env("REX_SERVER", server),
        None => command.env_remove("REX_SERVER"),
    };
    command
}

fn ask(mut command: Command) -> Result<Value> {
    let out = command.output().context("can't run rex")?;
    anyhow::ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(serde_json::from_slice(&out.stdout)?)
}

fn call(env: &BTreeMap<String, String>, method: &str, args: Value) -> Command {
    let mut command = rex(env);
    command.args(["api", "call", method, &args.to_string()]);
    command.stdout(Stdio::null()).stderr(Stdio::null());
    command
}

/// The session a block is in.
fn session_of(env: &BTreeMap<String, String>, block: &str) -> Result<String> {
    let mut inspect = rex(env);
    inspect.args(["block", "inspect", block, "--json"]);
    let found = ask(inspect)?;
    let session = found["session_id"].as_str();
    Ok(session.context("the block is in no session")?.to_string())
}

/// Puts the keyboard in a Rex block, and its tab in front. False if that can't be.
pub fn focus(block: &str, env: &BTreeMap<String, String>) -> bool {
    let Ok(session) = session_of(env, block) else {
        return false;
    };
    let args = json!({ "session_id": session, "block_id": block });
    call(env, "session.focus_block", args)
        .status()
        .is_ok_and(|status| status.success())
}

/// Where the block's yazi finds its settings, colors and orders.
fn folder(socket: &Path) -> PathBuf {
    socket.with_extension("yazi")
}

/// Runs yazi, and runs it again in the folder it was in when helix wants it in new colors.
const LOOP: &str = r#"d=$1 at=$2; shift 2
printf %s "$XDG_RUNTIME_DIR" > "$d/runtime"
while :; do
  . "$d/env"
  "$@" --cwd-file="$d/cwd" "$at"
  [ -e "$d/again" ] || break
  rm -f "$d/again"
  at=$(cat "$d/cwd")
done"#;

/// Opens yazi beside the client in the Rex block `env` names, in `root`. It happens in the
/// background: Rex takes a moment.
pub fn open(config: &YaziConfig, theme: &Theme, root: &Path, env: BTreeMap<String, String>) {
    let Some(anchor) = env.get("REX_BLOCK").cloned() else {
        return;
    };
    let Some(socket) = crate::server::socket() else {
        return;
    };
    close(&env);
    let mine = {
        let mut beside = BESIDE.lock().unwrap();
        beside.0 += 1;
        beside.1 = Beside::Coming(beside.0);
        beside.0
    };
    if let Err(err) = dress(&folder(socket), theme) {
        log::error!("can't write yazi's settings: {err}");
        return;
    }
    let (config, root) = (config.clone(), root.to_path_buf());
    std::thread::spawn(move || {
        let leftover = remembered(socket);
        let made = make(&config, &root, socket, &anchor, &env);
        if let Ok(block) = &made {
            remember(socket, block);
            if let Some((session, id)) = leftover {
                sweep(&env, &session, &id);
            }
        }
        let mut beside = BESIDE.lock().unwrap();
        let wanted = matches!(beside.1, Beside::Coming(n) if n == mine);
        match made {
            Ok(block) if wanted => beside.1 = Beside::Open(block),
            Ok(block) => shut(&env, &block),
            Err(err) => {
                log::error!("no yazi beside helix: {err:#}");
                if wanted {
                    beside.1 = Beside::Nothing;
                }
                helix_event::status::report_blocking(anyhow::anyhow!(
                    "No yazi beside helix: {err:#}"
                ));
            }
        }
    });
}

/// Where this program is, or the newer one put in its place: Linux then says `hx (deleted)`.
fn own_path(exe: PathBuf) -> PathBuf {
    match exe.to_str().and_then(|exe| exe.strip_suffix(" (deleted)")) {
        Some(path) => path.into(),
        None => exe,
    }
}

fn make(
    config: &YaziConfig,
    root: &Path,
    socket: &Path,
    anchor: &str,
    env: &BTreeMap<String, String>,
) -> Result<Block> {
    let program = config.command.first().context("`command` is empty")?;
    let program = helix_stdx::env::which(program)?;
    let session = session_of(env, anchor)?;
    let client_id = format!(
        "{}{:04}",
        std::process::id(),
        BESIDE.lock().unwrap().0 % 10000
    );
    let folder = folder(socket);
    let hx = own_path(std::env::current_exe()?);

    let mut split = rex(env);
    split.args(["split", "--json", "--focus=false", "--shell=none"]);
    split.args(["--label", "files", "-b", anchor]);
    split.arg(match config.side {
        Side::Left => "--split=left",
        Side::Right => "--split=right",
    });
    split.arg(format!("--ratio={}", config.width.clamp(5, 90)));
    split.arg("--cwd").arg(root);
    let mut set = |name: &str, value: &std::ffi::OsStr| {
        let mut both = std::ffi::OsString::from(format!("{name}="));
        both.push(value);
        split.arg("--env").arg(both);
    };
    set(crate::server::SERVER, socket.as_os_str());
    // Only the current folder, as the `yy` alias: an init.lua can look at it.
    set("YAZI_SOLO", "1".as_ref());
    set("YAZI_CONFIG_HOME", folder.as_os_str());
    set("EDITOR", hx.as_os_str());
    set("VISUAL", hx.as_os_str());
    set("PATH", &std::env::var_os("PATH").unwrap_or_default());
    split.args(["--", "sh", "-c", LOOP, "yazi"]);
    split.arg(&folder).arg(root).arg(program);
    split.args(&config.command[1..]);
    split.arg(format!("--client-id={client_id}"));
    let made = ask(split)?;
    let id = made["block_ids"][0].as_str().context("rex made no block")?;

    if let Some(size) = config.font_size {
        if let Err(err) = resize(env, &session, id, size) {
            log::warn!("yazi keeps the terminal's font size: {err:#}");
        }
    }
    Ok(Block {
        session,
        id: id.to_string(),
        client_id,
    })
}

/// Asks each window on the session for the font size: trex has an action for it.
fn resize(env: &BTreeMap<String, String>, session: &str, block: &str, size: f32) -> Result<()> {
    let mut list = rex(env);
    list.args(["client", "ls", "--json"]);
    let clients = ask(list)?;
    for client in clients["clients"].as_array().into_iter().flatten() {
        let shows = client["session_ids"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|id| id == session));
        if let (true, Some("trex"), Some(id)) = (
            shows,
            client["info"]["name"].as_str(),
            client["client_id"].as_str(),
        ) {
            let mut act = rex(env);
            act.args(["-C", id, "do", "client.block.font_size"]);
            act.arg(format!("size={size}"));
            act.arg(format!("block_id={block}"));
            let out = act.output()?;
            if !out.status.success() {
                log::warn!("trex: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
        }
    }
    Ok(())
}

/// The file that says which block is ours: it outlasts a reboot, as Rex's blocks do.
fn record(socket: &Path) -> Option<PathBuf> {
    let name = Path::new(socket.file_stem()?).with_extension("block");
    Some(crate::theme_sync::folder()?.join("yazi").join(name))
}

/// Kept when the block closes: that can fail, as when Rex itself is on its way out.
fn remember(socket: &Path, block: &Block) {
    let Some(record) = record(socket) else {
        return;
    };
    let written = std::fs::create_dir_all(record.parent().unwrap_or(&record))
        .and_then(|_| std::fs::write(&record, format!("{} {}", block.session, block.id)));
    if let Err(err) = written {
        log::warn!("can't write {}: {err}", record.display());
    }
}

/// The last block there was, perhaps never closed: (session, block).
fn remembered(socket: &Path) -> Option<(String, String)> {
    let text = std::fs::read_to_string(record(socket)?).ok()?;
    let (session, id) = text.split_once(' ')?;
    Some((session.to_string(), id.to_string()))
}

/// Closes such a block. After a reboot Rex has it back as a shell: not if something runs in it.
fn sweep(env: &BTreeMap<String, String>, session: &str, id: &str) {
    let args = json!({ "session_id": session, "block_id": id });
    // Rex may still be starting it.
    for _ in 0..5 {
        if session_of(env, id).is_err() {
            return; // closed, as it should be
        }
        let mut look = call(env, "com.superlogical.terminal.process", args.clone());
        look.stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Ok(found) = ask(look) {
            if let Some(front) = found["foreground"]["pid"].as_u64() {
                let idle = found["child"]["pid"].as_u64() == Some(front);
                if idle || found["foreground"]["name"] == "yazi" {
                    let _ = call(env, "block.close", args).status();
                }
                return;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

fn shut(env: &BTreeMap<String, String>, block: &Block) {
    let args = json!({ "session_id": block.session, "block_id": block.id });
    // Helix may be on its way out: it doesn't wait, and the end of its terminal must not end
    // this too.
    let _ = call(env, "block.close", args).process_group(0).spawn();
}

/// Whether there can be one: with a server, in a Rex terminal.
pub fn possible() -> bool {
    crate::server::socket().is_some() && std::env::var_os("REX_BLOCK").is_some()
}

/// Closes the block if it's there. If not, true: it's to be opened.
pub fn toggle(env: BTreeMap<String, String>) -> bool {
    let (session, id) = match &BESIDE.lock().unwrap().1 {
        Beside::Nothing => return true,
        Beside::Coming(_) => return false,
        Beside::Open(block) => (block.session.clone(), block.id.clone()),
    };
    std::thread::spawn(move || {
        // Quit by hand (`q`), it's gone without a word.
        let there = session_of(&env, &id).is_ok_and(|now| now == session);
        close(&env);
        if !there {
            crate::server::tell(crate::server::Event::Yazi);
        }
    });
    false
}

/// Closes the block, if it's there.
pub fn close(env: &BTreeMap<String, String>) {
    let was = {
        let mut beside = BESIDE.lock().unwrap();
        beside.0 += 1;
        std::mem::replace(&mut beside.1, Beside::Nothing)
    };
    if let Beside::Open(block) = was {
        shut(env, &block);
    }
}

/// Writes yazi's settings in the theme's colors. False if they were so already.
fn dress(folder: &Path, theme: &Theme) -> Result<bool> {
    let now = || ["env", "theme.toml"].map(|file| std::fs::read(folder.join(file)).ok());
    let before = now();
    let colors = yazi_theme::Colors::new(theme);
    yazi_theme::write_config(folder, &colors)?;
    std::fs::write(folder.join("env"), colors.env())?;
    Ok(now() != before)
}

/// Shows the yazi there is in another theme. It reads its colors once, so it's started again.
pub fn repaint(theme: &Theme) {
    let Some(socket) = crate::server::socket() else {
        return;
    };
    let beside = BESIDE.lock().unwrap();
    if matches!(beside.1, Beside::Nothing) {
        return;
    }
    let folder = folder(socket);
    match dress(&folder, theme) {
        Ok(true) => {}
        // Back from a theme only looked at.
        Ok(false) => return,
        Err(err) => {
            log::error!("can't write yazi's settings: {err}");
            return;
        }
    }
    if let Beside::Open(block) = &beside.1 {
        let _ = std::fs::write(folder.join("again"), "");
        let mut ya = Command::new("ya");
        // yazi listens in its own runtime folder: Rex started it, with Rex's environment.
        if let Ok(dir) = std::fs::read_to_string(folder.join("runtime")) {
            if !dir.is_empty() {
                ya.env("XDG_RUNTIME_DIR", dir);
            }
        }
        let _ = ya
            .args(["emit-to", &block.client_id, "quit"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

/// Takes its folder away: the server ends.
pub fn clean() {
    if let Some(socket) = crate::server::socket() {
        let _ = std::fs::remove_dir_all(folder(socket));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_updated_hx_is_still_found() {
        let at = |path: &str| own_path(path.into());
        assert_eq!(
            at("/home/ana/.local/bin/hx (deleted)"),
            Path::new("/home/ana/.local/bin/hx")
        );
        assert_eq!(at("/usr/bin/hx"), Path::new("/usr/bin/hx"));
    }
}
