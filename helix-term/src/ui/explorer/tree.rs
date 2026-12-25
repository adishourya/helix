//! The explorer's tree: the folders read so far, which of them are open, and the rows that
//! shows, folders first, by name.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A file or folder in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    /// Ignored by git (`.gitignore` and the like): shown dimmed.
    pub ignored: bool,
}

/// A row of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub entry: Entry,
    /// How deep it is: 0 for the root's own entries.
    pub depth: usize,
    pub expanded: bool,
}

pub struct Tree {
    pub root: PathBuf,
    expanded: HashSet<PathBuf>,
    read: HashMap<PathBuf, Vec<Entry>>,
    pub show_hidden: bool,
    filter: String,
    rows: Vec<Row>,
}

/// Folders first, then by name, ignoring case, with numbers in order (`file2` before `file10`).
pub fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| natural_cmp(&a.name, &b.name))
    });
}

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let number = |chars: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = chars.peek().filter(|c| c.is_ascii_digit()) {
                        digits.push(*c);
                        chars.next();
                    }
                    digits
                };
                let (x, y) = (number(&mut a), number(&mut b));
                let (tx, ty) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                let ordering = tx.len().cmp(&ty.len()).then_with(|| tx.cmp(ty));
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            (Some(x), Some(y)) => {
                let ordering = x
                    .to_lowercase()
                    .cmp(y.to_lowercase())
                    .then_with(|| x.cmp(&y));
                if ordering != Ordering::Equal {
                    return ordering;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// The entries of `dir`, sorted; `.git` never, hidden ones only with `show_hidden`.
pub fn read_dir(dir: &Path, show_hidden: bool) -> Vec<Entry> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    // What git doesn't ignore: one level of the same walk the file picker does.
    let kept: HashSet<PathBuf> = ignore::WalkBuilder::new(dir)
        .max_depth(Some(1))
        .hidden(false)
        .parents(true)
        .require_git(true)
        .build()
        .filter_map(Result::ok)
        .map(|entry| entry.into_path())
        .collect();
    let mut entries: Vec<Entry> = read
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".git" || (!show_hidden && name.starts_with('.')) {
                return None;
            }
            let path = entry.path();
            // Follows links: a link to a folder is a folder.
            let is_dir = path.is_dir();
            let ignored = !kept.contains(&path);
            Some(Entry {
                name,
                path,
                is_dir,
                ignored,
            })
        })
        .collect();
    sort(&mut entries);
    entries
}

