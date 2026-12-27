//! The interface a language frontend implements (design: Languages).
//!
//! A frontend reads a folder of one language's code, never running any of it, and reports what one use case
//! does as a [`Model`]. Everything after that (traces, views, exports, comparisons, the system view) is the
//! model's, so it is the same for every language. The facade (`flowmap-core`) picks each use case's language:
//! the one its entry names, else the one that reads its entry file.

use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::catalog::Catalog;
use crate::health::Health;
use crate::model::{Model, Names};
use crate::suggestion::Suggestion;
use crate::{AnalyzeError, Entry, Level, Tier};

/// Files larger than this are never read (design doc, Security).
pub const MAX_FILE_BYTES: u64 = 1 << 20;

/// Whether a language reads a file, and what a file it cannot read means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// Not one of the language's files.
    No,
    /// A source file: one that cannot be read fails the analysis.
    Source,
    /// A file read when it can be, such as a package manifest: one that cannot be read is skipped.
    Optional,
}

/// Files already read, by path relative to their folder with `/` between names, in path order: what a frontend
/// analyzes. From the folder (`Files::load`) or from an earlier commit (`history::sources_at`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files(Vec<(String, String)>);

impl Files {
    /// Files from paths and texts, sorted by path.
    #[must_use]
    pub fn new(mut files: Vec<(String, String)>) -> Self {
        files.sort();
        Self(files)
    }

    /// The files of `root` that `lang` reads. Links are never followed, folders `lang` does not enter are not
    /// read, and files over `MAX_FILE_BYTES` are skipped.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::Io` when a folder, or a source file, cannot be read.
    pub fn load(root: &Path, lang: &dyn Language) -> Result<Self, AnalyzeError> {
        let mut found = Vec::new();
        collect(root, root, lang, &mut found)?;
        let mut files = Vec::new();
        for (rel, path, kept) in found {
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(_) if kept == Kept::Optional => continue,
                Err(e) => return Err(AnalyzeError::Io(path, e)),
            };
            if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
                continue;
            }
            match std::fs::read_to_string(&path) {
                Ok(text) => files.push((rel, text)),
                Err(_) if kept == Kept::Optional => {}
                Err(e) => return Err(AnalyzeError::Io(path, e)),
            }
        }
        Ok(Self::new(files))
    }

    /// Of these files, the ones `keep` keeps.
    #[must_use]
    pub fn filter(&self, keep: &dyn Fn(&str) -> bool) -> Self {
        Self(self.0.iter().filter(|(rel, _)| keep(rel)).cloned().collect())
    }

    /// Each file's path and text.
    #[must_use]
    pub fn as_slice(&self) -> &[(String, String)] {
        &self.0
    }

    #[must_use]
    pub fn into_vec(self) -> Vec<(String, String)> {
        self.0
    }
}

/// Every file under `dir` that `lang` keeps, with its path relative to `root`.
fn collect(root: &Path, dir: &Path, lang: &dyn Language, out: &mut Vec<(String, PathBuf, Kept)>) -> Result<(), AnalyzeError> {
    let entries = std::fs::read_dir(dir).map_err(|e| AnalyzeError::Io(dir.into(), e))?;
    for e in entries.flatten() {
        // Never follow links out of the folder.
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if ft.is_dir() {
            if lang.enters(&name) {
                collect(root, &p, lang, out)?;
            }
            continue;
        }
        let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
        match lang.keeps(&rel) {
            Kept::No => {}
            kept => out.push((rel, p, kept)),
        }
    }
    Ok(())
}

/// Files that changed on disk since an analysis, as absolute paths: what a kept session is told.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileChanges {
    pub changed: Vec<PathBuf>,
    pub created: Vec<PathBuf>,
    pub deleted: Vec<PathBuf>,
}

impl FileChanges {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.created.is_empty() && self.deleted.is_empty()
    }
}

/// What every language's analysis is asked for, besides the code: the tier, the level of the written trace,
/// what calls leaving the code mean, and names given in the app.
#[derive(Clone, Debug)]
pub struct Settings {
    pub tier: Tier,
    pub level: Level,
    pub catalog: Catalog,
    pub names: Names,
}

