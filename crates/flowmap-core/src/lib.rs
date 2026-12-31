//! Flowmap core: reads a codebase without executing anything in it and produces the data flow trace
//! defined in `docs/analyzer-spec.md`.
//!
//! The analysis is a language's (`flowmap-lang-ts` for TypeScript and JavaScript, `flowmap-lang-rust` for Rust,
//! `flowmap-lang-ruby` for Ruby);
//! what it found, and everything drawn from it, is `flowmap-model`'s. This crate is the one place that names
//! languages: [`Languages`] picks each use case's language and hands it the work (design: Languages).

pub use flowmap_lang_ruby::Ruby;
pub use flowmap_lang_rust::Rust;
pub use flowmap_lang_ts::*;
pub use flowmap_model::lang::{Done, FileChanges, Files, Kept, Language, Session, Settings};
pub use flowmap_model::{arena, catalog, compare, diagnostics, export, groups, model, system, trace, unknown, view};

use flowmap_model::health::Health;
use flowmap_model::lang::entry_file;
use flowmap_model::suggestion::Suggestion;
use std::path::Path;
use std::sync::atomic::AtomicBool;

/// The catalog that ships with Flowmap: every language's built-in entries.
#[must_use]
pub fn builtin_catalog() -> catalog::Catalog {
    Languages::default().builtin_catalog()
}

/// How to analyze, for every language: `flowmap_lang_ts::Options` with every language's built-in catalog.
#[derive(Clone, Debug)]
pub struct Options {
    pub tier: Tier,
    pub level: Level,
    /// The project's tsconfig, for TypeScript's Tier 2.
    pub tsconfig: Option<std::path::PathBuf>,
    /// The pinned native TypeScript compiler, for TypeScript's Tier 2 (`tsgo::dev_binary`, or the app's bundled one).
    pub tsc: Option<std::path::PathBuf>,
    /// What calls leaving the workspace mean: every language's built-in catalog, plus a project's.
    pub catalog: catalog::Catalog,
    /// Names given in the app (Rule 2.11).
    pub names: flow::Names,
}

impl Options {
    /// `tier` and `level`, with every language's built-in catalog and nothing else.
    #[must_use]
    pub fn new(tier: Tier, level: Level) -> Self {
        Self { tier, level, tsconfig: None, tsc: None, catalog: builtin_catalog(), names: flow::Names::default() }
    }

    /// TypeScript's own options: these, with its compiler and tsconfig.
    #[must_use]
    pub fn typescript(&self) -> flowmap_lang_ts::Options {
        TypeScript { tsc: self.tsc.clone(), tsconfig: self.tsconfig.clone() }.options(&settings(self))
    }
}

/// The languages Flowmap reads, in the order a file's language is looked for.
pub struct Languages(Vec<Box<dyn Language>>);

impl std::fmt::Debug for Languages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.0.iter().map(|l| l.id())).finish()
    }
}

impl Default for Languages {
    /// Every language Flowmap has, at Tier 1.
    fn default() -> Self {
        Self::new(vec![Box::new(TypeScript::default()), Box::new(Rust), Box::new(Ruby)])
    }
}

impl Languages {
    /// These languages, the first that reads a file being its language.
    #[must_use]
    pub fn new(langs: Vec<Box<dyn Language>>) -> Self {
        Self(langs)
    }

    /// Every language Flowmap has, with the Tier 2 tools `opts` names.
    #[must_use]
    pub fn for_options(opts: &Options) -> Self {
        Self::new(vec![Box::new(TypeScript { tsc: opts.tsc.clone(), tsconfig: opts.tsconfig.clone() }), Box::new(Rust), Box::new(Ruby)])
    }

    /// The language of `entry`'s code: the one it names, else the first that reads its file as source.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::NoLanguage` when it names a language Flowmap does not have, or none reads its file.
    pub fn of(&self, entry: &Entry) -> Result<&dyn Language, AnalyzeError> {
        let file = entry_file(entry);
        let picks = |l: &dyn Language| entry.language.as_ref().map_or_else(|| l.keeps(file) == Kept::Source, |id| l.id() == id);
        self.0
            .iter()
            .map(AsRef::as_ref)
            .find(|l| picks(*l))
            .ok_or_else(|| AnalyzeError::NoLanguage(entry.language.clone().unwrap_or_else(|| file.to_owned())))
    }