impl Tree {
    pub fn new(root: PathBuf, show_hidden: bool) -> Self {
        let mut tree = Self {
            root,
            expanded: HashSet::new(),
            read: HashMap::new(),
            show_hidden,
            filter: String::new(),
            rows: Vec::new(),
        };
        tree.rebuild();
        tree
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    fn entries(&mut self, dir: &Path) -> Vec<Entry> {
        if !self.read.contains_key(dir) {
            let entries = read_dir(dir, self.show_hidden);
            self.read.insert(dir.to_path_buf(), entries);
        }
        self.read[dir].clone()
    }

    /// Reads the folders again (after files changed), keeping which are open.
    pub fn refresh(&mut self) {
        self.read.clear();
        self.expanded.retain(|dir| dir.is_dir());
        self.rebuild();
    }

    pub fn set_filter(&mut self, filter: &str) {
        if self.filter != filter {
            self.filter = filter.to_string();
            self.rebuild();
        }
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn set_show_hidden(&mut self, show_hidden: bool) {
        if self.show_hidden != show_hidden {
            self.show_hidden = show_hidden;
            self.refresh();
        }
    }

    /// The rows again from the open folders.
    pub fn rebuild(&mut self) {
        let mut rows = Vec::new();
        let root = self.root.clone();
        self.flatten(&root, 0, &mut rows);
        if !self.filter.is_empty() {
            rows = filtered(rows, &self.filter);
        }
        self.rows = rows;
    }

    fn flatten(&mut self, dir: &Path, depth: usize, rows: &mut Vec<Row>) {
        for entry in self.entries(dir) {
            let expanded = entry.is_dir && self.expanded.contains(&entry.path);
            let path = entry.path.clone();
            rows.push(Row {
                entry,
                depth,
                expanded,
            });
            if expanded {
                self.flatten(&path, depth + 1, rows);
            }
        }
    }

    pub fn is_expanded(&self, dir: &Path) -> bool {
        self.expanded.contains(dir)
    }

    pub fn expand(&mut self, dir: &Path) {
        if self.expanded.insert(dir.to_path_buf()) {
            self.rebuild();
        }
    }

    pub fn collapse(&mut self, dir: &Path) {
        if self.expanded.remove(dir) {
            self.rebuild();
        }
    }

    /// Opens the folders down to `path` (under the root); its row, if it has one.
    pub fn reveal(&mut self, path: &Path) -> Option<usize> {
        let relative = path.strip_prefix(&self.root).ok()?;
        let mut dir = self.root.clone();
        let mut changed = false;
        let components: Vec<_> = relative.components().collect();
        for component in components.iter().take(components.len().saturating_sub(1)) {
            dir.push(component);
            changed |= self.expanded.insert(dir.clone());
        }
        if changed {
            self.rebuild();
        }
        self.index_of(path)
    }

    pub fn index_of(&self, path: &Path) -> Option<usize> {
        self.rows.iter().position(|row| row.entry.path == path)
    }
}

/// The rows whose names contain `filter` (ignoring case), and the folders they're in.
fn filtered(rows: Vec<Row>, filter: &str) -> Vec<Row> {
    let filter = filter.to_lowercase();
    let matches = |row: &Row| row.entry.name.to_lowercase().contains(&filter);
    let mut keep = vec![false; rows.len()];
    for i in 0..rows.len() {
        if !matches(&rows[i]) {
            continue;
        }
        keep[i] = true;
        // Its folders: the rows above it that are less deep.
        let mut depth = rows[i].depth;
        for j in (0..i).rev() {
            if depth == 0 {
                break;
            }
            if rows[j].depth < depth {
                keep[j] = true;
                depth = rows[j].depth;
            }
        }
    }
    rows.into_iter()
        .zip(keep)
        .filter_map(|(row, keep)| keep.then_some(row))
        .collect()
}

#[cfg(test)]
mod test {
    use super::*;

    fn names(tree: &Tree) -> Vec<String> {
        tree.rows()
            .iter()
            .map(|row| format!("{}{}", "  ".repeat(row.depth), row.entry.name))
            .collect()
    }

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for path in [
            "src/main.rs",
            "src/shop/cart.rs",
            "src/shop/order10.rs",
            "src/shop/order2.rs",
            "README.md",
            "Cargo.toml",
            ".env",
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        dir
    }

    #[test]
    fn folders_come_first_and_numbers_sort_as_numbers() {
        let dir = project();
        let mut tree = Tree::new(dir.path().to_path_buf(), false);
        assert_eq!(vec!["src", "Cargo.toml", "README.md"], names(&tree));
        tree.expand(&dir.path().join("src"));
        tree.expand(&dir.path().join("src/shop"));
        assert_eq!(
            vec![
                "src",
                "  shop",
                "    cart.rs",
                "    order2.rs",
                "    order10.rs",
                "  main.rs",
                "Cargo.toml",
                "README.md",
            ],
            names(&tree)
        );
        tree.set_show_hidden(true);
        // the first of the files: `.` sorts before letters
        assert_eq!(".env", tree.rows()[6].entry.name);
    }

    #[test]
    fn reveal_opens_the_folders_down_to_a_file() {
        let dir = project();
        let mut tree = Tree::new(dir.path().to_path_buf(), false);
        let index = tree.reveal(&dir.path().join("src/shop/cart.rs"));
        assert_eq!(Some(2), index);
        assert!(tree.is_expanded(&dir.path().join("src/shop")));
    }

    #[test]
    fn the_filter_keeps_matches_and_their_folders() {
        let dir = project();
        let mut tree = Tree::new(dir.path().to_path_buf(), false);
        tree.expand(&dir.path().join("src"));
        tree.expand(&dir.path().join("src/shop"));
        tree.set_filter("ORDER");
        assert_eq!(
            vec!["src", "  shop", "    order2.rs", "    order10.rs"],
            names(&tree)
        );
    }
}
