//! Staging and unstaging a hunk: changing the file's entry in the index.
//!
//! Hunks are computed between HEAD and the buffer, while the index can already hold some staged
//! changes. So a hunk's lines in HEAD are first found in the index (through a diff between HEAD
//! and the index) and replaced there: by the buffer's lines to stage it, by HEAD's to unstage it.
//! A hunk that overlaps a staged change only partly is refused rather than guessed at.

use std::io::Read;
use std::ops::Range;
use std::path::Path;

use anyhow::{bail, Context, Result};
use gix::filter::plumbing::driver::apply::Delay;
use imara_diff::{Algorithm, Diff, InternedInput};

use super::{find_file_in_commit, get_repo_dir, open_repo};

pub use crate::HunkState;

/// The file's entry in the index, with the file in HEAD and in the index in working tree form.
struct Entry {
    repo: gix::Repository,
    index: gix::index::File,
    entry: usize,
    rela_path: std::path::PathBuf,
    head: Vec<u8>,
    staged: Vec<u8>,
}

impl Entry {
    fn load(file: &Path, trust_full: bool) -> Result<Self> {
        let file = gix::path::realpath(file).context("resolve symlinks")?;
        let repo = open_repo(get_repo_dir(&file)?, trust_full)
            .context("failed to open git repo")?
            .to_thread_local();
        let work_dir = repo.workdir().context("the repository has no work tree")?;
        let rela_path = file.strip_prefix(work_dir)?.to_path_buf();
        let index = repo.open_index().context("failed to read the index")?;
        let rela_bstr = Self::bstr(&rela_path)?;
        let entry = index
            .entry_index_by_path(rela_bstr.as_ref())
            .ok()
            .context("the file isn't in the index (stage it with `git add` first)")?;
        if index.entries()[entry].stage() != gix::index::entry::Stage::Unconflicted {
            bail!("the file has merge conflicts");
        }

        let (mut pipeline, _) = repo.filter_pipeline(None)?;
        let mut to_worktree = |data: &[u8]| -> Result<Vec<u8>> {
            let mut outcome =
                pipeline.convert_to_worktree(data, rela_bstr.as_ref(), Delay::Forbid)?;
            let mut buf = Vec::with_capacity(data.len());
            outcome.read_to_end(&mut buf)?;
            Ok(buf)
        };
        let head = match repo.head_commit() {
            Ok(commit) => {
                let oid = find_file_in_commit(&repo, &commit, &file)?;
                to_worktree(&repo.find_object(oid)?.detach().data)?
            }
            // No commit yet: everything is a change against nothing.
            Err(_) => Vec::new(),
        };
        let staged = {
            let oid = index.entries()[entry].id;
            to_worktree(&repo.find_object(oid)?.detach().data)?
        };
        drop(pipeline);
        Ok(Self {
            repo,
            index,
            entry,
            rela_path,
            head,
            staged,
        })
    }

    fn bstr(path: &Path) -> Result<gix::bstr::BString> {
        Ok(gix::path::to_unix_separators_on_windows(gix::path::try_into_bstr(path)?).into_owned())
    }

    fn head_bytes(&self, head_lines: Range<u32>) -> &[u8] {
        let lines = lines_of(&self.head);
        let start: usize = lines[..head_lines.start as usize]
            .iter()
            .map(|l| l.len())
            .sum();
        let len: usize = lines[head_lines.start as usize..head_lines.end as usize]
            .iter()
            .map(|l| l.len())
            .sum();
        &self.head[start..start + len]
    }
}

/// Whether the hunk replacing `head_lines` of HEAD with `lines` (the buffer's) is staged.
pub fn hunk_state(
    file: &Path,
    trust_full: bool,
    head_lines: Range<u32>,
    lines: &[u8],
) -> Result<HunkState> {
    let entry = Entry::load(file, trust_full)?;
    let Ok(staged) = staged_bytes(&entry.head, &entry.staged, head_lines.clone()) else {
        return Ok(HunkState::PartlyStaged);
    };
    let staged = &entry.staged[staged];
    Ok(if staged == lines {
        HunkState::Staged
    } else if staged == entry.head_bytes(head_lines) {
        HunkState::Unstaged
    } else {
        HunkState::PartlyStaged
    })
}