    /// Each language's built-in catalog as written, in the languages' order, for the app to list.
    #[must_use]
    pub fn builtin_catalog_texts(&self) -> Vec<&'static str> {
        self.0.iter().map(|l| l.builtin_catalog()).collect()
    }

    /// Every language's built-in catalog, one after another in the languages' order: a module names one
    /// language's library, so each language's walk meets only its own entries.
    ///
    /// # Panics
    ///
    /// If a catalog built into a language does not parse, which `every_builtin_catalog_parses` rules out.
    #[expect(clippy::expect_used, reason = "the built-in catalogs are constants, and a test parses each")]
    #[must_use]
    pub fn builtin_catalog(&self) -> catalog::Catalog {
        self.0.iter().fold(catalog::Catalog::default(), |all, l| {
            all.with(catalog::Catalog::parse(l.builtin_catalog()).expect("a built-in catalog parses"))
        })
    }

    /// Whether some language reads the file at `rel`, as loading the folder would: it keeps the file, and enters
    /// every folder on the way to it.
    #[must_use]
    pub fn keeps(&self, rel: &str) -> bool {
        let folders = rel.rsplit_once('/').map_or("", |(dir, _)| dir);
        self.0.iter().any(|l| l.keeps(rel) != Kept::No && folders.split('/').filter(|f| !f.is_empty()).all(|f| l.enters(f)))
    }

    /// Whether a change to the file at `path` can change some language's trace.
    #[must_use]
    pub fn watches(&self, path: &Path) -> bool {
        self.0.iter().any(|l| l.watches(path))
    }

    /// Whether every language skips folders called `name` (dependencies, build output): a folder one language
    /// reads is watched for it.
    #[must_use]
    pub fn skipped_dir(&self, name: &str) -> bool {
        self.0.iter().all(|l| l.skipped_dir(name))
    }

    /// One use case, by its language; `session` as `Language::analyze` keeps it.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::NoLanguage` when no language reads it, and the language's own errors.
    pub fn analyze(
        &self,
        src: &Path,
        entry: &Entry,
        settings: &Settings,
        session: &mut Option<Box<dyn Session>>,
    ) -> Result<model::Model, AnalyzeError> {
        self.of(entry)?.analyze(src, entry, settings, session)
    }

    /// One use case of files already read, at Tier 1.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::NoLanguage` when no language reads it, and the language's own errors.
    pub fn analyze_files(&self, root: &Path, files: &Files, entry: &Entry, settings: &Settings) -> Result<model::Model, AnalyzeError> {
        self.of(entry)?.analyze_files(root, files, entry, settings)
    }

    /// Several use cases at Tier 1, each language walking its own; each result goes to `done` with its index in
    /// `cases`. A case no language reads gets `AnalyzeError::NoLanguage`.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::Io` when `src` cannot be read.
    pub fn analyze_each(
        &self,
        src: &Path,
        cases: &[(Entry, model::Names)],
        catalog: &catalog::Catalog,
        stop: &AtomicBool,
        done: &Done<'_>,
    ) -> Result<(), AnalyzeError> {
        for (lang, picked) in self.split(cases.iter().map(|(e, _)| e), done) {
            let mine: Vec<(Entry, model::Names)> = picked.iter().filter_map(|&i| cases.get(i).cloned()).collect();
            lang.analyze_each(src, &mine, catalog, stop, &|k, m| {
                if let Some(&i) = picked.get(k) {
                    done(i, m);
                }
            })?;
        }
        Ok(())
    }

    /// As `analyze_each`, the results in the cases' order.
    ///
    /// # Errors
    ///
    /// As `analyze_each`.
    pub fn analyze_many(
        &self,
        src: &Path,
        cases: &[(Entry, model::Names)],
        catalog: &catalog::Catalog,
    ) -> Result<Vec<Result<model::Model, AnalyzeError>>, AnalyzeError> {
        let walked = std::sync::Mutex::new(Vec::new());
        self.analyze_each(src, cases, catalog, &AtomicBool::new(false), &|i, m| {
            walked.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((i, m));
        })?;
        let mut walked = walked.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
        walked.sort_by_key(|(i, _)| *i);
        debug_assert!(walked.iter().map(|(i, _)| *i).eq(0..cases.len()), "each case has exactly one result");
        Ok(walked.into_iter().map(|(_, m)| m).collect())
    }

    /// The use cases every language finds under `src` (Rule 6.13), language by language.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::Io` when `src` cannot be read.
    pub fn suggest(&self, src: &Path, catalog: &catalog::Catalog) -> Result<Vec<Suggestion>, AnalyzeError> {
        let mut all = Vec::new();
        for lang in &self.0 {
            all.extend(lang.suggest(src, catalog)?);
        }
        // Across languages a repeated `delivery-stage` is `delivery-stage-2`, or the next number no id has.
        // Every id a language gave is taken first, so only repeats change. With `n` suggestions at most
        // `n` ids are taken, so one of `-2` to `-(n + 1)` is free.
        let free = 2..=all.len() + 1;
        let mut taken: std::collections::BTreeSet<String> = all.iter().map(|s| s.id.clone()).collect();
        let mut given = std::collections::BTreeSet::new();
        for s in &mut all {
            if !given.insert(s.id.clone()) {
                let id = free.clone().map(|n| format!("{}-{n}", s.id)).find(|id| !taken.contains(id)).unwrap_or_default();
                taken.insert(id.clone());
                s.id = id;
            }
        }
        Ok(all)
    }

    /// Whether each of `cases` still finds its code (Rule 6.17), in the cases' order. A case no language reads
    /// needs attention as one whose code is gone does.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::Io` when `src` cannot be read.
    pub fn check(&self, src: &Path, cases: &[(String, Entry)], catalog: &catalog::Catalog) -> Result<Vec<Health>, AnalyzeError> {
        let mut all = Vec::new();
        for lang in &self.0 {
            let mine: Vec<(String, Entry)> = cases.iter().filter(|(_, e)| self.of(e).is_ok_and(|l| l.id() == lang.id())).cloned().collect();
            if !mine.is_empty() {
                all.extend(lang.check(src, &mine, catalog)?);
            }
        }
        for (id, e) in cases {
            if let Err(err) = self.of(e) {
                all.push(Health {
                    id: id.clone(),
                    entry: e.entry.clone(),
                    site: e.site.clone(),
                    problem: Some(err.to_string()),
                    candidates: Vec::new(),
                    key_site: None,
                });
            }
        }
        all.sort_by_key(|h| cases.iter().position(|(id, _)| *id == h.id));
        Ok(all)
    }

    /// The files of `src` some language reads.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::Io` when a folder, or a source file, cannot be read.
    pub fn load(&self, src: &Path) -> Result<Files, AnalyzeError> {
        let mut all = std::collections::BTreeMap::new();
        for lang in &self.0 {
            for (rel, text) in Files::load(src, lang.as_ref())?.into_vec() {
                all.entry(rel).or_insert(text);
            }
        }
        Ok(Files::new(all.into_iter().collect()))
    }

    /// Each language with the indices of the entries it reads; the rest get `AnalyzeError::NoLanguage` from `done`.
    fn split<'e>(&self, entries: impl Iterator<Item = &'e Entry>, done: &Done<'_>) -> Vec<(&dyn Language, Vec<usize>)> {
        let mut by: Vec<(&dyn Language, Vec<usize>)> = Vec::new();
        for (i, entry) in entries.enumerate() {
            match self.of(entry) {
                Ok(lang) => match by.iter_mut().find(|(l, _)| l.id() == lang.id()) {
                    Some((_, picked)) => picked.push(i),
                    None => by.push((lang, vec![i])),
                },
                Err(e) => done(i, Err(e)),
            }
        }
        by
    }
}

