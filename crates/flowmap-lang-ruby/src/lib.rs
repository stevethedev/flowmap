//! Flowmap's Ruby frontend (design: Languages). It reads `.rb`, `.rake`, `.ru` files and `Rakefile`s with
//! prism, Ruby's own parser, and never runs anything in them: no `ruby`, no Bundler, no Rake, no gem's code.
//! Tier 1 only.
//!
//! So far it reads the code ([`facts`]) and reports a use case's entry: the actor's exchange with the entry
//! method, its named parameters as what the actor gives. The walk through the entry's body comes next.
//!
//! An entry names a method by file and its Ruby name: `app/models/user.rb#Admin::User#save` for an instance
//! method, `…#Admin::User.find` for a class method, `lib/tasks.rb#helper` at the top level.

mod facts;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use flowmap_model::catalog::Catalog;
use flowmap_model::diagnostics::{Broken, Diagnostics};
use flowmap_model::health::Health;
use flowmap_model::lang::{Done, Files, Kept, Language, Session, Settings, entry_file};
use flowmap_model::model::{Datum, Exchange, Model, Names, Parts};
use flowmap_model::suggestion::Suggestion;
use flowmap_model::{AnalyzeError, Entry};

use crate::facts::{FileFacts, MethodFact};

/// The Ruby language: `.rb`, `.rake` and `.ru` files, and `Rakefile`s.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ruby;

/// Folders never read: installed gems (`vendor/bundle`), other languages' dependencies, and what a Rails app
/// writes while it runs.
const SKIPPED: [&str; 5] = ["vendor", "node_modules", "tmp", "log", "coverage"];

/// Files read as Ruby by name, not by extension.
const NAMED: [&str; 1] = ["Rakefile"];

const EXTENSIONS: [&str; 3] = ["rb", "rake", "ru"];

fn is_ruby(name: &str) -> bool {
    NAMED.contains(&name) || Path::new(name).extension().and_then(|x| x.to_str()).is_some_and(|x| EXTENSIONS.contains(&x))
}

/// Every file's facts, and the files that do not parse.
#[derive(Debug, Default)]
struct Code {
    facts: BTreeMap<String, FileFacts>,
    broken: Vec<Broken>,
}

impl Code {
    fn read(files: &Files) -> Self {
        let mut code = Self::default();
        // A snapshot may hold other languages' files: only Ruby's are read, as `Files::load` would pick them.
        for (rel, text) in files.as_slice().iter().filter(|(rel, _)| Ruby.keeps(rel) == Kept::Source) {
            match facts::read(text) {
                Ok(f) => {
                    code.facts.insert(rel.clone(), f);
                }
                Err(e) => code.broken.push(Broken { file: rel.clone(), line: e.line, message: e.message }),
            }
        }
        code
    }

    /// The method an entry names. A class reopened in one file may define a method twice; Ruby keeps the last.
    fn method(&self, entry: &str) -> Option<(&str, &MethodFact)> {
        let (file, local) = entry.split_once('#')?;
        let (file, facts) = self.facts.get_key_value(file)?;
        facts.methods.iter().rev().find(|m| m.local_id() == local).map(|m| (file.as_str(), m))
    }

    fn diagnostics(&self) -> Diagnostics {
        Diagnostics {
            files: u32::try_from(self.facts.len() + self.broken.len()).unwrap_or(u32::MAX),
            broken: self.broken.clone(),
            ..Diagnostics::default()
        }
    }
}

/// Why an entry with `site` cannot be analyzed yet: what `model` refuses it with and `check` reports.
fn unread_site(site: &str) -> String {
    format!("{site}: Ruby entries by site are not read yet")
}