/// Replaces the lines `head_lines` of the file as it is in HEAD (the lines of a hunk) with
/// `lines` in the index (in the file's working tree form, e.g. with CRLF line endings: they are
/// converted as `git add` would).
pub fn replace_in_index(
    file: &Path,
    trust_full: bool,
    head_lines: Range<u32>,
    lines: &[u8],
) -> Result<()> {
    let Entry {
        repo,
        mut index,
        entry,
        rela_path,
        head,
        staged,
    } = Entry::load(file, trust_full)?;
    let range = staged_bytes(&head, &staged, head_lines)?;
    let mut new = Vec::with_capacity(staged.len() + lines.len());
    new.extend_from_slice(&staged[..range.start]);
    new.extend_from_slice(lines);
    new.extend_from_slice(&staged[range.end..]);

    let (mut pipeline, _) = repo.filter_pipeline(None)?;
    let mut blob = Vec::with_capacity(new.len());
    pipeline
        .convert_to_git(new.as_slice(), &rela_path, &index)?
        .read_to_end(&mut blob)?;
    let id = repo.write_blob(&blob)?.detach();

    let entry = &mut index.entries_mut()[entry];
    if entry.id == id {
        return Ok(());
    }
    entry.id = id;
    // The file on disk doesn't match the new entry: make git look at its contents again rather
    // than trust its size and time.
    entry.stat = Default::default();
    // The cached trees no longer match the entries (see `gix_index::File::write`).
    index.remove_tree();
    index
        .write(Default::default())
        .context("failed to write the index")?;
    Ok(())
}

/// The bytes of the index (`staged`) that hold `head_lines` of HEAD.
fn staged_bytes(head: &[u8], staged: &[u8], head_lines: Range<u32>) -> Result<Range<usize>> {
    let lines = lines_of(staged);
    let range = staged_range(head, staged, head_lines)?;
    let start: usize = lines[..range.start].iter().map(|l| l.len()).sum();
    let len: usize = lines[range].iter().map(|l| l.len()).sum();
    Ok(start..start + len)
}

fn lines_of(text: &[u8]) -> Vec<&[u8]> {
    text.split_inclusive(|&b| b == b'\n').collect()
}

/// The lines of the index that hold `head_lines` of HEAD.
fn staged_range(head: &[u8], staged: &[u8], head_lines: Range<u32>) -> Result<Range<usize>> {
    let input = InternedInput::new(head, staged);
    let diff = Diff::compute(Algorithm::Histogram, &input);
    let Range { start, end } = head_lines;

    // How many more lines the index has than HEAD before the hunk, and in it.
    let mut before: i64 = 0;
    let mut inside: i64 = 0;
    for staged in diff.hunks() {
        let delta = staged.after.len() as i64 - staged.before.len() as i64;
        let b = staged.before;
        if b.is_empty() && b.start == start {
            // Lines added to the index just where the hunk starts.
            inside += delta;
        } else if b.end <= start {
            before += delta;
        } else if b.start >= end {
            break;
        } else if b.start >= start && b.end <= end {
            inside += delta;
        } else {
            bail!("the hunk overlaps a change that is staged; stage or unstage it with git");
        }
    }
    let staged_start = (start as i64 + before) as usize;
    let staged_end = (end as i64 + before + inside) as usize;
    Ok(staged_start..staged_end)
}

#[cfg(test)]
mod test {
    use super::staged_range;

    #[test]
    fn hunks_are_found_in_the_index() {
        let head = b"a\nb\nc\nd\ne\n";
        // Nothing staged.
        assert_eq!(staged_range(head, head, 2..3).unwrap(), 2..3);
        // A line staged above the hunk moves it down.
        let staged = b"new\na\nb\nc\nd\ne\n";
        assert_eq!(staged_range(head, staged, 2..3).unwrap(), 3..4);
        // A change staged in the hunk is part of it.
        let staged = b"a\nb\nC\nC2\nd\ne\n";
        assert_eq!(staged_range(head, staged, 2..3).unwrap(), 2..4);
        // A change staged below doesn't matter.
        let staged = b"a\nb\nc\nd\n";
        assert_eq!(staged_range(head, staged, 2..3).unwrap(), 2..3);
        // A change that sticks out of the hunk is refused.
        let staged = b"a\nB\nC\nd\ne\n";
        assert!(staged_range(head, staged, 2..3).is_err());
        // An insertion (empty range in HEAD).
        assert_eq!(staged_range(head, head, 2..2).unwrap(), 2..2);
    }
}