/// The settings every language takes, from `opts`.
#[must_use]
pub fn settings(opts: &Options) -> Settings {
    Settings { tier: opts.tier, level: opts.level, catalog: opts.catalog.clone(), names: opts.names.clone() }
}

/// Analyzes the folder `src` for one use case, in its language.
///
/// # Errors
///
/// As `analyze_model`.
pub fn analyze(src: &Path, entry: &Entry, opts: &Options) -> Result<Trace, AnalyzeError> {
    Ok(analyze_model(src, entry, opts)?.trace_at(opts.level))
}

/// Runs the analysis once; the model writes the trace for any set of open boxes.
///
/// # Errors
///
/// `AnalyzeError::NoLanguage` when no language reads the entry, and its language's errors.
pub fn analyze_model(src: &Path, entry: &Entry, opts: &Options) -> Result<model::Model, AnalyzeError> {
    analyze_keeping(src, entry, opts, &mut None)
}

/// Like `analyze_model`, with the session (TypeScript's compiler) in `slot`: one kept there is used, and at
/// Tier 2 with an empty slot the one this run starts is left in it for the next run.
///
/// # Errors
///
/// As `analyze_model`.
pub fn analyze_keeping(
    src: &Path,
    entry: &Entry,
    opts: &Options,
    slot: &mut Option<Box<dyn Session>>,
) -> Result<model::Model, AnalyzeError> {
    Languages::for_options(opts).analyze(src, entry, &settings(opts), slot)
}