/// Where each use case's result goes as soon as it is walked: its index in the cases, and the result.
pub type Done<'d> = dyn Fn(usize, Result<Model, AnalyzeError>) + Sync + 'd;

/// A language's Tier 2 helper kept between analyses of one project (TypeScript's compiler).
///
/// It is told which files changed instead of being started again. Its results must equal a fresh one's
/// (design: Incremental).
pub trait Session: Send {
    /// Tells the session what changed since its last analysis.
    ///
    /// # Errors
    ///
    /// When the session can no longer be used; the caller drops it and the next analysis starts another.
    fn apply(&mut self, changes: &FileChanges) -> Result<(), String>;

    /// Whether `changes` can change how every file reads (a project configuration), so a fresh session is needed.
    fn needs_restart(&self, changes: &FileChanges) -> bool;

    /// The session as its language's own type.
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// A language frontend. Each reads only its own files, runs nothing it reads, and reports models in the
/// trace's terms (spec: Rules 1–10).
pub trait Language: Send + Sync {
    /// The name a use case gives to choose this language: `typescript`.
    fn id(&self) -> &'static str;

    /// Whether the analysis reads the file at `rel`, relative to the source folder.
    fn keeps(&self, rel: &str) -> Kept;

    /// Whether the analysis reads the folder called `name`.
    fn enters(&self, name: &str) -> bool;

    /// Whether a change to the file at `path` can change a trace, as the app's watcher passes changes on.
    fn watches(&self, path: &Path) -> bool;

    /// Folders the app's watcher never watches: dependencies and build output.
    fn skipped_dir(&self, name: &str) -> bool;

    /// The catalog that ships with this language, as TOML (spec: Rule 6): what calls into its standard library
    /// and common packages mean. A project's `.flowmap/catalog.toml` is added to every language's.
    fn builtin_catalog(&self) -> &'static str;

    /// One use case of the folder `src`. A `session` it was given is updated already; with `settings` at
    /// Tier 2 and none given, the one this analysis starts is left in it for the next.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::Io` when `src` cannot be read, `EntryNotFound` or `SiteNotFound` when the entry is not
    /// in the code, and `Tier2` when the Tier 2 helper fails.
    fn analyze(
        &self,
        src: &Path,
        entry: &Entry,
        settings: &Settings,
        session: &mut Option<Box<dyn Session>>,
    ) -> Result<Model, AnalyzeError>;

    /// One use case of files already read, such as the code at an earlier commit, at Tier 1. `root` names the
    /// folder they are read as being in.
    ///
    /// # Errors
    ///
    /// `EntryNotFound` or `SiteNotFound` when the entry is not in the files.
    fn analyze_files(&self, root: &Path, files: &Files, entry: &Entry, settings: &Settings) -> Result<Model, AnalyzeError>;

    /// Several use cases of the folder `src` at Tier 1, each handed to `done` as it is walked, with its index
    /// in `cases`. Once `stop` is set, the ones not started are skipped.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::Io` when `src` cannot be read; each case's own result carries its errors.
    fn analyze_each(
        &self,
        src: &Path,
        cases: &[(Entry, Names)],
        catalog: &Catalog,
        stop: &AtomicBool,
        done: &Done<'_>,
    ) -> Result<(), AnalyzeError>;

    /// The use cases the code under `src` probably has (Rule 6.13), in file and line order.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::Io` when `src` cannot be read.
    fn suggest(&self, src: &Path, catalog: &Catalog) -> Result<Vec<Suggestion>, AnalyzeError>;

    /// Whether each of `cases`, all with entries in `src`, still finds its code (Rule 6.17).
    ///
    /// # Errors
    ///
    /// `AnalyzeError::Io` when `src` cannot be read.
    fn check(&self, src: &Path, cases: &[(String, Entry)], catalog: &Catalog) -> Result<Vec<Health>, AnalyzeError>;
}

/// The file part of an entry, `src/app.ts` of `src/app.ts#main`.
#[must_use]
pub fn entry_file(entry: &Entry) -> &str {
    entry.entry.split_once('#').map_or(entry.entry.as_str(), |(file, _)| file)
}
