//! Flowmap's Rust frontend (design: Languages). It reads `.rs` files with `syn` and `Cargo.toml` manifests as
//! TOML, and never runs anything in them: no `cargo`, no build script, no proc macro, no `rustc`; macros are
//! never expanded. Tier 1 only.
//!
//! So far it reads the code ([`facts`], [`workspace`]) and reports a use case's entry: the actor's exchange with
//! the entry function, its parameters as what the actor gives. The walk through the entry's body comes next.

mod facts;
mod workspace;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use flowmap_model::catalog::Catalog;
use flowmap_model::diagnostics::Diagnostics;
use flowmap_model::health::Health;
use flowmap_model::lang::{Done, Files, Kept, Language, Session, Settings, entry_file};
use flowmap_model::model::{Datum, Exchange, Model, Names, Parts};
use flowmap_model::suggestion::{Suggestion, slug};
use flowmap_model::{AnalyzeError, Entry};

use crate::facts::FnFact;
use crate::workspace::{RootKind, Workspace};

/// The Rust language: `.rs` files, and `Cargo.toml` for crates.
#[derive(Clone, Copy, Debug, Default)]
pub struct Rust;

/// Folders never read: build output, and other languages' dependencies.
const SKIPPED: [&str; 2] = ["target", "node_modules"];

/// Frees the spans `syn` recorded on this thread when dropped: `proc-macro2` keeps every parsed file's text
/// for line numbers until told to forget it, so a long-lived app would otherwise grow with each analysis.
struct Spans;

impl Drop for Spans {
    fn drop(&mut self) {
        proc_macro2::extra::invalidate_current_thread_spans();
    }
}

/// Reads `files`, with every span freed afterwards (facts hold lines, never spans).
fn read(files: &Files) -> Workspace {
    let _spans = Spans;
    Workspace::read(files)
}

impl Workspace {
    /// The function an entry names: `file#name`, `file#Type.method`, `file#module::name`.
    fn function(&self, entry: &str) -> Option<(&str, &FnFact)> {
        let (file, local) = entry.split_once('#')?;
        let (file, facts) = self.facts.get_key_value(file)?;
        facts.fns.iter().find(|f| f.local_id() == local).map(|f| (file.as_str(), f))
    }

    fn diagnostics(&self) -> Diagnostics {
        Diagnostics {
            files: u32::try_from(self.facts.len() + self.broken.len()).unwrap_or(u32::MAX),
            broken: self.broken.clone(),
            imports: self.mod_decls,
            resolved: self.mod_resolved,
            unresolved: self.unresolved.clone(),
            ..Diagnostics::default()
        }
    }
}

/// The model of `entry`: the actor hands the entry function its parameters (a method's receiver is not
/// something the actor gives) and gets back nothing yet; the walk through its body is still to come.
fn model(ws: &Workspace, entry: &Entry, names: &Names) -> Result<Model, AnalyzeError> {
    if let Some(site) = &entry.site {
        return Err(AnalyzeError::SiteNotFound(format!("{site}: Rust entries by site are not read yet")));
    }
    let (file, f) = ws.function(&entry.entry).ok_or_else(|| AnalyzeError::EntryNotFound(entry.entry.clone()))?;
    let at = format!("{file}:{}", f.line);
    let mut parts = Parts::default();
    parts.actors.push(format!("actor {} : entry {}", entry.actor, entry.entry));
    parts.code.insert(entry.entry.clone(), at.clone());
    let mut given = BTreeSet::new();
    for p in f.params.iter().filter(|p| p.name != "self" && p.name != "_") {
        parts.data.push(Datum { name: Some(p.name.clone()), site: Some(at.clone()), at: Some(at.clone()), ..Datum::default() });
        given.insert(parts.data.len() - 1);
    }
    parts.exchanges.push(Exchange {
        asker: format!("actor:{}", entry.actor),
        answerer: entry.entry.clone(),
        given,
        got: BTreeSet::new(),
        case: 0,
        when: None,
        written: None,
        site: None,
        function: None,
        target: None,
        at: None,
        line: Some(at),
    });
    let mut m = Model::new(parts);
    m.rename(names);
    m.diagnostics = ws.diagnostics();
    Ok(m)
}