/// One use case of files already read, such as the code at an earlier commit (design: Comparing commits).
///
/// Always Tier 1, whatever `opts.tier` says. `root` names the folder they are read as being in.
///
/// # Errors
///
/// `AnalyzeError::NoLanguage` when no language reads the entry, `EntryNotFound` or `SiteNotFound` when it
/// is not in the files.
pub fn analyze_sources(files: &Files, root: &Path, entry: &Entry, opts: &Options) -> Result<model::Model, AnalyzeError> {
    Languages::for_options(opts).analyze_files(root, files, entry, &settings(opts))
}

/// One TypeScript use case with the compiler `kept` from an earlier analysis (the Tier 2 tests' way in).
///
/// # Errors
///
/// `AnalyzeError::NoLanguage` when the entry is not TypeScript's, and `flowmap_lang_ts::analyze_with`'s errors.
pub fn analyze_with(src: &Path, entry: &Entry, opts: &Options, kept: Option<&mut tsgo::Tsgo>) -> Result<model::Model, AnalyzeError> {
    let langs = Languages::for_options(opts);
    let lang = langs.of(entry)?;
    if lang.id() != TypeScript::default().id() {
        return Err(AnalyzeError::NoLanguage(lang.id().to_owned()));
    }
    flowmap_lang_ts::analyze_with(src, entry, &opts.typescript(), kept)
}

/// Starts TypeScript's native compiler for `opts`' tsconfig, to keep between analyses (`analyze_with`).
///
/// # Errors
///
/// As `flowmap_lang_ts::open_tsgo`.
pub fn open_tsgo(opts: &Options) -> Result<tsgo::Tsgo, AnalyzeError> {
    flowmap_lang_ts::open_tsgo(&opts.typescript())
}

/// Several use cases of one folder at Tier 1, for the system view (design: System view), in the cases' order.
///
/// # Errors
///
/// `AnalyzeError::Io` when `src` cannot be read; each case's own result carries its errors.
pub fn analyze_many(
    src: &Path,
    cases: &[(Entry, model::Names)],
    catalog: &catalog::Catalog,
) -> Result<Vec<Result<model::Model, AnalyzeError>>, AnalyzeError> {
    Languages::default().analyze_many(src, cases, catalog)
}

/// As `analyze_many`, each result handed to `done` with its index in `cases` as soon as it is walked. Once
/// `stop` is set, the walks not yet started are skipped.
///
/// # Errors
///
/// `AnalyzeError::Io` when `src` cannot be read.
pub fn analyze_each(
    src: &Path,
    cases: &[(Entry, model::Names)],
    catalog: &catalog::Catalog,
    stop: &AtomicBool,
    done: &Done<'_>,
) -> Result<(), AnalyzeError> {
    Languages::default().analyze_each(src, cases, catalog, stop, done)
}

/// Whether a change to the file at `path` can change a trace, in any language.
#[must_use]
pub fn watches(path: &Path) -> bool {
    Languages::default().watches(path)
}

/// Whether the app's watcher skips folders called `name`: every language skips them.
#[must_use]
pub fn skipped_dir(name: &str) -> bool {
    Languages::default().skipped_dir(name)
}

/// Use cases the code probably has, in every language (Rule 6.13).
pub mod suggest {
    pub use flowmap_lang_ts::suggest::*;

    use crate::{AnalyzeError, Languages, catalog::Catalog};
    use std::path::Path;

    /// The use cases under `src`, with the built-in catalog.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::Io` when `src` cannot be read.
    pub fn suggest(src: &Path) -> Result<Vec<Suggestion>, AnalyzeError> {
        suggest_with(src, &crate::builtin_catalog())
    }

    /// The use cases under `src`, with `catalog`'s entry points too.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::Io` when `src` cannot be read.
    pub fn suggest_with(src: &Path, catalog: &Catalog) -> Result<Vec<Suggestion>, AnalyzeError> {
        Languages::default().suggest(src, catalog)
    }
}

/// Whether use cases still find their code, in every language (Rule 6.17).
pub mod check {
    pub use flowmap_lang_ts::check::*;

    use crate::{AnalyzeError, Entry, Languages, catalog::Catalog};
    use std::path::Path;

    /// Each of `cases`' health, in their order.
    ///
    /// # Errors
    ///
    /// `AnalyzeError::Io` when `src` cannot be read.
    pub fn check(src: &Path, cases: &[(String, Entry)], catalog: &Catalog) -> Result<Vec<Health>, AnalyzeError> {
        Languages::default().check(src, cases, catalog)
    }
}

