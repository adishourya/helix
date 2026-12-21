use std::{fs::File, io::Write, path::Path, process::Command};

use tempfile::TempDir;

use crate::git;

pub fn exec_git_cmd(args: &[&str], git_dir: &Path) {
    let res = Command::new("git")
        .arg("-C")
        .arg(git_dir) // execute the git command in this directory
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_ASKPASS")
        .env_remove("SSH_ASKPASS")
        .env("GIT_TERMINAL_PROMPT", "false")
        .env("GIT_AUTHOR_DATE", "2000-01-01 00:00:00 +0000")
        .env("GIT_AUTHOR_EMAIL", "author@example.com")
        .env("GIT_AUTHOR_NAME", "author")
        .env("GIT_COMMITTER_DATE", "2000-01-02 00:00:00 +0000")
        .env("GIT_COMMITTER_EMAIL", "committer@example.com")
        .env("GIT_COMMITTER_NAME", "committer")
        .env("GIT_CONFIG_COUNT", "2")
        .env("GIT_CONFIG_KEY_0", "commit.gpgsign")
        .env("GIT_CONFIG_VALUE_0", "false")
        .env("GIT_CONFIG_KEY_1", "init.defaultBranch")
        .env("GIT_CONFIG_VALUE_1", "main")
        .output()
        .unwrap_or_else(|_| panic!("`git {args:?}` failed"));
    if !res.status.success() {
        println!("{}", String::from_utf8_lossy(&res.stdout));
        eprintln!("{}", String::from_utf8_lossy(&res.stderr));
        panic!("`git {args:?}` failed (see output above)")
    }
}

pub fn create_commit(repo: &Path, add_modified: bool) {
    create_commit_with_message(repo, add_modified, "commit")
}

pub fn create_commit_with_message(repo: &Path, add_modified: bool, message: &str) {
    if add_modified {
        exec_git_cmd(&["add", "-A"], repo);
    }
    exec_git_cmd(&["commit", "-m", message], repo);
}

pub fn empty_git_repo() -> TempDir {
    let tmp = tempfile::tempdir().expect("create temp dir for git testing");
    exec_git_cmd(&["init"], tmp.path());
    exec_git_cmd(&["config", "user.email", "test@helix.org"], tmp.path());
    exec_git_cmd(&["config", "user.name", "helix-test"], tmp.path());
    tmp
}

#[test]
fn missing_file() {
    let temp_git = empty_git_repo();
    let file = temp_git.path().join("file.txt");
    File::create(&file).unwrap().write_all(b"foo").unwrap();

    assert!(git::get_diff_base(&file, true).is_err());
}

#[test]
fn unmodified_file() {
    let temp_git = empty_git_repo();
    let file = temp_git.path().join("file.txt");
    let contents = b"foo".as_slice();
    File::create(&file).unwrap().write_all(contents).unwrap();
    create_commit(temp_git.path(), true);
    assert_eq!(
        git::get_diff_base(&file, true).unwrap(),
        Vec::from(contents)
    );
}

#[test]
fn modified_file() {
    let temp_git = empty_git_repo();
    let file = temp_git.path().join("file.txt");
    let contents = b"foo".as_slice();
    File::create(&file).unwrap().write_all(contents).unwrap();
    create_commit(temp_git.path(), true);
    File::create(&file).unwrap().write_all(b"bar").unwrap();

    assert_eq!(
        git::get_diff_base(&file, true).unwrap(),
        Vec::from(contents)
    );
}

/// Test that `get_file_head` does not return content for a directory.
/// This is important to correctly cover cases where a directory is removed and replaced by a file.
/// If the contents of the directory object were returned a diff between a path and the directory children would be produced.
#[test]
fn directory() {
    let temp_git = empty_git_repo();
    let dir = temp_git.path().join("file.txt");
    std::fs::create_dir(&dir).expect("");
    let file = dir.join("file.txt");
    let contents = b"foo".as_slice();
    File::create(file).unwrap().write_all(contents).unwrap();

    create_commit(temp_git.path(), true);

    std::fs::remove_dir_all(&dir).unwrap();
    File::create(&dir).unwrap().write_all(b"bar").unwrap();
    assert!(git::get_diff_base(&dir, true).is_err());
}

/// Test that `get_diff_base` resolves symlinks so that the same diff base is
/// used as the target file.
///
/// This is important to correctly cover cases where a symlink is removed and
/// replaced by a file. If the contents of the symlink object were returned
/// a diff between a literal file path and the actual file content would be
/// produced (bad ui).
#[cfg(any(unix, windows))]
#[test]
fn symlink() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    #[cfg(not(unix))]
    use std::os::windows::fs::symlink_file as symlink;

    let temp_git = empty_git_repo();
    let file = temp_git.path().join("file.txt");
    let contents = Vec::from(b"foo");
    File::create(&file).unwrap().write_all(&contents).unwrap();
    let file_link = temp_git.path().join("file_link.txt");

    symlink("file.txt", &file_link).unwrap();
    create_commit(temp_git.path(), true);

    assert_eq!(git::get_diff_base(&file_link, true).unwrap(), contents);
    assert_eq!(git::get_diff_base(&file, true).unwrap(), contents);
}

