//! Earlier commits of the repository a folder is in, read as data (design: Comparing commits).
//!
//! Only objects are read: no hook, filter, credential helper or other program the repository's
//! configuration names ever runs, and configuration outside the repository is not read.

use crate::workspace::{MAX_FILE_BYTES, Sources, is_kept};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    /// The full id, to ask for its files by.
    pub id: String,
    pub short: String,
    /// The first line of its message.
    pub title: String,
    pub author: String,
    /// Seconds since 1970, UTC.
    pub time: i64,
}

#[derive(Debug)]
pub struct HistoryError(pub String);

impl std::fmt::Display for HistoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HistoryError {}

fn err(e: impl std::fmt::Display) -> HistoryError {
    HistoryError(e.to_string())
}

/// The repository `folder` is in, and the folder's path inside it (`""` at its top).
fn open(folder: &Path) -> Result<(gix::Repository, String), HistoryError> {
    let folder = std::fs::canonicalize(folder).map_err(err)?;
    // No configuration from the system, the user or the environment.
    let opts = gix::open::Options::isolated();
    let repo = gix::ThreadSafeRepository::discover_opts(
        &folder,
        gix::discover::upwards::Options::default(),
        gix::sec::trust::Mapping { full: opts.clone(), reduced: opts },
    )
    .map_err(|e| HistoryError(format!("{} is not in a git repository ({e})", folder.display())))?
    .to_thread_local();
    let top = repo.workdir().ok_or_else(|| HistoryError("the repository has no working folder".into()))?;
    let top = std::fs::canonicalize(top).map_err(err)?;
    let prefix = folder.strip_prefix(&top).map_err(err)?.to_string_lossy().replace('\\', "/");
    Ok((repo, prefix))
}

/// Up to `limit` commits before the one checked out, newest first, following first parents.
///
/// # Errors
///
/// When `folder` is not in a git repository, or its history cannot be read.
pub fn commits(folder: &Path, limit: usize) -> Result<Vec<Commit>, HistoryError> {
    let (repo, _) = open(folder)?;
    let head = repo.head_commit().map_err(err)?;
    let mut out = Vec::new();
    for info in head.ancestors().first_parent_only().all().map_err(err)?.take(limit) {
        let info = info.map_err(err)?;
        let c = info.object().map_err(err)?;
        let msg = c.message().map_err(err)?;
        let sig = c.author().map_err(err)?;
        let id = c.id().to_string();
        out.push(Commit {
            short: id.get(..7).unwrap_or(&id).to_owned(),
            id,
            title: msg.title.to_string().trim().to_owned(),
            author: sig.name.to_string(),
            time: sig.time().map_or(0, |t| t.seconds),
        });
    }
    Ok(out)
}

/// The sources of `folder` as they were at commit `rev` (an id, or a name such as
/// `HEAD~3`), with the same files the folder walk keeps; links are skipped.
///
/// # Errors
///
/// When `folder` is not in a git repository, `rev` names no commit, or a file cannot be read.
pub fn sources_at(folder: &Path, rev: &str) -> Result<Sources, HistoryError> {
    let (repo, prefix) = open(folder)?;
    let commit = repo
        .rev_parse_single(rev)
        .map_err(|e| HistoryError(format!("no commit {rev} ({e})")))?
        .object()
        .map_err(err)?
        .peel_to_commit()
        .map_err(err)?;
    let mut tree = commit.tree().map_err(err)?;
    if !prefix.is_empty() {
        let entry =
            tree.lookup_entry_by_path(&prefix).map_err(err)?.ok_or_else(|| HistoryError(format!("{prefix} is not in commit {rev}")))?;
        tree = entry.object().map_err(err)?.peel_to_tree().map_err(err)?;
    }
    let mut rec = gix::traverse::tree::Recorder::default();
    tree.traverse().breadthfirst(&mut rec).map_err(err)?;
    let mut files = Vec::new();
    for e in rec.records {
        // Plain and executable files only: a link is never followed.
        if !e.mode.is_blob() {
            continue;
        }
        let rel = e.filepath.to_string();
        if !is_kept(&rel) {
            continue;
        }
        let blob = repo.find_object(e.oid).map_err(err)?;
        if blob.data.len() as u64 > MAX_FILE_BYTES {
            continue;
        }
        if let Ok(text) = String::from_utf8(blob.data.clone()) {
            files.push((rel, text));
        }
    }
    let root: PathBuf = std::fs::canonicalize(folder).map_err(err)?;
    Ok(Sources::from_files(&root, files))
}