/// The code at earlier commits, read for every language (design: Comparing commits).
#[cfg(feature = "git")]
pub mod history {
    pub use flowmap_model::history::{Commit, HistoryError, commits};

    use crate::{Files, Languages};
    use std::path::Path;

    /// The files of `folder` at the commit `rev` that some language reads.
    ///
    /// # Errors
    ///
    /// As `flowmap_model::history::sources_at`.
    pub fn sources_at(folder: &Path, rev: &str) -> Result<Files, HistoryError> {
        let langs = Languages::default();
        flowmap_model::history::sources_at(folder, rev, &|rel| langs.keeps(rel))
    }
}

#[cfg(test)]
mod tests {
    use super::Languages;
    use flowmap_model::catalog::Catalog;

    #[test]
    fn every_builtin_catalog_parses() {
        for text in Languages::default().builtin_catalog_texts() {
            Catalog::parse(text).unwrap();
        }
    }

    // Each file goes to the language that reads it: a `.rs` entry is Rust's, a `.ts` one TypeScript's, and
    // folders either language reads are watched.
    #[test]
    fn rust_is_one_of_the_languages() {
        let langs = Languages::default();
        let entry = |e: &str| crate::Entry { entry: e.into(), actor: "User".into(), event: None, site: None, language: None };
        assert_eq!(langs.of(&entry("src/main.rs#main")).unwrap().id(), "rust");
        assert_eq!(langs.of(&entry("src/index.ts#main")).unwrap().id(), "typescript");
        assert!(langs.keeps("crates/a/src/lib.rs") && langs.keeps("crates/a/Cargo.toml") && !langs.keeps("target/debug/x.rs"));
        assert!(langs.watches(std::path::Path::new("/p/src/lib.rs")) && langs.skipped_dir("target") && !langs.skipped_dir("src"));
    }

    // A `.rb` entry, or one in a `Rakefile`, is Ruby's. Its gems are not read, and a folder another language
    // skips stays skipped with Ruby among the languages (Rust's `target`).
    #[test]
    fn ruby_is_one_of_the_languages() {
        let langs = Languages::default();
        let entry = |e: &str| crate::Entry { entry: e.into(), actor: "User".into(), event: None, site: None, language: None };
        assert_eq!(langs.of(&entry("app/models/user.rb#User#save")).unwrap().id(), "ruby");
        assert_eq!(langs.of(&entry("Rakefile#helper")).unwrap().id(), "ruby");
        assert!(langs.keeps("app/models/user.rb") && langs.keeps("lib/tasks/db.rake") && !langs.keeps("vendor/bundle/gems/x.rb"));
        assert!(langs.watches(std::path::Path::new("/p/app/models/user.rb")));
        assert!(langs.skipped_dir("target") && langs.skipped_dir("node_modules") && !langs.skipped_dir("app"));
    }

    #[test]
    fn the_builtin_catalog_is_every_languages_in_order() {
        use flowmap_model::lang::Language as _;
        let ts = Catalog::parse(flowmap_lang_ts::BUILTIN_CATALOG).unwrap();
        let rust = Catalog::parse(super::Rust.builtin_catalog()).unwrap();
        let ruby = Catalog::parse(super::Ruby.builtin_catalog()).unwrap();
        assert_eq!(super::builtin_catalog(), ts.with(rust).with(ruby));
    }

    // `Options::new` reads with every language's built-in catalog: a Rust use case's file read reaches the
    // FileSystem without the caller naming Rust's catalog.
    #[test]
    fn new_options_carry_every_languages_catalog() {
        let files = crate::Files::new(vec![
            ("Cargo.toml".into(), "[package]\nname = \"app\"\n".into()),
            ("src/main.rs".into(), "fn main() {\n    let text = std::fs::read_to_string(\"a.txt\");\n}\n".into()),
        ]);
        let entry = crate::Entry { entry: "src/main.rs#main".into(), actor: "User".into(), event: None, site: None, language: None };
        let opts = crate::Options::new(crate::Tier::One, crate::Level::Function);
        let model = crate::analyze_sources(&files, std::path::Path::new("/p"), &entry, &opts).unwrap();
        let trace = model.trace_at(crate::Level::Function).to_string();
        assert!(trace.contains("actor:FileSystem"), "{trace}");
        assert_eq!(opts.catalog, super::builtin_catalog());
    }
}
