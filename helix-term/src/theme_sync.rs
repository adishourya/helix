//! One theme for every helix, and for trex, the terminal: whoever changes it last is followed
//! by the others. It's a small file that all of them write and watch,
//! `~/.local/state/helix/theme.toml`:
//!
//! ```toml
//! theme = "blackCurrent"
//! configured = "blackCurrent"           # config.toml's then: changed since, it goes first
//! runtime = ["/usr/lib/helix/runtime"]  # where helix's themes are, for trex
//! preview = "nord"                      # looked at in trex's picker; not chosen yet
//! ```

use std::path::PathBuf;

use helix_view::theme;
use notify::{RecursiveMode, Watcher};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use toml::{Table, Value};

/// `~/.local/state/helix`
pub fn folder() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")))?;
    Some(state.join("helix"))
}

fn table() -> Table {
    folder()
        .and_then(|dir| std::fs::read_to_string(dir.join("theme.toml")).ok())
        .and_then(|text| text.parse().ok())
        .unwrap_or_default()
}

/// The theme config.toml names now, before any project's own.
pub fn configured() -> Option<theme::Config> {
    let theme = |text: &str| text.parse::<Table>().ok()?.remove("theme");
    std::fs::read_to_string(helix_loader::config_file())
        .ok()
        .and_then(|text| theme(&text))
        .or_else(|| theme(crate::config::STARTER))?
        .try_into()
        .ok()
}

/// As text, to compare.
fn spelled(config: Option<&theme::Config>) -> String {
    match config {
        None => String::new(),
        Some(theme::Config::Constant(name)) => name.clone(),
        Some(theme::Config::Adaptive {
            light,
            dark,
            fallback,
        }) => format!("{light} {dark} {}", fallback.as_deref().unwrap_or_default()),
    }
}

/// The theme to use instead of config.toml's: the shared one, unless config.toml changed after
/// it was chosen.
pub fn chosen() -> Option<String> {
    pick(&table(), &spelled(configured().as_ref()))
}

fn pick(shared: &Table, configured: &str) -> Option<String> {
    let then = shared.get("configured").and_then(Value::as_str);
    let theme = shared.get("theme").and_then(Value::as_str)?;
    // trex, which can be the first to choose one, doesn't know the config.
    then.is_none_or(|then| then == configured)
        .then(|| theme.to_string())
}

/// The shared theme's name.
pub fn current() -> Option<String> {
    Some(table().get("theme")?.as_str()?.to_string())
}

/// The theme trex shows for as long as it's looked at in its picker.
pub fn preview() -> Option<String> {
    Some(table().get("preview")?.as_str()?.to_string())
}

/// Says which theme is in use.
pub fn share(theme: &str) {
    let mut shared = table();
    let runtime = helix_loader::runtime_dirs()
        .iter()
        .filter(|dir| dir.join("themes").is_dir())
        .map(|dir| Value::String(dir.to_string_lossy().into_owned()))
        .collect();
    let mut changed = shared.remove("preview").is_some();
    for (key, value) in [
        ("theme", Value::String(theme.into())),
        ("configured", Value::String(spelled(configured().as_ref()))),
        ("runtime", Value::Array(runtime)),
    ] {
        changed |= shared.get(key) != Some(&value);
        shared.insert(key.into(), value);
    }
    let Some(dir) = folder().filter(|_| changed) else {
        return;
    };
    // Whole or not at all, for whoever reads it meanwhile.
    let part = dir.join(format!(".theme.{}", std::process::id()));
    let written = std::fs::create_dir_all(&dir)
        .and_then(|_| std::fs::write(&part, shared.to_string()))
        .and_then(|_| std::fs::rename(&part, dir.join("theme.toml")));
    if let Err(err) = written {
        log::error!("can't share the theme: {err}");
    }
}

/// Tells each time the file changes, for as long as this is kept.
pub struct Watch {
    pub changed: UnboundedReceiver<()>,
    _watcher: notify::RecommendedWatcher,
}

pub fn watch() -> Option<Watch> {
    let dir = folder()?;
    std::fs::create_dir_all(&dir).ok()?;
    let (tx, changed) = unbounded_channel();
    // The folder: the file is replaced, not written to.
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let about_it = |event: &notify::Event| {
            let named = |path: &PathBuf| path.file_name().is_some_and(|name| name == "theme.toml");
            !event.kind.is_access() && event.paths.iter().any(named)
        };
        if event.is_ok_and(|event| about_it(&event)) {
            let _ = tx.send(());
        }
    })
    .ok()?;
    watcher.watch(&dir, RecursiveMode::NonRecursive).ok()?;
    Some(Watch {
        changed,
        _watcher: watcher,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_choice_wins() {
        let shared = |text: &str| text.parse::<Table>().unwrap();
        let both = shared("theme = 'whiteCurrent'\nconfigured = 'blackCurrent'");
        assert_eq!(pick(&both, "blackCurrent").as_deref(), Some("whiteCurrent"));
        // config.toml was edited after that.
        assert_eq!(pick(&both, "chocolate"), None);
        let trexs = shared("theme = 'whiteCurrent'");
        assert_eq!(pick(&trexs, "chocolate").as_deref(), Some("whiteCurrent"));
        assert_eq!(pick(&Table::new(), "chocolate"), None);
    }
}