/// Test that `get_diff_base` returns content when the file is a symlink to
/// another file that is in a git repo, but the symlink itself is not.
#[cfg(any(unix, windows))]
#[test]
fn symlink_to_git_repo() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    #[cfg(not(unix))]
    use std::os::windows::fs::symlink_file as symlink;

    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let temp_git = empty_git_repo();

    let file = temp_git.path().join("file.txt");
    let contents = Vec::from(b"foo");
    File::create(&file).unwrap().write_all(&contents).unwrap();
    create_commit(temp_git.path(), true);

    let file_link = temp_dir.path().join("file_link.txt");
    symlink(&file, &file_link).unwrap();

    assert_eq!(git::get_diff_base(&file_link, true).unwrap(), contents);
    assert_eq!(git::get_diff_base(&file, true).unwrap(), contents);
}

#[test]
fn state_watcher_detects_commits_and_checkouts() {
    let temp_git = empty_git_repo();
    let file = temp_git.path().join("file.txt");
    File::create(&file).unwrap().write_all(b"foo").unwrap();
    create_commit(temp_git.path(), true);

    let mut watcher = crate::DiffProviderRegistry::default()
        .state_watcher(&file)
        .expect("file is inside a git repository");
    assert!(!watcher.changed());

    File::create(&file).unwrap().write_all(b"bar").unwrap();
    assert!(
        !watcher.changed(),
        "worktree changes don't affect the diff base"
    );

    create_commit(temp_git.path(), true);
    assert!(watcher.changed());
    assert!(!watcher.changed());

    exec_git_cmd(&["checkout", "-b", "other"], temp_git.path());
    assert!(watcher.changed());
}

fn git_output(args: &[&str], repo: &Path) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env_remove("GIT_DIR")
        .output()
        .expect("git runs");
    assert!(output.status.success(), "git {args:?} failed: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn stage_and_unstage_hunks() {
    use super::stage::{hunk_state, replace_in_index, HunkState};

    let temp_git = empty_git_repo();
    let file = temp_git.path().join("file.txt");
    File::create(&file)
        .unwrap()
        .write_all(b"one\ntwo\nthree\nfour\nfive\n")
        .unwrap();
    create_commit(temp_git.path(), true);
    let file = gix::path::realpath(&file).unwrap();

    // The buffer changed `two` and `five` (two hunks); stage only the first.
    std::fs::write(&file, b"one\nTWO\nthree\nfour\nFIVE\n").unwrap();
    assert_eq!(
        hunk_state(&file, true, 1..2, b"TWO\n").unwrap(),
        HunkState::Unstaged
    );
    replace_in_index(&file, true, 1..2, b"TWO\n").unwrap();
    assert_eq!(
        hunk_state(&file, true, 1..2, b"TWO\n").unwrap(),
        HunkState::Staged
    );
    assert_eq!(
        hunk_state(&file, true, 4..5, b"FIVE\n").unwrap(),
        HunkState::Unstaged
    );
    let cached = git_output(&["diff", "--cached", "-U0"], temp_git.path());
    assert!(cached.contains("-two\n+TWO\n"), "{cached}");
    assert!(!cached.contains("FIVE"), "{cached}");
    // git sees the rest as unstaged.
    let unstaged = git_output(&["diff", "-U0"], temp_git.path());
    assert!(unstaged.contains("-five\n+FIVE\n"), "{unstaged}");
    assert!(!unstaged.contains("TWO"), "{unstaged}");

    // The second hunk too, then a third one that adds lines above both.
    replace_in_index(&file, true, 4..5, b"FIVE\n").unwrap();
    std::fs::write(&file, b"zero\none\nTWO\nthree\nfour\nFIVE\n").unwrap();
    replace_in_index(&file, true, 0..0, b"zero\n").unwrap();
    assert_eq!(
        git_output(&["show", ":file.txt"], temp_git.path()),
        "zero\none\nTWO\nthree\nfour\nFIVE\n"
    );

    // Unstage the first one: HEAD's lines go back into the index.
    replace_in_index(&file, true, 1..2, b"two\n").unwrap();
    assert_eq!(
        git_output(&["show", ":file.txt"], temp_git.path()),
        "zero\none\ntwo\nthree\nfour\nFIVE\n"
    );
    // A commit takes exactly what is staged.
    create_commit(temp_git.path(), false);
    assert_eq!(
        git_output(&["show", "HEAD:file.txt"], temp_git.path()),
        "zero\none\ntwo\nthree\nfour\nFIVE\n"
    );
    assert_eq!(
        git_output(&["status", "--porcelain"], temp_git.path()),
        " M file.txt\n"
    );
}

#[test]
fn staging_an_untracked_file_is_refused() {
    let temp_git = empty_git_repo();
    let committed = temp_git.path().join("committed.txt");
    File::create(&committed).unwrap().write_all(b"a\n").unwrap();
    create_commit(temp_git.path(), true);
    let file = temp_git.path().join("new.txt");
    File::create(&file).unwrap().write_all(b"new\n").unwrap();
    let err = super::stage::replace_in_index(&file, true, 0..0, b"new\n").unwrap_err();
    assert!(format!("{err:#}").contains("isn't in the index"), "{err:#}");
}