impl Language for Rust {
    fn id(&self) -> &'static str {
        "rust"
    }

    fn keeps(&self, rel: &str) -> Kept {
        let name = rel.rsplit_once('/').map_or(rel, |(_, name)| name);
        if Path::new(name).extension().is_some_and(|x| x == "rs") {
            Kept::Source
        } else if name == "Cargo.toml" {
            Kept::Optional
        } else {
            Kept::No
        }
    }

    fn enters(&self, name: &str) -> bool {
        !name.starts_with('.') && !SKIPPED.contains(&name)
    }

    fn watches(&self, path: &Path) -> bool {
        path.extension().is_some_and(|x| x == "rs") || path.file_name().is_some_and(|n| n == "Cargo.toml")
    }

    fn skipped_dir(&self, name: &str) -> bool {
        !self.enters(name)
    }

    fn builtin_catalog(&self) -> &'static str {
        ""
    }

    fn analyze(
        &self,
        src: &Path,
        entry: &Entry,
        settings: &Settings,
        _session: &mut Option<Box<dyn Session>>,
    ) -> Result<Model, AnalyzeError> {
        self.analyze_files(src, &Files::load(src, self)?, entry, settings)
    }

    fn analyze_files(&self, _root: &Path, files: &Files, entry: &Entry, settings: &Settings) -> Result<Model, AnalyzeError> {
        model(&read(files), entry, &settings.names)
    }

    fn analyze_each(
        &self,
        src: &Path,
        cases: &[(Entry, Names)],
        _catalog: &Catalog,
        stop: &AtomicBool,
        done: &Done<'_>,
    ) -> Result<(), AnalyzeError> {
        let ws = read(&Files::load(src, self)?);
        for (i, (entry, names)) in cases.iter().enumerate() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            done(i, model(&ws, entry, names));
        }
        Ok(())
    }

    /// Every binary's `fn main`, run by the User.
    fn suggest(&self, src: &Path, _catalog: &Catalog) -> Result<Vec<Suggestion>, AnalyzeError> {
        let ws = read(&Files::load(src, self)?);
        let mut out = Vec::new();
        for c in &ws.crates {
            for root in &c.roots {
                let RootKind::Bin(bin) = &root.kind else { continue };
                let main = ws.facts.get(&root.file).and_then(|f| f.fns.iter().find(|f| f.local_id() == "main" && !f.test));
                let Some(main) = main else { continue };
                let entry = Entry { entry: format!("{}#main", root.file), actor: "User".into(), event: None, site: None, language: None };
                out.push(Suggestion {
                    id: slug(bin),
                    title: bin.clone(),
                    entry,
                    at: format!("{}:{}", root.file, main.line),
                    package: Some(c.name.clone()),
                });
            }
        }
        Ok(out)
    }

    fn check(&self, src: &Path, cases: &[(String, Entry)], _catalog: &Catalog) -> Result<Vec<Health>, AnalyzeError> {
        let ws = read(&Files::load(src, self)?);
        Ok(cases
            .iter()
            .map(|(id, e)| Health {
                id: id.clone(),
                entry: e.entry.clone(),
                site: e.site.clone(),
                problem: ws.function(&e.entry).is_none().then(|| format!("no function {} in {}", e.entry, entry_file(e))),
                candidates: Vec::new(),
                key_site: None,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use flowmap_model::{Level, Tier};

    use super::*;

    fn files(list: &[(&str, &str)]) -> Files {
        Files::new(list.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect())
    }

    fn settings() -> Settings {
        Settings { tier: Tier::One, level: Level::Function, catalog: Catalog::default(), names: Names::default() }
    }

    fn entry(e: &str) -> Entry {
        Entry { entry: e.to_owned(), actor: "User".into(), event: None, site: None, language: None }
    }

    const APP: [(&str, &str); 3] = [
        ("Cargo.toml", "[package]\nname = \"todo-cli\"\n"),
        ("src/main.rs", "mod store;\n\nfn main() {\n    store::Store::open().add(\"x\".into());\n}\n"),
        (
            "src/store.rs",
            "pub struct Store;\nimpl Store {\n    pub fn open() -> Self { Self }\n    pub fn add(&mut self, title: String) {}\n}\n",
        ),
    ];

    #[test]
    fn keeps_rust_sources_and_manifests_and_skips_build_output() {
        assert_eq!(Rust.keeps("src/main.rs"), Kept::Source);
        assert_eq!(Rust.keeps("crates/a/Cargo.toml"), Kept::Optional);
        assert_eq!(Rust.keeps("src/index.ts"), Kept::No);
        assert!(!Rust.enters("target") && !Rust.enters(".git") && Rust.enters("src"));
        assert!(Rust.watches(Path::new("/p/Cargo.toml")) && Rust.watches(Path::new("/p/src/a.rs")));
    }

    #[test]
    fn the_actor_hands_the_entry_its_parameters_but_not_the_receiver() {
        let m = Rust.analyze_files(Path::new("."), &files(&APP), &entry("src/store.rs#Store.add"), &settings()).unwrap();
        let trace = m.trace_at(Level::Function).to_string();
        assert!(trace.contains("actor User : entry src/store.rs#Store.add"), "{trace}");
        assert!(trace.contains("title"), "{trace}");
        assert!(!trace.contains("self"), "{trace}");
        assert_eq!((m.diagnostics.files, m.diagnostics.imports, m.diagnostics.resolved), (2, 1, 1));
    }

    #[test]
    fn a_missing_entry_or_a_site_is_an_error_and_a_broken_file_a_diagnostic() {
        let missing = Rust.analyze_files(Path::new("."), &files(&APP), &entry("src/main.rs#nope"), &settings());
        assert!(matches!(missing, Err(AnalyzeError::EntryNotFound(_))));
        let mut sited = entry("src/main.rs#main");
        sited.site = Some("src/main.rs:3".into());
        assert!(matches!(Rust.analyze_files(Path::new("."), &files(&APP), &sited, &settings()), Err(AnalyzeError::SiteNotFound(_))));
        let mut broken = APP.to_vec();
        broken.push(("src/half.rs", "fn half( {"));
        let m = Rust.analyze_files(Path::new("."), &files(&broken), &entry("src/main.rs#main"), &settings()).unwrap();
        assert_eq!(m.diagnostics.broken.len(), 1);
        assert_eq!(m.diagnostics.broken[0].file, "src/half.rs");
    }

    #[test]
    fn suggests_each_binarys_main() {
        let dir = std::env::temp_dir().join(format!("flowmap-rust-suggest-{}", std::process::id()));
        for (rel, text) in APP {
            let path = dir.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        std::fs::create_dir_all(dir.join("target/debug")).unwrap();
        std::fs::write(dir.join("target/debug/build.rs"), "fn main() {}").unwrap();
        let s = Rust.suggest(&dir, &Catalog::default()).unwrap();
        let health =
            Rust.check(&dir, &[("todo".into(), entry("src/main.rs#main")), ("gone".into(), entry("src/main.rs#old"))], &Catalog::default());
        std::fs::remove_dir_all(&dir).unwrap();
        let [one] = s.as_slice() else { panic!("{s:?}") };
        assert_eq!((one.id.as_str(), one.entry.entry.as_str(), one.at.as_str()), ("todo-cli", "src/main.rs#main", "src/main.rs:3"));
        assert_eq!(one.package.as_deref(), Some("todo-cli"));
        let health = health.unwrap();
        assert!(health[0].problem.is_none());
        assert!(health[1].problem.is_some());
    }

    #[test]
    fn reads_flowmaps_own_workspace() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let ws = read(&Files::load(&root, &Rust).unwrap());
        assert!(ws.broken.is_empty(), "{:?}", ws.broken);
        assert!(ws.unresolved.is_empty(), "{:?}", ws.unresolved);
        assert!(ws.crates.iter().any(|c| c.lib == "flowmap_lang_rust"));
        let s = Rust.suggest(&root, &Catalog::default()).unwrap();
        assert!(s.iter().any(|s| s.entry.entry == "crates/flowmap-cli/src/main.rs#main"), "{s:?}");
    }
}