/// The model of `entry`: the actor hands the entry method its named parameters and gets back nothing yet; the
/// walk through its body is still to come.
fn model(code: &Code, entry: &Entry, names: &Names) -> Result<Model, AnalyzeError> {
    if let Some(site) = &entry.site {
        return Err(AnalyzeError::SiteNotFound(unread_site(site)));
    }
    let (file, m) = code.method(&entry.entry).ok_or_else(|| AnalyzeError::EntryNotFound(entry.entry.clone()))?;
    let at = format!("{file}:{}", m.line);
    let mut parts = Parts::default();
    parts.actors.push(format!("actor {} : entry {}", entry.actor, entry.entry));
    parts.code.insert(entry.entry.clone(), at.clone());
    let mut given = BTreeSet::new();
    // `_` is a name like any other in Ruby: the body can read it.
    for p in &m.params {
        parts.data.push(Datum {
            name: Some(p.name.clone()),
            site: Some(at.clone()),
            at: Some(at.clone()),
            // The entry's own name for it, which names given in the app are keyed by (Rule 2.11).
            locals: vec![(entry.entry.clone(), p.name.clone())],
            ..Datum::default()
        });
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
    let mut model = Model::new(parts);
    model.rename(names);
    model.diagnostics = code.diagnostics();
    Ok(model)
}

impl Language for Ruby {
    fn id(&self) -> &'static str {
        "ruby"
    }

    fn keeps(&self, rel: &str) -> Kept {
        let name = rel.rsplit_once('/').map_or(rel, |(_, name)| name);
        if is_ruby(name) { Kept::Source } else { Kept::No }
    }

    fn enters(&self, name: &str) -> bool {
        !name.starts_with('.') && !SKIPPED.contains(&name)
    }

    fn watches(&self, path: &Path) -> bool {
        path.file_name().and_then(|n| n.to_str()).is_some_and(is_ruby)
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
        model(&Code::read(files), entry, &settings.names)
    }

    fn analyze_each(
        &self,
        src: &Path,
        cases: &[(Entry, Names)],
        _catalog: &Catalog,
        stop: &AtomicBool,
        done: &Done<'_>,
    ) -> Result<(), AnalyzeError> {
        let code = Code::read(&Files::load(src, self)?);
        for (i, (entry, names)) in cases.iter().enumerate() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            done(i, model(&code, entry, names));
        }
        Ok(())
    }

    /// None yet: Rails routes, Rake tasks and job classes come with the walk.
    fn suggest(&self, _src: &Path, _catalog: &Catalog) -> Result<Vec<Suggestion>, AnalyzeError> {
        Ok(Vec::new())
    }

    fn check(&self, src: &Path, cases: &[(String, Entry)], _catalog: &Catalog) -> Result<Vec<Health>, AnalyzeError> {
        let code = Code::read(&Files::load(src, self)?);
        Ok(cases
            .iter()
            .map(|(id, e)| Health {
                id: id.clone(),
                entry: e.entry.clone(),
                site: e.site.clone(),
                problem: if code.method(&e.entry).is_none() {
                    Some(format!("no method {} in {}", e.entry, entry_file(e)))
                } else {
                    e.site.as_deref().map(unread_site)
                },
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

    const APP: [(&str, &str); 2] = [
        ("app/models/todo.rb", "class Todo\n  def self.add(title, done: false, &_)\n    new(title).save\n  end\n\n  def save; end\nend\n"),
        ("Rakefile", "task :default do\n  Todo.add(\"x\")\nend\n"),
    ];

    #[test]
    fn keeps_ruby_sources_and_skips_gems_and_runtime_output() {
        assert_eq!(Ruby.keeps("app/models/todo.rb"), Kept::Source);
        assert_eq!(Ruby.keeps("lib/tasks/db.rake"), Kept::Source);
        assert_eq!(Ruby.keeps("config.ru"), Kept::Source);
        assert_eq!(Ruby.keeps("Rakefile"), Kept::Source);
        assert_eq!(Ruby.keeps("Gemfile.lock"), Kept::No);
        assert_eq!(Ruby.keeps("app/javascript/index.ts"), Kept::No);
        assert!(!Ruby.enters("vendor") && !Ruby.enters("tmp") && !Ruby.enters(".bundle") && Ruby.enters("app"));
        assert!(Ruby.watches(Path::new("/p/Rakefile")) && Ruby.watches(Path::new("/p/app/a.rb")));
        assert!(!Ruby.watches(Path::new("/p/Gemfile.lock")));
    }

    #[test]
    fn the_actor_hands_the_entry_its_named_parameters() {
        let m = Ruby.analyze_files(Path::new("."), &files(&APP), &entry("app/models/todo.rb#Todo.add"), &settings()).unwrap();
        let trace = m.trace_at(Level::Function).to_string();
        assert!(trace.contains("actor User : entry app/models/todo.rb#Todo.add"), "{trace}");
        assert!(trace.contains("title") && trace.contains("done"), "{trace}");
        assert_eq!(m.diagnostics.files, 2);
    }

    #[test]
    fn instance_and_class_methods_are_told_apart() {
        let f = files(&APP);
        Ruby.analyze_files(Path::new("."), &f, &entry("app/models/todo.rb#Todo#save"), &settings()).unwrap();
        let wrong = Ruby.analyze_files(Path::new("."), &f, &entry("app/models/todo.rb#Todo#add"), &settings());
        assert!(matches!(wrong, Err(AnalyzeError::EntryNotFound(_))));
    }

    #[test]
    fn a_missing_entry_or_a_site_is_an_error_and_a_broken_file_a_diagnostic() {
        let missing = Ruby.analyze_files(Path::new("."), &files(&APP), &entry("app/models/todo.rb#Todo.nope"), &settings());
        assert!(matches!(missing, Err(AnalyzeError::EntryNotFound(_))));
        let mut sited = entry("app/models/todo.rb#Todo.add");
        sited.site = Some("Rakefile:1".into());
        assert!(matches!(Ruby.analyze_files(Path::new("."), &files(&APP), &sited, &settings()), Err(AnalyzeError::SiteNotFound(_))));
        let mut broken = APP.to_vec();
        broken.push(("lib/half.rb", "def half(\n"));
        let m = Ruby.analyze_files(Path::new("."), &files(&broken), &entry("app/models/todo.rb#Todo.add"), &settings()).unwrap();
        assert_eq!(m.diagnostics.broken.len(), 1);
        assert_eq!(m.diagnostics.broken[0].file, "lib/half.rb");
        assert_eq!(m.diagnostics.files, 3);
    }

    #[test]
    fn other_languages_files_in_a_snapshot_are_neither_read_nor_counted() {
        let mut mixed = APP.to_vec();
        mixed.extend([("web/index.ts", "export const x = {"), ("Cargo.toml", "[package]\nname = \"x\"\n")]);
        let m = Ruby.analyze_files(Path::new("."), &files(&mixed), &entry("app/models/todo.rb#Todo.add"), &settings()).unwrap();
        assert!(m.diagnostics.broken.is_empty(), "{:?}", m.diagnostics.broken);
        assert_eq!(m.diagnostics.files, 2);
    }

    #[test]
    fn an_underscore_parameter_is_still_given() {
        let f = files(&[("lib/echo.rb", "def echo(_) = _\n")]);
        let m = Ruby.analyze_files(Path::new("."), &f, &entry("lib/echo.rb#echo"), &settings()).unwrap();
        let trace = m.trace_at(Level::Function).to_string();
        assert!(trace.contains("exchange actor:User -> lib/echo.rb#echo : {_} -> ∅"), "{trace}");
    }

    #[test]
    fn a_name_given_in_the_app_renames_a_parameter() {
        let mut s = settings();
        s.names.0.insert("app/models/todo.rb#Todo.add=title".into(), "heading".into());
        let m = Ruby.analyze_files(Path::new("."), &files(&APP), &entry("app/models/todo.rb#Todo.add"), &s).unwrap();
        let trace = m.trace_at(Level::Function).to_string();
        assert!(trace.contains(": {_, done, heading} -> ∅"), "{trace}");
        assert!(trace.contains("name heading : app/models/todo.rb#Todo.add=title"), "{trace}");
        assert_eq!(m.label_of("app/models/todo.rb#Todo.add=done").as_deref(), Some("done"));
    }

    #[test]
    fn check_reports_a_method_that_is_gone() {
        let dir = std::env::temp_dir().join(format!("flowmap-ruby-check-{}", std::process::id()));
        for (rel, text) in APP {
            let path = dir.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        std::fs::create_dir_all(dir.join("vendor/bundle")).unwrap();
        std::fs::write(dir.join("vendor/bundle/gem.rb"), "def (").unwrap();
        let mut sited = entry("app/models/todo.rb#Todo.add");
        sited.site = Some("Rakefile:1".into());
        let cases = [
            ("add".to_owned(), entry("app/models/todo.rb#Todo.add")),
            ("gone".to_owned(), entry("app/models/todo.rb#Todo.old")),
            ("sited".to_owned(), sited),
        ];
        let health = Ruby.check(&dir, &cases, &Catalog::default());
        let loaded = Files::load(&dir, &Ruby);
        std::fs::remove_dir_all(&dir).unwrap();
        let health = health.unwrap();
        assert!(health[0].problem.is_none());
        assert!(health[1].problem.is_some());
        assert!(health[2].problem.as_deref().is_some_and(|p| p.contains("by site")), "{:?}", health[2]);
        let rels: Vec<String> = loaded.unwrap().into_vec().into_iter().map(|(rel, _)| rel).collect();
        assert_eq!(rels, ["Rakefile", "app/models/todo.rb"]);
    }
}
