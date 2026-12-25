//! Git status for the explorer: by file, and for folders the most pressing status inside.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use helix_vcs::FileChange;

/// A file's status, the most pressing last (a folder shows the most pressing inside it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Renamed,
    Untracked,
    Modified,
    Deleted,
    Conflict,
}

impl Status {
    pub fn letter(self) -> &'static str {
        match self {
            Status::Renamed => "R",
            Status::Untracked => "U",
            Status::Modified => "M",
            Status::Deleted => "D",
            Status::Conflict => "!",
        }
    }

    /// The theme scope the name is colored with.
    pub fn scope(self) -> &'static str {
        match self {
            Status::Renamed => "diff.delta.moved",
            Status::Untracked => "diff.plus",
            Status::Modified => "diff.delta",
            Status::Deleted => "diff.minus",
            Status::Conflict => "error",
        }
    }

    fn of(change: &FileChange) -> Self {
        match change {
            FileChange::Untracked { .. } => Status::Untracked,
            FileChange::Modified { .. } => Status::Modified,
            FileChange::Conflict { .. } => Status::Conflict,
            FileChange::Deleted { .. } => Status::Deleted,
            FileChange::Renamed { .. } => Status::Renamed,
        }
    }
}

#[derive(Debug, Default)]
pub struct Statuses {
    files: HashMap<PathBuf, Status>,
    folders: HashMap<PathBuf, Status>,
}

impl Statuses {
    /// From `(path, status)` pairs under `root`: the files', and each folder between them and
    /// the root gets the most pressing of its own.
    pub fn new(root: &Path, changes: impl IntoIterator<Item = (PathBuf, Status)>) -> Self {
        let mut statuses = Self::default();
        for (path, status) in changes {
            let mut dir = path.parent();
            while let Some(folder) = dir.filter(|dir| dir.starts_with(root) && *dir != root) {
                let entry = statuses
                    .folders
                    .entry(folder.to_path_buf())
                    .or_insert(status);
                *entry = (*entry).max(status);
                dir = folder.parent();
            }
            statuses.files.insert(path, status);
        }
        statuses
    }

    pub fn file(&self, path: &Path) -> Option<Status> {
        self.files.get(path).copied()
    }

    pub fn folder(&self, path: &Path) -> Option<Status> {
        self.folders.get(path).copied()
    }
}

/// Git status being fetched in the background: the changes come in as git finds them.
pub struct Fetch {
    root: PathBuf,
    changes: Arc<Mutex<Vec<(PathBuf, Status)>>>,
    /// How many changes [`Fetch::statuses`] has seen.
    seen: usize,
    statuses: Statuses,
}

impl Fetch {
    pub fn start(editor: &helix_view::Editor, root: PathBuf) -> Self {
        let changes: Arc<Mutex<Vec<(PathBuf, Status)>>> = Arc::default();
        let trust_full = editor
            .workspace_trust
            .query(
                &helix_loader::find_workspace_in(&root).0,
                helix_loader::workspace_trust::TrustQuery::Git,
            )
            .is_trusted();
        let sink = changes.clone();
        editor.diff_providers.clone().for_each_changed_file(
            root.clone(),
            trust_full,
            move |change| {
                if let Ok(change) = change {
                    let status = Status::of(&change);
                    let path = change.path().to_path_buf();
                    if let Ok(mut changes) = sink.lock() {
                        changes.push((path, status));
                    }
                    helix_event::request_redraw();
                }
                true
            },
        );
        Self {
            root,
            changes,
            seen: 0,
            statuses: Statuses::default(),
        }
    }

    /// The statuses found so far.
    pub fn statuses(&mut self) -> &Statuses {
        if let Ok(changes) = self.changes.lock() {
            if changes.len() != self.seen {
                self.seen = changes.len();
                self.statuses = Statuses::new(&self.root, changes.iter().cloned());
            }
        }
        &self.statuses
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn folders_show_the_most_pressing_status_inside() {
        let root = Path::new("/shop");
        let statuses = Statuses::new(
            root,
            [
                (root.join("src/cart.rs"), Status::Modified),
                (root.join("src/new.rs"), Status::Untracked),
                (root.join("docs/todo.md"), Status::Untracked),
            ],
        );
        assert_eq!(
            Some(Status::Modified),
            statuses.file(&root.join("src/cart.rs"))
        );
        assert_eq!(Some(Status::Modified), statuses.folder(&root.join("src")));
        assert_eq!(Some(Status::Untracked), statuses.folder(&root.join("docs")));
        assert_eq!(None, statuses.folder(root));
        assert_eq!(None, statuses.file(&root.join("README.md")));
    }
}
