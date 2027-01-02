//! Flowmap's Ruby frontend (design: Languages). It reads `.rb`, `.rake`, `.ru` files and `Rakefile`s with
//! prism, Ruby's own parser, and never runs anything in them: no `ruby`, no Bundler, no Rake, no gem's code.
//! Tier 1 only.
//!
//! It reads the code ([`facts`]), finds what each call reaches ([`resolve`]) and walks a use case from its
//! entry method ([`walk`], Rules 1, 2 and 4): the actor gives the entry its named parameters and gets back
//! what it returns, and what it delivers. Its built-in catalog (`catalog.toml`) names Rails', Active Record's,
//! Active Job's, Sidekiq's, HTTP clients' and Ruby's own outside calls.
//!
//! An entry names a method by file and its Ruby name: `app/models/user.rb#Admin::User#save` for an instance
//! method, `…#Admin::User.find` for a class method, `lib/tasks.rb#helper` at the top level.

mod facts;
mod links;
mod resolve;
mod suggest;
mod walk;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use flowmap_model::catalog::Catalog;
use flowmap_model::diagnostics::{Broken, Diagnostics};
use flowmap_model::health::Health;
use flowmap_model::lang::{Done, Files, Kept, Language, Session, Settings, entry_file};
use flowmap_model::model::{Datum, Exchange, Model, Names};
use flowmap_model::suggestion::Suggestion;
use flowmap_model::{AnalyzeError, Entry};

use crate::facts::{FileFacts, MethodFact};
use crate::resolve::{Callee, Index};
use crate::walk::{Action, Sources, Walk};

/// The Ruby language: `.rb`, `.rake` and `.ru` files, and `Rakefile`s.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ruby;

/// Folders never read: installed gems (`vendor/bundle`), other languages' dependencies and build output, and what
/// a Rails app writes while it runs.
const SKIPPED: [&str; 6] = ["vendor", "node_modules", "target", "tmp", "log", "coverage"];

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

/// The model of `entry` in `files`: the actor hands the entry method its named parameters, and the walk follows
/// its body from there; the actor gets back what the entry returns.
fn model(code: &Code, files: &Files, entry: &Entry, catalog: &Catalog, names: &Names) -> Result<Model, AnalyzeError> {
    if let Some(site) = &entry.site {
        return Err(AnalyzeError::SiteNotFound(unread_site(site)));
    }
    let (file, m) = code.method(&entry.entry).ok_or_else(|| AnalyzeError::EntryNotFound(entry.entry.clone()))?;
    let at = format!("{file}:{}", m.line);
    let index = Index::new(&code.facts);
    let sources =
        Sources::new(files.as_slice().iter().filter(|(rel, _)| code.facts.contains_key(rel)).map(|(r, t)| (r.as_str(), t.as_str())));
    let mut walk = Walk::new(&index, &sources, catalog);
    walk.parts.actors.push(format!("actor {} : entry {}", entry.actor, entry.entry));
    let mut params = BTreeMap::new();
    let mut given = BTreeSet::new();
    for p in &m.params {
        let d = walk.given(Datum {
            name: Some(p.name.clone()),
            site: Some(at.clone()),
            at: Some(at.clone()),
            optional: p.optional,
            // The entry's own name for it, which names given in the app are keyed by (Rule 2.11).
            locals: vec![(entry.entry.clone(), p.name.clone())],
            ..Datum::default()
        });
        params.insert(p.name.clone(), d);
        given.insert(d);
    }
    let action = in_controller(&index, m);
    // The request's `params`, which the Client gives an action (Rule 6.10).
    let request = action.then(|| {
        walk.given(Datum {
            name: Some("params".to_owned()),
            site: Some(at.clone()),
            at: Some(at.clone()),
            locals: vec![(entry.entry.clone(), "params".to_owned())],
            ..Datum::default()
        })
    });
    walk.params = request;
    // Rails runs a controller's filters around its action, and renders its view when it renders nothing itself.
    let run = action.then(|| {
        let (before, after) = m.owner.as_deref().map(|owner| index.filters(owner, &m.name)).unwrap_or_default();
        Action { before, after }
    });
    let (mut got, changes) = walk.enter(Callee::defined(file, m), params, run.as_ref());
    if let Some(d) = request.filter(|_| changes.params) {
        given.insert(d);
    }
    let mut parts = walk.parts;
    // Rails sends what a controller's action renders or redirects to, not what the action returns.
    if action {
        got.clear();
    }
    parts.code.entry(entry.entry.clone()).or_insert_with(|| at.clone());
    // A job's `perform` runs from the queue named for its class, where enqueuing the class puts it (design: System
    // view).
    if entry.actor == "Queue" && m.name == "perform" && !m.singleton {
        parts.consumes = m.owner.as_deref().map(flowmap_model::system::kebab_name);
    }
    // What the entry delivered is got back by the actor (Rule 6.3), and so is what it changed of what it was given
    // (Rule 5.4).
    got.extend(changes.delivered);
    for (d, from) in changes.updated {
        if given.contains(&d) {
            got.insert(d);
        }
        parts.updates.entry((entry.entry.clone(), d)).or_default().extend(from);
    }
    parts.exchanges.push(Exchange {
        asker: format!("actor:{}", entry.actor),
        answerer: entry.entry.clone(),
        given,
        got,
        case: 0,
        when: None,
        written: None,
        site: None,
        function: None,
        target: None,
        model: None,
        at: None,
        line: Some(at),
    });
    let mut model = Model::new(parts);
    model.rename(names);
    model.diagnostics = code.diagnostics();
    Ok(model)
}

/// Whether `m` is an instance method of a class that comes from one of Rails' controllers (`ActionController::Base`,
/// `ActionController::API`). Facts do not record visibility, so a private helper (`story_params`) counts too: an entry
/// on one gets back only what it delivered and changed.
fn in_controller(index: &Index<'_>, m: &MethodFact) -> bool {
    m.owner.as_deref().filter(|_| !m.singleton).is_some_and(|o| index.controller(o))
}

/// What `suggest` finds, each with an id of its own: a base taken twice is `-2` the second time, or the next number
/// no id has.
fn suggestions(code: &Code, files: &Files) -> Vec<Suggestion> {
    let all = suggest::offers(code, files, &Index::new(&code.facts));
    let mut ids = BTreeSet::new();
    let count = all.len();
    all.into_iter()
        .map(|o| {
            // Fewer ids are taken than there are offers, so one of these is free.
            let id = (1..=count + 1)
                .map(|n| if n == 1 { o.base.clone() } else { format!("{}-{n}", o.base) })
                .find(|id| ids.insert(id.clone()))
                .unwrap_or_else(|| o.base.clone());
            Suggestion { id, title: o.title, entry: o.entry, at: o.at, package: None }
        })
        .collect()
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
        include_str!("catalog.toml")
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
        model(&Code::read(files), files, entry, &settings.catalog, &settings.names)
    }

    fn analyze_each(
        &self,
        src: &Path,
        cases: &[(Entry, Names)],
        catalog: &Catalog,
        stop: &AtomicBool,
        done: &Done<'_>,
    ) -> Result<(), AnalyzeError> {
        let files = Files::load(src, self)?;
        let code = Code::read(&files);
        for (i, (entry, names)) in cases.iter().enumerate() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            done(i, model(&code, &files, entry, catalog, names));
        }
        Ok(())
    }

    /// Rails routes, for the Client, and jobs' `perform`, for the Queue (`suggest`).
    fn suggest(&self, src: &Path, _catalog: &Catalog) -> Result<Vec<Suggestion>, AnalyzeError> {
        let files = Files::load(src, self)?;
        Ok(suggestions(&Code::read(&files), &files))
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

    /// The function-level trace of `entry` in `list`, run by the Host.
    fn trace(list: &[(&str, &str)], e: &str) -> String {
        let mut by_host = entry(e);
        by_host.actor = "Host".into();
        Ruby.analyze_files(Path::new("."), &files(list), &by_host, &settings()).unwrap().trace_at(Level::Function).to_string()
    }

    /// The file `name` of the fixture `fixtures/ruby/<dir>`, as the fixture harness reads it: `src/<name>`, or
    /// `expected.trace`.
    macro_rules! fixture {
        ($dir:literal, src $name:literal) => {
            ($name, include_str!(concat!("../../../fixtures/ruby/", $dir, "/src/", $name)))
        };
        ($dir:literal, trace) => {
            include_str!(concat!("../../../fixtures/ruby/", $dir, "/expected.trace"))
        };
    }

    // The fixtures exchanges/basic, identity/rename and annotations/projections, in Ruby: the same traces as
    // TypeScript's. The fixture harness runs them through `flowmap-core` too.

    #[test]
    fn exchanges_basic() {
        let src = [fixture!("exchanges/basic", src "app.rb"), fixture!("exchanges/basic", src "cards.rb")];
        assert_eq!(trace(&src, "app.rb#App.on_submit"), fixture!("exchanges/basic", trace));
    }

    const RENAME: [(&str, &str); 2] = [fixture!("identity/rename", src "app.rb"), fixture!("identity/rename", src "store.rb")];

    #[test]
    fn identity_rename() {
        assert_eq!(trace(&RENAME, "app.rb#App.on_save"), fixture!("identity/rename", trace));
    }

    #[test]
    fn a_bare_keyword_argument_is_the_hash_it_makes() {
        let mut bare = RENAME;
        bare[0].1 =
            "module App\n  def self.on_save(draft)\n    confirmation = Store.save(draft, tag: \"note\")\n    confirmation\n  end\nend\n";
        assert_eq!(trace(&bare, "app.rb#App.on_save"), fixture!("identity/rename", trace));
    }

    #[test]
    fn annotations_projections() {
        let src = [fixture!("annotations/projections", src "order.rb"), fixture!("annotations/projections", src "sum.rb")];
        assert_eq!(trace(&src, "order.rb#Order.summarize"), fixture!("annotations/projections", trace));
    }

    // Two apps in one folder can each have `GET /`: the second is `get-2`, and a `get-2` route then the next free.
    #[test]
    fn suggestions_have_ids_of_their_own() {
        let home = "class HomeController\n  def index; end\nend\n";
        let fs = files(&[
            ("a/config/routes.rb", "root \"home#index\"\nget \"/2\", to: \"home#index\"\n"),
            ("a/app/controllers/home_controller.rb", home),
            ("b/config/routes.rb", "root \"start#index\"\nget \"/2\", to: \"start#two\"\n"),
            ("b/app/controllers/start_controller.rb", "class StartController\n  def index; end\n  def two; end\nend\n"),
        ]);
        let s = suggestions(&Code::read(&fs), &fs);
        let got: Vec<(&str, &str)> = s.iter().map(|s| (s.id.as_str(), s.entry.entry.as_str())).collect();
        assert_eq!(
            got,
            [
                ("get", "a/app/controllers/home_controller.rb#HomeController#index"),
                ("get-2", "b/app/controllers/start_controller.rb#StartController#index"),
                ("get-2-2", "b/app/controllers/start_controller.rb#StartController#two"),
            ]
        );
    }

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
        assert!(trace.contains("exchange actor:User -> lib/echo.rb#echo : {_} -> {_}"), "{trace}");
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

    const OBJECTS: [(&str, &str); 4] = [
        (
            "app.rb",
            "class App\n  def self.run(input, other)\n    cart = Cart.new(input)\n    total = cart.total\n    \
             other.total\n    each_line { |l| l }\n    Shared.go(total)\n  end\n\n  def self.each_line\n    \
             yield 1\n  end\nend\n",
        ),
        (
            "cart.rb",
            "class Cart\n  def initialize(items)\n    @items = items\n  end\n\n  def total\n    sum = @items.sum\n    sum\n  end\nend\n",
        ),
        ("a.rb", "class Shared\n  def self.go(x) = x\nend\n"),
        ("b.rb", "class Shared\n  def self.go(x) = x\nend\n"),
    ];

    #[test]
    fn objects_are_made_by_new_and_their_methods_run() {
        let t = trace(&OBJECTS, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> cart.rb#Cart#initialize : {cart, input} -> ∅"), "{t}");
        assert!(t.contains("annotate cart.rb#Cart#total : creates {sum} from {items}"), "{t}");
        assert!(t.contains("exchange app.rb#App.run -> cart.rb#Cart#total : {cart} -> {sum}"), "{t}");
        assert!(t.contains("gap app.rb#App.run : dynamic-dispatch other.total"), "{t}");
        assert!(!t.contains("gap app.rb#App.each_line"), "{t}");
        assert!(t.contains("gap app.rb#App.run : unresolved-call Shared.go is defined in 2 files"), "{t}");
    }

    // Methods are looked up through superclasses and mixins; `self`, and its instance variables, are the object's.

    #[test]
    fn an_inherited_method_runs_on_the_subclass_object_and_its_fields_are_the_subclass_s() {
        let src = [(
            "app.rb",
            "class Base\n  def initialize(items)\n    @items = items\n  end\n\n  def top\n    @items.first\n  end\nend\n\nclass Cart < Base\n  def total\n    top\n  end\nend\n\nclass App\n  def self.run(items)\n    cart = Cart.new(items)\n    cart.total\n  end\nend\n",
        )];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> app.rb#Base#initialize : {cart, items} -> ∅"), "{t}");
        assert!(t.contains("exchange app.rb#Base#initialize -> store:app.rb#Cart#@items : {items} -> ∅"), "{t}");
        assert!(t.contains("exchange app.rb#Cart#total -> app.rb#Base#top : {cart} -> "), "{t}");
        assert!(t.contains("exchange app.rb#Base#top -> store:app.rb#Cart#@items : ∅ -> {items#2}"), "{t}");
        assert!(!t.contains("store:app.rb#Base#@items"), "{t}");
    }

    #[test]
    fn a_call_on_self_reaches_the_subclass_s_method_first() {
        let src = [(
            "app.rb",
            "class Base\n  def run(x)\n    step(x)\n  end\n\n  def step(x)\n    x\n  end\nend\n\nclass Cart < Base\n  def step(x)\n    @last = x\n  end\nend\n\nclass App\n  def self.go(x)\n    Cart.new.run(x)\n  end\nend\n",
        )];
        let t = trace(&src, "app.rb#App.go");
        assert!(t.contains("exchange app.rb#Base#run -> app.rb#Cart#step : {"), "{t}");
        assert!(!t.contains("-> app.rb#Base#step"), "{t}");
    }

    #[test]
    fn modules_mixed_in_answer_in_ruby_s_order() {
        let mixin = |how: &str| {
            format!(
                "module Loud\n  def say(x)\n    @loud = x\n  end\n\n  def shout(x)\n    @loud = x\n  end\nend\n\nclass Cart\n  {how} Loud\n\n  def say(x)\n    @quiet = x\n  end\nend\n\nclass App\n  def self.go(x)\n    cart = Cart.new\n    cart.say(x)\n    cart.shout(x)\n  end\nend\n"
            )
        };
        let included = trace(&[("app.rb", mixin("include").as_str())], "app.rb#App.go");
        assert!(included.contains("exchange app.rb#App.go -> app.rb#Cart#say : {"), "{included}");
        assert!(included.contains("exchange app.rb#App.go -> app.rb#Loud#shout : {"), "{included}");
        assert!(included.contains("exchange app.rb#Loud#shout -> store:app.rb#Cart#@loud : {x} -> ∅"), "{included}");
        let prepended = trace(&[("app.rb", mixin("prepend").as_str())], "app.rb#App.go");
        assert!(prepended.contains("exchange app.rb#App.go -> app.rb#Loud#say : {"), "{prepended}");
        assert!(!prepended.contains("app.rb#Cart#say"), "{prepended}");
    }

    #[test]
    fn a_module_extended_or_a_superclass_s_own_methods_answer_the_class() {
        let src = [(
            "app.rb",
            "module Finder\n  def find(id)\n    @all.fetch(id)\n  end\nend\n\nclass Base\n  def self.build(x)\n    new(x)\n  end\n\n  def initialize(x)\n    @x = x\n  end\n\n  def x\n    @x\n  end\nend\n\nclass User < Base\n  extend Finder\nend\n\nclass App\n  def self.go(id)\n    [User.find(id), User.build(id).x]\n  end\nend\n",
        )];
        let t = trace(&src, "app.rb#App.go");
        assert!(t.contains("exchange app.rb#App.go -> app.rb#Finder#find : {id} -> "), "{t}");
        assert!(t.contains("exchange app.rb#Finder#find -> store:app.rb#User.@all : ∅ -> "), "{t}");
        assert!(t.contains("exchange app.rb#App.go -> app.rb#Base.build : {id} -> "), "{t}");
        assert!(t.contains("exchange app.rb#Base#initialize -> store:app.rb#User#@x : {id} -> ∅"), "{t}");
    }

    #[test]
    fn an_inherited_attr_and_a_field_s_class_written_in_a_superclass_answer_the_subclass() {
        let src = [(
            "app.rb",
            "class Repo\n  def save(x)\n    @rows = x\n  end\nend\n\nclass Base\n  attr_reader :items\n\n  def initialize(items)\n    @items = items\n    @repo = Repo.new\n  end\nend\n\nclass Cart < Base\n  def keep\n    @repo.save(items)\n  end\nend\n\nclass App\n  def self.go(items)\n    Cart.new(items).keep\n  end\nend\n",
        )];
        let t = trace(&src, "app.rb#App.go");
        assert!(t.contains("exchange app.rb#Cart#keep -> store:app.rb#Cart#@items : ∅ -> {items#2}"), "{t}");
        assert!(t.contains("exchange app.rb#Cart#keep -> app.rb#Repo#save : {"), "{t}");
    }

    #[test]
    fn mixins_and_superclasses_are_constants_looked_up_lexically() {
        let src = [(
            "app.rb",
            "module Shop\n  module Count\n    def count(x)\n      @n = x\n    end\n  end\n\n  class Base\n    def base(x)\n      @b = x\n    end\n  end\n\n  class Cart < Base\n    include Count\n  end\nend\n\nclass App\n  def self.go(x)\n    cart = Shop::Cart.new\n    cart.count(x)\n    cart.base(x)\n  end\nend\n",
        )];
        let t = trace(&src, "app.rb#App.go");
        assert!(t.contains("exchange app.rb#App.go -> app.rb#Shop::Count#count : {"), "{t}");
        assert!(t.contains("exchange app.rb#App.go -> app.rb#Shop::Base#base : {"), "{t}");
    }

    #[test]
    fn super_runs_the_next_method_up_with_the_same_or_the_written_arguments() {
        let cases = [
            ("save(doc)", "super", "save(doc)", "{Cart.new(), doc}"),
            ("save(doc, tag = nil)", "super(doc)", "save(doc, tag)", "{Cart.new(), doc}"),
            ("save(doc, tag = nil)", "super(tag)", "save(doc, tag)", "{Cart.new(), tag}"),
        ];
        for (def, call, used, given) in cases {
            let src = format!(
                "class Base\n  def save(doc)\n    @docs = doc\n  end\nend\n\nclass Cart < Base\n  def {def}\n    {call}\n  end\nend\n\nclass App\n  def self.go(doc, tag)\n    Cart.new.{used}\n  end\nend\n"
            );
            let t = trace(&[("app.rb", src.as_str())], "app.rb#App.go");
            assert!(t.contains(&format!("exchange app.rb#Cart#save -> app.rb#Base#save : {given} -> ")), "{call}\n{t}");
            assert!(t.contains("exchange app.rb#Base#save -> store:app.rb#Cart#@docs : "), "{call}\n{t}");
        }
    }

    #[test]
    fn super_runs_from_a_mixin_and_from_a_class_s_own_method_and_hands_on_keywords() {
        let cases: [(&str, &[&str]); 4] = [
            // A bare `super` hands keyword parameters on by name.
            (
                "class Base\n  def save(doc, tag:)\n    @docs = [doc, tag]\n  end\nend\n\nclass Cart < Base\n  def save(doc, tag:)\n    super\n  end\nend\n\nclass App\n  def self.go(doc, tag)\n    Cart.new.save(doc, tag: tag)\n  end\nend\n",
                &[
                    "exchange app.rb#Cart#save -> app.rb#Base#save : {Cart.new(), doc, tag} -> ",
                    "annotate app.rb#Base#save : creates {docs} from {doc, tag}",
                ],
            ),
            // From an included module up to the superclass.
            (
                "module Loud\n  def say(x)\n    super(x)\n  end\nend\n\nclass Base\n  def say(x)\n    @said = x\n  end\nend\n\nclass Cart < Base\n  include Loud\nend\n\nclass App\n  def self.go(x)\n    Cart.new.say(x)\n  end\nend\n",
                &["exchange app.rb#Loud#say -> app.rb#Base#say : {Cart.new(), x} -> "],
            ),
            // From a prepended module down to the class.
            (
                "module Log\n  def save(x)\n    @log = x\n    super\n  end\nend\n\nclass Cart\n  prepend Log\n\n  def save(x)\n    @saved = x\n  end\nend\n\nclass App\n  def self.go(x)\n    Cart.new.save(x)\n  end\nend\n",
                &["exchange app.rb#Log#save -> app.rb#Cart#save : {Cart.new(), x} -> "],
            ),
            // A class's own method up to its superclass's own, on the subclass.
            (
                "class Base\n  def self.build(x)\n    @made = x\n  end\nend\n\nclass Cart < Base\n  def self.build(x)\n    super\n  end\nend\n\nclass App\n  def self.go(x)\n    Cart.build(x)\n  end\nend\n",
                &["exchange app.rb#Base.build -> store:app.rb#Cart.@made : {x} -> ∅"],
            ),
        ];
        for (src, lines) in cases {
            let t = trace(&[("app.rb", src)], "app.rb#App.go");
            for line in lines {
                assert!(t.contains(line), "{line}\n{t}");
            }
        }
    }

    #[test]
    fn super_hands_on_the_method_s_block() {
        for call in ["super", "super()", "super(&block)"] {
            let params = if call.contains('&') { "(&block)" } else { "" };
            let src = format!(
                "class Base\n  def each_item\n    yield @items\n  end\nend\n\nclass Cart < Base\n  def each_item{params}\n    {call}\n  end\nend\n\nclass App\n  def self.go\n    Cart.new.each_item {{ |i| @seen = i }}\n    nil\n  end\nend\n"
            );
            let t = trace(&[("app.rb", src.as_str())], "app.rb#App.go");
            assert!(t.contains("exchange app.rb#App.go -> store:app.rb#App.@seen : {items} -> ∅"), "{call}\n{t}");
            assert!(!t.contains("unresolved-call yield"), "{call}\n{t}");
        }
    }

    #[test]
    fn extend_self_and_include_in_class_self_give_a_class_its_own_methods() {
        let src = [(
            "app.rb",
            "module Util\n  extend self\n\n  def clean(x)\n    @last = x\n  end\nend\n\nmodule Find\n  def find(x)\n    @found = x\n  end\nend\n\nclass User\n  class << self\n    include Find\n  end\nend\n\nclass App\n  def self.go(x)\n    [Util.clean(x), User.find(x)]\n  end\nend\n",
        )];
        let t = trace(&src, "app.rb#App.go");
        assert!(t.contains("exchange app.rb#App.go -> app.rb#Util#clean : {x} -> "), "{t}");
        assert!(t.contains("exchange app.rb#App.go -> app.rb#Find#find : {x} -> "), "{t}");
        assert!(t.contains("exchange app.rb#Find#find -> store:app.rb#User.@found : {x} -> ∅"), "{t}");
    }

    #[test]
    fn super_into_a_class_the_code_does_not_define_is_a_gap() {
        let src = [(
            "app.rb",
            "class User < ActiveRecord::Base\n  def save(doc)\n    @doc = doc\n    super\n  end\nend\n\nclass App\n  def self.go(doc)\n    User.new.save(doc)\n  end\nend\n",
        )];
        let t = trace(&src, "app.rb#App.go");
        assert!(t.contains("gap app.rb#User#save : unresolved-call super User#save reaches no method of the code"), "{t}");
    }

    // Blocks given to the code's methods run where the method yields, in the frame that writes them.

    const YIELDS: [(&str, &str); 2] = [
        (
            "cart.rb",
            "class Cart\n  def initialize(items)\n    @items = items\n  end\n\n  def each_item\n    @items.each { |i| yield i }\n    nil\n  end\nend\n",
        ),
        (
            "app.rb",
            "class App\n  def self.run(items)\n    cart = Cart.new(items)\n    cart.each_item { |item| @seen = item }\n    nil\n  end\nend\n",
        ),
    ];

    #[test]
    fn a_block_given_to_the_codes_method_runs_where_it_yields_in_the_box_that_writes_it() {
        let t = trace(&YIELDS, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> cart.rb#Cart#each_item : {cart} -> {i}"), "{t}");
        assert!(t.contains("exchange app.rb#App.run -> store:app.rb#App.@seen : {i} -> ∅"), "{t}");
        assert!(t.contains("part i of items#2"), "{t}");
        assert!(!t.contains("unresolved-call yield"), "{t}");
    }

    #[test]
    fn what_a_block_hands_back_is_what_the_method_got_from_yield() {
        let src = [
            ("pick.rb", "class Pick\n  def self.one(x)\n    chosen = yield(x)\n    chosen\n  end\nend\n"),
            ("app.rb", "class App\n  def self.run(input)\n    best = Pick.one(input) { |v| v.strip }\n    best\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> pick.rb#Pick.one : {chosen, input} -> {chosen}"), "{t}");
        assert!(t.contains("annotate app.rb#App.run : creates {chosen} from {input}"), "{t}");
    }

    #[test]
    fn what_a_block_hands_back_is_not_given_to_a_method_that_drops_it() {
        let src = [(
            "app.rb",
            "class Cart\n  def initialize(items)\n    @items = items\n  end\n\n  def each_item\n    @items.each { |i| yield i }\n    nil\n  end\nend\n\nclass App\n  def self.run(items)\n    cart = Cart.new(items)\n    cart.each_item { |i| @total = i.price }\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> app.rb#Cart#each_item : {cart} -> {i}"), "{t}");
    }

    #[test]
    fn what_the_block_makes_from_its_own_value_is_not_the_methods_use_of_it() {
        let src = [(
            "app.rb",
            "class Pick\n  def self.twice(x)\n    @seen = x\n    yield x\n    yield x\n    nil\n  end\nend\n\nclass App\n  def self.run(item, input)\n    Pick.twice(item) { |v| @n = input.strip; input }\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> app.rb#Pick.twice : {item} -> ∅"), "{t}");
    }

    #[test]
    fn what_the_blocks_callees_do_with_its_value_is_not_the_methods_use_of_it() {
        for block in ["{ |v| Fmt.show(input); input }", "{ |v| Fmt.made(input) }"] {
            let src = format!(
                "class Fmt\n  def self.show(s)\n    @last = s\n  end\n\n  def self.made(s)\n    t = s.strip\n    @last = t\n    t\n  end\nend\n\nclass Pick\n  def self.twice(x)\n    @seen = x\n    yield x\n    yield x\n    nil\n  end\nend\n\nclass App\n  def self.run(item, input)\n    Pick.twice(item) {block}\n    nil\n  end\nend\n"
            );
            let t = trace(&[("app.rb", src.as_str())], "app.rb#App.run");
            assert!(t.contains("exchange app.rb#App.run -> app.rb#Pick.twice : {item} -> ∅"), "{block}\n{t}");
        }
    }

    #[test]
    fn a_block_parameter_called_or_handed_on_runs_the_block() {
        for body in ["blk.call(x)", "blk.(x)", "blk[x]", "yield(x)", "@list.each(&blk)", "Pick.two(x, &blk)", "Pick.two(x, &)"] {
            let params = if body.ends_with("&)") { "x, &" } else { "x, &blk" };
            let src = format!(
                "class Pick\n  def self.one({params})\n    @list = [x]\n    {body}\n    nil\n  end\n\n  def self.two(y)\n    yield y\n  end\nend\n\nclass App\n  def self.run(input)\n    Pick.one(input) {{ |v| @seen = v }}\n    nil\n  end\nend\n"
            );
            let t = trace(&[("app.rb", src.as_str())], "app.rb#App.run");
            assert!(t.contains("exchange app.rb#App.run -> store:app.rb#App.@seen : {"), "{body}\n{t}");
            assert!(!t.contains("unresolved-call yield"), "{body}\n{t}");
        }
    }

    #[test]
    fn a_method_given_no_block_yields_nothing_and_an_entrys_block_is_not_seen() {
        let src = [(
            "app.rb",
            "class App\n  def self.run(x)\n    each_one(x)\n    yield x\n    nil\n  end\n\n  def self.each_one(y)\n    yield y\n  end\nend\n",
        )];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("gap app.rb#App.run : unresolved-call yield to the block it is given"), "{t}");
        assert!(!t.contains("gap app.rb#App.each_one"), "{t}");
    }

    #[test]
    fn a_block_handed_as_something_else_is_not_seen() {
        let src = [(
            "app.rb",
            "class App\n  def self.run(x)\n    each_one(x, &:save)\n    nil\n  end\n\n  def self.each_one(y)\n    yield y\n  end\nend\n",
        )];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("gap app.rb#App.each_one : unresolved-call yield to the block it is given"), "{t}");
    }

    #[test]
    fn a_block_given_to_new_runs_where_initialize_yields() {
        let src = [
            ("cart.rb", "class Cart\n  def initialize(items)\n    @items = items\n    yield self\n  end\nend\n"),
            ("app.rb", "class App\n  def self.run(items)\n    Cart.new(items) { |c| @last = c }\n    nil\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> store:app.rb#App.@last : {"), "{t}");
    }

    #[test]
    fn a_block_given_to_a_method_not_entered_still_runs() {
        let src = [(
            "app.rb",
            "class App\n  def self.run(x)\n    again(x)\n    nil\n  end\n\n  def self.again(y)\n    again(y) { |v| @seen = y }\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.again -> store:app.rb#App.@seen : {x} -> ∅"), "{t}");
    }

    // The fixture stores/class-fields, in Ruby: instance variables are the class's fields (Rule 3).
    #[test]
    fn stores_class_fields() {
        let src = [fixture!("stores/class-fields", src "editor.rb"), fixture!("stores/class-fields", src "pack.rb")];
        assert_eq!(trace(&src, "editor.rb#Editor#label"), fixture!("stores/class-fields", trace));
    }

    const COUNTER: [(&str, &str); 2] = [
        ("app.rb", "class App\n  def self.run(input, step)\n    cart = Cart.new(input)\n    cart.bump(step)\n    cart.total\n  end\nend\n"),
        (
            "cart.rb",
            "class Cart\n  def initialize(items)\n    @items = items\n    @unused = items\n    @@made ||= 0\n  end\n\n  \
             def bump(step)\n    @count += step\n  end\n\n  def total\n    sum = @items.sum\n    sum\n  end\nend\n",
        ),
    ];

    #[test]
    fn what_one_method_writes_another_reads() {
        let t = trace(&COUNTER, "app.rb#App.run");
        assert!(t.contains("exchange cart.rb#Cart#initialize -> store:cart.rb#Cart#@items : {input} -> ∅"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#total -> store:cart.rb#Cart#@items : ∅ -> {items}"), "{t}");
        assert!(t.contains("annotate store:cart.rb#Cart#@items : updates {items} from {input}"), "{t}");
        assert!(t.contains("annotate cart.rb#Cart#total : creates {sum} from {items}"), "{t}");
        assert!(t.contains("exchange app.rb#App.run -> cart.rb#Cart#initialize : {cart, input} -> ∅"), "{t}");
        // A write outside `initialize` changes state the use case had.
        assert!(t.contains("exchange cart.rb#Cart#bump -> store:cart.rb#Cart#@count : {step} -> ∅"), "{t}");
        assert!(t.contains("annotate store:cart.rb#Cart#@count : updates {count} from {step}"), "{t}");
        // `initialize` sets up the object: a field nothing reads is not part of the use case (Rule 3.8).
        assert!(!t.contains("@unused"), "{t}");
        // A class variable is the class's, shared by every object: writing it is not setting one object up.
        assert!(t.contains("exchange cart.rb#Cart#initialize -> store:cart.rb#Cart.@@made : {0} -> ∅"), "{t}");
    }

    #[test]
    fn a_class_method_s_instance_variables_are_the_class_s() {
        let src = [("config.rb", "class Config\n  def self.load(path)\n    @path = path\n  end\n\n  def self.path = @path\nend\n")];
        let t = trace(&src, "config.rb#Config.load");
        assert!(t.contains("exchange config.rb#Config.load -> store:config.rb#Config.@path : {path} -> ∅"), "{t}");
    }

    #[test]
    fn a_field_s_object_runs_its_class_s_methods() {
        let src = [
            ("app.rb", "class App\n  def run(x)\n    @repo = Repo.new\n    @repo.save(x)\n  end\nend\n"),
            ("repo.rb", "class Repo\n  def save(x)\n    puts(x)\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App#run");
        assert!(t.contains("exchange app.rb#App#run -> repo.rb#Repo#save : {repo, x} -> {puts()}"), "{t}");
        assert!(!t.contains("dynamic-dispatch"), "{t}");
    }

    #[test]
    fn what_initialize_makes_a_field_runs_in_later_methods() {
        let src = [
            (
                "app.rb",
                "class App\n  def self.start(x)\n    App.new.run(x)\n  end\n\n  def initialize\n    @repo = Repo.new\n  end\n\n  \
                 def run(x)\n    @repo.save(x)\n  end\nend\n",
            ),
            ("repo.rb", "class Repo\n  def save(x)\n    puts(x)\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.start");
        assert!(t.contains("exchange app.rb#App#run -> repo.rb#Repo#save : {repo, x} -> {puts()}"), "{t}");
        assert!(!t.contains("dynamic-dispatch"), "{t}");
    }

    #[test]
    fn a_field_s_class_is_known_without_running_initialize() {
        let src = [
            (
                "service.rb",
                "class Service\n  def initialize\n    @client = Client.new\n  end\n\n  def call(x)\n    cache.put(@client.post(x))\n  end\n\n  def cache\n    @cache ||= Cache.new\n  end\nend\n",
            ),
            ("client.rb", "class Client\n  def post(x)\n    puts(x)\n  end\nend\n"),
            ("cache.rb", "class Cache\n  def put(x)\n    puts(x)\n  end\nend\n"),
        ];
        let t = trace(&src, "service.rb#Service#call");
        assert!(t.contains("exchange service.rb#Service#call -> client.rb#Client#post : {client, x} -> "), "{t}");
        assert!(t.contains("exchange service.rb#Service#call -> cache.rb#Cache#put : "), "{t}");
        assert!(!t.contains("dynamic-dispatch"), "{t}");
    }

    #[test]
    fn a_field_made_of_two_classes_is_neither_whatever_ran_first() {
        let src = [
            (
                "app.rb",
                "class App\n  def run(x)\n    @sink = Disk.new\n    @sink.put(x)\n  end\n\n  def reset\n    @sink = Net.new\n  end\nend\n",
            ),
            ("disk.rb", "class Disk\n  def put(x)\n    puts(x)\n  end\nend\n"),
            ("net.rb", "class Net\n  def put(x)\n    puts(x)\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App#run");
        assert!(t.contains("gap app.rb#App#run : dynamic-dispatch @sink.put"), "{t}");
        assert!(!t.contains("disk.rb#Disk#put"), "{t}");
    }

    #[test]
    fn a_field_sometimes_made_outside_the_code_is_no_one_class() {
        let src = [
            (
                "app.rb",
                "class App\n  def initialize(fast)\n    if fast\n      @store = Redis.new\n    else\n      @store = Memory.new\n    end\n  \
                 end\n\n  def get(k)\n    @store.get(k)\n  end\nend\n",
            ),
            ("memory.rb", "class Memory\n  def get(k)\n    puts(k)\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App#get");
        assert!(t.contains("gap app.rb#App#get : dynamic-dispatch @store.get"), "{t}");
        assert!(!t.contains("memory.rb#Memory#get"), "{t}");
    }

    #[test]
    fn an_attr_reader_reads_the_field_from_its_store() {
        let src = [
            ("cart.rb", "class Cart\n  attr_reader :items\n\n  def initialize(items)\n    @items = items\n  end\nend\n"),
            ("app.rb", "class App\n  def self.run(input)\n    cart = Cart.new(input)\n    cart.items\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> store:cart.rb#Cart#@items : ∅ -> {items}"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#initialize -> store:cart.rb#Cart#@items : {input} -> ∅"), "{t}");
        assert!(t.contains("annotate app.rb#App.run : reads {items}"), "{t}");
        assert!(t.contains("annotate store:cart.rb#Cart#@items : updates {items} from {input}"), "{t}");
        assert!(!t.contains("dynamic-dispatch"), "{t}");
    }

    #[test]
    fn an_attr_writer_writes_the_field_and_an_accessor_does_both() {
        let src = [
            ("cart.rb", "class Cart\n  attr_writer :note\n  attr_accessor :total\n\n  def note_text = @note\nend\n"),
            (
                "app.rb",
                "class App\n  def self.run(sum, text)\n    cart = Cart.new\n    cart.note = text\n    cart.total = sum\n    \
                 [cart.total, cart.note_text]\n  end\nend\n",
            ),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> store:cart.rb#Cart#@total : {sum} -> ∅"), "{t}");
        assert!(t.contains("exchange app.rb#App.run -> store:cart.rb#Cart#@total : ∅ -> {total}"), "{t}");
        assert!(t.contains("annotate store:cart.rb#Cart#@total : updates {total} from {sum}"), "{t}");
        assert!(t.contains("exchange app.rb#App.run -> store:cart.rb#Cart#@note : {text} -> ∅"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#note_text -> store:cart.rb#Cart#@note : ∅ -> {note}"), "{t}");
    }

    #[test]
    fn a_class_s_own_method_reads_its_attr_without_a_receiver() {
        let src = [(
            "cart.rb",
            "class Cart\n  attr_reader :items\n\n  def initialize(items)\n    @items = items\n  end\n\n  def total\n    \
             items.sum\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart#total");
        assert!(t.contains("exchange cart.rb#Cart#total -> store:cart.rb#Cart#@items : ∅ -> {items}"), "{t}");
        assert!(!t.contains("dynamic-dispatch"), "{t}");
    }

    #[test]
    fn an_attr_written_on_self_in_initialize_is_initialization() {
        let src = [
            (
                "cart.rb",
                "class Cart\n  attr_accessor :items, :unused\n\n  def initialize(items)\n    self.items = items\n    \
                 self.unused = items\n  end\nend\n",
            ),
            ("app.rb", "class App\n  def self.run(input)\n    Cart.new(input).items\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange cart.rb#Cart#initialize -> store:cart.rb#Cart#@items : {input} -> ∅"), "{t}");
        assert!(!t.contains("@unused"), "{t}");
    }

    #[test]
    fn a_class_level_attr_is_the_class_s_own_field() {
        let src = [
            ("config.rb", "class Config\n  class << self\n    attr_accessor :path\n  end\nend\n"),
            ("app.rb", "class App\n  def self.run(dir)\n    Config.path = dir\n    Config.path\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> store:config.rb#Config.@path : {dir} -> ∅"), "{t}");
        assert!(t.contains("exchange app.rb#App.run -> store:config.rb#Config.@path : ∅ -> {path}"), "{t}");
    }

    #[test]
    fn a_method_defined_with_the_attr_s_name_is_the_method() {
        let src = [
            ("cart.rb", "class Cart\n  attr_reader :items\n\n  def items\n    @items.dup\n  end\nend\n"),
            ("app.rb", "class App\n  def self.run(cart)\n    Cart.new.items\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> cart.rb#Cart#items : "), "{t}");
        assert!(!t.contains("exchange app.rb#App.run -> store:"), "{t}");
    }

    #[test]
    fn a_compound_write_through_an_attr_reads_then_writes_the_field() {
        let src = [
            ("cart.rb", "class Cart\n  attr_accessor :total, :items, :note\n\n  def touch(text)\n    self.note &&= text\n  end\nend\n"),
            (
                "app.rb",
                "class App\n  def self.run(step, text)\n    cart = Cart.new\n    cart.total += step\n    cart.items ||= step\n    \
                 cart.touch(text)\n    [cart.total, cart.items, cart.note]\n  end\nend\n",
            ),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> store:cart.rb#Cart#@total : {step} -> ∅"), "{t}");
        assert!(t.contains("annotate store:cart.rb#Cart#@total : updates {total} from {step}"), "{t}");
        assert!(t.contains("exchange app.rb#App.run -> store:cart.rb#Cart#@items : {step} -> ∅"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#touch -> store:cart.rb#Cart#@note : {text} -> ∅"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#touch -> store:cart.rb#Cart#@note : ∅ -> {note}"), "{t}");
    }

    #[test]
    fn a_compound_write_without_an_attr_calls_the_methods_or_is_a_gap() {
        let src = [
            (
                "cart.rb",
                "class Cart\n  attr_accessor :total\n\n  def count = @count\n\n  def count=(value)\n    @count = value\n  end\nend\n",
            ),
            (
                "app.rb",
                "class App\n  def self.run(cart, step)\n    cart.total += step\n    c = Cart.new\n    c.count += step\n    [cart, c]\n  \
                 end\nend\n",
            ),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("gap app.rb#App.run : dynamic-dispatch cart.total="), "{t}");
        assert!(t.contains("exchange app.rb#App.run -> cart.rb#Cart#count= : "), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#count= -> store:cart.rb#Cart#@count : "), "{t}");
        let updates = t.lines().find(|l| l.starts_with("annotate store:cart.rb#Cart#@count : updates")).unwrap_or_default();
        assert!(updates.contains("step"), "{t}");
    }

    #[test]
    fn a_compound_write_through_a_writer_defined_twice_is_a_gap() {
        let src = [
            ("a.rb", "class Cart\n  def count = @count\n\n  def count=(value)\n    @count = value\n  end\nend\n"),
            ("b.rb", "class Cart\n  def count=(value)\n    @other = value\n  end\nend\n"),
            ("app.rb", "class App\n  def self.run(step)\n    c = Cart.new\n    c.count += step\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("gap app.rb#App.run : unresolved-call Cart#count= is defined in 2 files"), "{t}");
    }

    #[test]
    fn a_compound_write_through_an_attr_reader_and_a_def_writer_reads_the_field() {
        let src = [
            ("cart.rb", "class Cart\n  attr_reader :count\n\n  def count=(value)\n    @count = value\n  end\nend\n"),
            ("app.rb", "class App\n  def self.run(step)\n    c = Cart.new\n    c.count += step\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> store:cart.rb#Cart#@count : ∅ -> {count}"), "{t}");
        let given = t.lines().find(|l| l.starts_with("exchange app.rb#App.run -> cart.rb#Cart#count= : ")).unwrap_or_default();
        assert!(given.contains("count") && given.contains("step"), "{t}");
    }

    #[test]
    fn a_compound_write_through_a_def_reader_and_an_attr_writer_writes_the_field() {
        let src = [
            ("cart.rb", "class Cart\n  attr_writer :count\n\n  def count = @count\nend\n"),
            ("app.rb", "class App\n  def self.run(step)\n    c = Cart.new\n    c.count += step\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> cart.rb#Cart#count : "), "{t}");
        assert!(t.contains("exchange app.rb#App.run -> store:cart.rb#Cart#@count : {step} -> ∅"), "{t}");
        assert!(t.contains("annotate store:cart.rb#Cart#@count : updates {count} from {step}"), "{t}");
    }

    #[test]
    fn a_mutating_call_through_an_attr_reader_writes_its_field() {
        let src = [
            (
                "cart.rb",
                "class Cart\n  attr_reader :items, :tags\n\n  def add(item, tag)\n    items << item\n    self.tags.push(tag)\n  end\nend\n",
            ),
            (
                "app.rb",
                "class App\n  def self.run(item, note)\n    cart = Cart.new\n    cart.items << note\n    cart.add(item, note)\n  end\nend\n",
            ),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("exchange app.rb#App.run -> store:cart.rb#Cart#@items : {note} -> ∅"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@items : {item} -> ∅"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@tags : {note} -> ∅"), "{t}");
        assert!(!t.contains("∅ -> {items}"), "{t}");
        assert!(!t.contains("∅ -> {tags}"), "{t}");
    }

    #[test]
    fn a_mutating_call_through_an_attr_of_an_object_a_field_holds_writes_its_field() {
        let src = [
            ("cart.rb", "class Cart\n  attr_reader :items\nend\n"),
            (
                "shop.rb",
                "class Shop\n  def initialize\n    @cart = Cart.new\n  end\n\n  def add(item)\n    @cart.items << item\n  end\nend\n",
            ),
        ];
        let t = trace(&src, "shop.rb#Shop#add");
        assert!(t.contains("exchange shop.rb#Shop#add -> store:cart.rb#Cart#@items : {item} -> ∅"), "{t}");
        assert!(t.contains("annotate store:cart.rb#Cart#@items : updates {items} from {item}"), "{t}");
    }

    #[test]
    fn a_mutating_call_through_a_class_s_own_attr_writes_its_own_field() {
        let src = [
            ("registry.rb", "class Registry\n  class << self\n    attr_reader :names\n  end\nend\n"),
            ("app.rb", "class App\n  def self.run(name)\n    Registry.names << name\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("annotate store:registry.rb#Registry.@names : updates {names} from {name}"), "{t}");
    }

    #[test]
    fn a_mutating_call_through_an_attr_in_initialize_is_initialization() {
        let src = [(
            "cart.rb",
            "class Cart\n  attr_reader :items, :tags\n\n  def initialize(first)\n    items << first\n    tags << first\n  end\n\n  \
             def self.make(first)\n    Cart.new(first).items\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart.make");
        assert!(t.contains("exchange cart.rb#Cart#initialize -> store:cart.rb#Cart#@items : {first} -> ∅"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart.make -> store:cart.rb#Cart#@items : ∅ -> {items}"), "{t}");
        // A field only initialize sets up, and nothing reads, is not drawn (Rule 3.8).
        assert!(!t.contains("@tags"), "{t}");
    }

    #[test]
    fn a_mutating_call_through_an_attr_of_a_local_holding_self_in_initialize_is_initialization() {
        let src = [(
            "cart.rb",
            "class Cart\n  attr_reader :items, :tags\n\n  def initialize(first)\n    me = self\n    me.items << first\n    \
             me.tags << first\n  end\n\n  def self.make(first)\n    Cart.new(first).items\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart.make");
        assert!(t.contains("exchange cart.rb#Cart#initialize -> store:cart.rb#Cart#@items : {first} -> ∅"), "{t}");
        assert!(!t.contains("@tags"), "{t}");
    }

    #[test]
    fn an_index_write_through_an_attr_of_a_local_holding_self_in_initialize_is_initialization() {
        let src = [(
            "memo.rb",
            "class Memo\n  attr_reader :cache, :seen\n\n  def initialize(key, made)\n    me = self\n    me.cache[key] = made\n    \
             me.seen[key] ||= made\n  end\n\n  def self.make(key, made)\n    Memo.new(key, made).cache\n  end\nend\n",
        )];
        let t = trace(&src, "memo.rb#Memo.make");
        assert!(t.contains("exchange memo.rb#Memo#initialize -> store:memo.rb#Memo#@cache : {key, made} -> ∅"), "{t}");
        assert!(!t.contains("@seen"), "{t}");
    }

    #[test]
    fn an_index_or_write_through_an_attr_reads_then_writes_its_field() {
        let src = [("memo.rb", "class Memo\n  attr_reader :cache\n\n  def get(key, made)\n    self.cache[key] ||= made\n  end\nend\n")];
        let t = trace(&src, "memo.rb#Memo#get");
        assert!(t.contains("exchange memo.rb#Memo#get -> store:memo.rb#Memo#@cache : ∅ -> {cache}"), "{t}");
        assert!(t.contains("annotate store:memo.rb#Memo#@cache : updates {cache} from {key, made}"), "{t}");
    }

    #[test]
    fn a_mutating_call_through_a_reader_def_runs_the_def() {
        let src = [(
            "cart.rb",
            "class Cart\n  attr_reader :items\n\n  def items = @items.dup\n\n  def add(item)\n    items << item\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(t.contains("exchange cart.rb#Cart#add -> cart.rb#Cart#items : "), "{t}");
        assert!(!t.contains("store:cart.rb#Cart#@items : {item}"), "{t}");
    }

    #[test]
    fn a_mutating_call_through_an_attr_of_an_object_of_no_known_class_writes_nothing() {
        let src = [
            ("cart.rb", "class Cart\n  attr_reader :items\nend\n"),
            ("app.rb", "class App\n  def self.run(cart, item)\n    cart.items << item\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("gap app.rb#App.run : dynamic-dispatch cart.items"), "{t}");
        assert!(!t.contains("store:cart.rb#Cart#@items"), "{t}");
    }

    // Taking a value apart (Rule 4.4): a block with several parameters given one value, and an assignment to several
    // names, give each name a part by its place; names in parentheses take their own value apart.

    #[test]
    fn a_block_with_several_parameters_takes_one_yielded_value_apart() {
        let app = "class App\n  def self.go(pair)\n    seen = nil\n    each_pair_of(pair) { |a, b| seen = b }\n    seen\n  end\n\n  def self.each_pair_of(pair)\n    yield pair\n  end\nend\n";
        let expected = "\
actor Host : entry app.rb#App.go
exchange actor:Host -> app.rb#App.go : {pair} -> {b}
exchange app.rb#App.go -> app.rb#App.each_pair_of : {b, pair} -> {b}
part b of pair
";
        assert_eq!(trace(&[("app.rb", app)], "app.rb#App.go"), expected);
        // Given several values, or with one parameter, the block takes each whole; in parentheses, one apart.
        let whole = "class App\n  def self.go(pair, z)\n    seen = nil\n    two(pair, z) { |p, c| seen = p }\n    seen\n  end\n\n  def self.two(pair, z)\n    yield pair, z\n  end\nend\n";
        assert!(trace(&[("app.rb", whole)], "app.rb#App.go").contains("exchange actor:Host -> app.rb#App.go : {pair, z} -> {pair}\n"));
        let nested = whole.replace("|p, c| seen = p", "|(a, b), c| seen = b");
        let t = trace(&[("app.rb", &nested)], "app.rb#App.go");
        assert!(t.contains("exchange actor:Host -> app.rb#App.go : {pair, z} -> {b}\n") && t.contains("part b of pair\n"), "{t}");
    }

    #[test]
    fn a_hash_s_each_takes_each_pair_apart_and_each_with_index_does_not() {
        let app = "class App\n  def self.go(h)\n    seen = nil\n    h.each { |k, v| seen = v }\n    seen\n  end\nend\n";
        let expected = "\
actor Host : entry app.rb#App.go
exchange actor:Host -> app.rb#App.go : {h} -> {v}
part v of h
";
        assert_eq!(trace(&[("app.rb", app)], "app.rb#App.go"), expected);
        // `each_with_index` yields an element and its index, so the element is whole; `each_with_object` hands the memo.
        let indexed =
            "class App\n  def self.go(list)\n    seen = nil\n    list.each_with_index { |x, i| seen = x }\n    seen\n  end\nend\n";
        let each = indexed.replace("each_with_index { |x, i|", "each { |x|");
        assert_eq!(trace(&[("app.rb", indexed)], "app.rb#App.go"), trace(&[("app.rb", &each)], "app.rb#App.go"));
        let index = indexed.replace("seen = x", "seen = i");
        assert!(trace(&[("app.rb", &index)], "app.rb#App.go").contains("exchange actor:Host -> app.rb#App.go : {list} -> ∅\n"));
        let handed = "class App\n  def self.go(list, memo)\n    list.each_with_object(memo) { |x, m| m << x }\n    memo\n  end\nend\n";
        // `inject` with no memo starts from an element: the accumulator is not that element's name.
        let summed = "class App\n  def self.go(list)\n    total = nil\n    list.inject { |sum, x| total = x }\n    total\n  end\nend\n";
        assert!(trace(&[("app.rb", summed)], "app.rb#App.go").contains("-> {x}\n"));
        let t = trace(&[("app.rb", handed)], "app.rb#App.go");
        assert!(t.contains("annotate app.rb#App.go : updates {memo} from {list}\n"), "{t}");
    }

    #[test]
    fn an_assignment_to_several_names_takes_a_value_apart() {
        let app = "class App\n  def self.go(list)\n    first, (a, b), *rest = list\n    rest\n  end\nend\n";
        let expected = "\
actor Host : entry app.rb#App.go
exchange actor:Host -> app.rb#App.go : {list} -> {rest}
annotate app.rb#App.go : creates {rest} from {list}
";
        assert_eq!(trace(&[("app.rb", app)], "app.rb#App.go"), expected);
        let nested = trace(&[("app.rb", &app.replace("    rest\n", "    b\n"))], "app.rb#App.go");
        assert!(nested.contains("-> {b}\n") && nested.contains("part b of list\n"), "{nested}");
        let last = "class App\n  def self.go(list)\n    *init, last = list\n    last\n  end\nend\n";
        assert!(trace(&[("app.rb", last)], "app.rb#App.go").contains("part last of list\n"));
        let splat = "class App\n  def self.go(pair)\n    a, b = *pair\n    b\n  end\nend\n";
        assert!(trace(&[("app.rb", splat)], "app.rb#App.go").contains("part b of pair\n"));
        // A rest of several values is a new array too: changing it changes none of them.
        let several = "class App\n  def self.go(x, y)\n    a, *rest = x, y\n    rest << 1\n    rest\n  end\nend\n";
        let t = trace(&[("app.rb", several)], "app.rb#App.go");
        assert!(t.contains("annotate app.rb#App.go : creates {rest} from {y}\n") && !t.contains("updates"), "{t}");
        let yielded = "class App\n  def self.go(x, y)\n    two(x, y) { |*r| r << 1 }\n    nil\n  end\n\n  def self.two(x, y)\n    yield x, y\n  end\nend\n";
        let t = trace(&[("app.rb", yielded)], "app.rb#App.go");
        assert!(!t.contains("updates"), "{t}");
        // `a, b = [pair]` gives `a` the whole of `pair`.
        let listed = "class App\n  def self.go(pair)\n    a, b = [pair]\n    a\n  end\nend\n";
        assert!(trace(&[("app.rb", listed)], "app.rb#App.go").contains("exchange actor:Host -> app.rb#App.go : {pair} -> {pair}\n"));
    }

    #[test]
    fn an_assignment_to_several_fields_writes_each_store() {
        let app = "class App\n  def self.go(x, y)\n    @a, $b = x, y\n    nil\n  end\nend\n";
        let expected = "\
actor Host : entry app.rb#App.go
exchange actor:Host -> app.rb#App.go : {x, y} -> ∅
exchange app.rb#App.go -> store:app.rb#$b : {y} -> ∅
exchange app.rb#App.go -> store:app.rb#App.@a : {x} -> ∅
annotate store:app.rb#$b : updates {b} from {y}
annotate store:app.rb#App.@a : updates {a} from {x}
";
        assert_eq!(trace(&[("app.rb", app)], "app.rb#App.go"), expected);
        // Each field's class is the one its own value makes, so its methods run from any method.
        let classes = "class Repo\n  def save(x)\n    @saved = x\n  end\nend\n\nclass Log\n  def write(x)\n    @line = x\n  end\nend\n\nclass App\n  def initialize\n    @repo, @log = Repo.new, Log.new\n  end\n\n  def go(x)\n    @repo.save(x)\n    @log.write(x)\n  end\nend\n";
        let t = trace(&[("app.rb", classes)], "app.rb#App#go");
        for line in [
            "exchange app.rb#App#go -> app.rb#Repo#save : {repo, x} -> {x}\n",
            "exchange app.rb#App#go -> app.rb#Log#write : {log, x} -> {x}\n",
        ] {
            assert!(t.contains(line), "{line}{t}");
        }
        let f = facts::read(
            "class App\n  def go(pair)\n    @a, *@rest = pair\n    $g, @c = 1, Repo.new\n    @d, @e = [Repo.new]\n  end\nend\n",
        )
        .unwrap();
        let fields: Vec<(&str, Option<&str>)> = f.fields.iter().map(|w| (w.name.as_str(), w.class.as_deref())).collect();
        assert_eq!(fields, [("@a", None), ("@rest", Some("Array")), ("@c", Some("Repo")), ("@d", Some("Repo"))]);
        assert_eq!(f.globals.get("$g"), Some(&true));
    }

    // Global variables are stores too (Rule 3): one per name, in the first file (in path order) that writes it, else
    // the first that reads it. Ruby's own (`$stdout`, `$0`, `$LOAD_PATH`) are not the code's.

    #[test]
    fn a_global_one_method_writes_another_reads_in_the_file_that_writes_it() {
        let src = [
            ("a.rb", "class App\n  def self.go(x)\n    Setup.run(x)\n    $config\n  end\nend\n"),
            ("b.rb", "class Setup\n  def self.run(x)\n    $config = x\n  end\nend\n"),
        ];
        let t = trace(&src, "a.rb#App.go");
        assert!(t.contains("exchange b.rb#Setup.run -> store:b.rb#$config : {x} -> ∅"), "{t}");
        assert!(t.contains("exchange a.rb#App.go -> store:b.rb#$config : ∅ -> {config}"), "{t}");
        assert!(t.contains("annotate store:b.rb#$config : updates {config} from {x}"), "{t}");
    }

    #[test]
    fn a_global_only_read_is_in_the_first_file_that_reads_it_and_top_level_methods_have_them_too() {
        let src = [("a.rb", "def level\n  $level\nend\n"), ("b.rb", "class App\n  def self.go\n    [level, $level]\n  end\nend\n")];
        let t = trace(&src, "b.rb#App.go");
        assert!(t.contains("exchange a.rb#level -> store:a.rb#$level : ∅ -> {level}"), "{t}");
        assert!(t.contains("exchange b.rb#App.go -> store:a.rb#$level : ∅ -> {level}"), "{t}");
    }

    #[test]
    fn a_global_written_in_initialize_is_no_set_up() {
        let src = [
            ("cart.rb", "class Cart\n  def initialize(x)\n    $last = x\n  end\nend\n"),
            ("app.rb", "class App\n  def self.go(x)\n    Cart.new(x)\n    nil\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.go");
        assert!(t.contains("exchange cart.rb#Cart#initialize -> store:cart.rb#$last : {x} -> ∅"), "{t}");
    }

    #[test]
    fn operator_or_and_index_writes_to_a_global_read_it_then_write_it() {
        let cases = [
            ("def bump(x)\n  $count += x\nend\n", "{count, x}"),
            ("def bump(x)\n  $count ||= x\nend\n", "{count, x}"),
            ("def bump(x)\n  $count &&= x\nend\n", "{count, x}"),
        ];
        for (src, got) in cases {
            let t = trace(&[("app.rb", src)], "app.rb#bump");
            assert!(t.contains("exchange app.rb#bump -> store:app.rb#$count : ∅ -> {count}"), "{src}\n{t}");
            assert!(t.contains("exchange app.rb#bump -> store:app.rb#$count : {x} -> ∅"), "{src}\n{t}");
            assert!(t.contains(&format!("exchange actor:Host -> app.rb#bump : {{x}} -> {got}")), "{src}\n{t}");
        }
        let t = trace(&[("memo.rb", "def get(key, made)\n  $cache[key] ||= made\nend\n")], "memo.rb#get");
        assert!(t.contains("exchange memo.rb#get -> store:memo.rb#$cache : ∅ -> {cache}"), "{t}");
        assert!(t.contains("annotate store:memo.rb#$cache : updates {cache} from {key, made}"), "{t}");
    }

    #[test]
    fn a_mutator_on_a_global_writes_its_store_and_a_part_of_it_is_read() {
        let src =
            [("app.rb", "$items = []\n\ndef add(item)\n  $items << item\nend\n\ndef first\n  mode = $opts.fetch(:mode)\n  mode\nend\n")];
        let t = trace(&src, "app.rb#add");
        assert!(t.contains("exchange app.rb#add -> store:app.rb#$items : {item} -> ∅"), "{t}");
        assert!(!t.contains("store:app.rb#$items : ∅ -> {items}"), "{t}");
        let t = trace(&src, "app.rb#first");
        assert!(t.contains("exchange app.rb#first -> store:app.rb#$opts : ∅ -> {mode}"), "{t}");
    }

    #[test]
    fn a_global_s_object_runs_its_class_s_methods() {
        let src = [(
            "app.rb",
            "module App\n  class Repo\n    def save(x)\n      puts(x)\n    end\n  end\n\n  $repo = Repo.new\n\n  def self.go(x)\n    $repo.save(x)\n  end\nend\n",
        )];
        let t = trace(&src, "app.rb#App.go");
        assert!(t.contains("exchange app.rb#App.go -> app.rb#App::Repo#save : {repo, x} -> {puts()}"), "{t}");
        assert!(!t.contains("dynamic-dispatch"), "{t}");
    }

    #[test]
    fn an_aliased_global_is_the_store_of_the_global_it_names() {
        let src = [
            ("a.rb", "def show\n  $new\nend\n"),
            ("b.rb", "alias $new $old\nalias $newer $new\n\ndef set(x)\n  $old = x\nend\n\ndef reset(x)\n  $newer = x\nend\n"),
            ("c.rb", "class App\n  def self.go(x, y)\n    set(x)\n    reset(y)\n    show\n  end\nend\n"),
        ];
        let t = trace(&src, "c.rb#App.go");
        assert!(t.contains("exchange b.rb#set -> store:b.rb#$old : {x} -> ∅"), "{t}");
        assert!(t.contains("exchange b.rb#reset -> store:b.rb#$old : {y} -> ∅"), "{t}");
        assert!(t.contains("exchange a.rb#show -> store:b.rb#$old : ∅ -> {old}"), "{t}");
        assert!(!t.contains("$new"), "{t}");
        // A name aliased again is the global the last alias names, as Ruby points it there from then on.
        let t = trace(&[("app.rb", "alias $a $x\nalias $a $y\n\ndef go(v)\n  $a = v\nend\n")], "app.rb#go");
        assert!(t.contains("exchange app.rb#go -> store:app.rb#$y : {v} -> ∅"), "{t}");
        // An alias of one of Ruby's own is Ruby's own.
        let t = trace(&[("app.rb", "alias $out $stdout\n\ndef go(x)\n  $out = x\n  $out\nend\n")], "app.rb#go");
        assert!(!t.contains("store:"), "{t}");
    }

    #[test]
    fn a_global_given_a_value_of_no_known_class_dispatches_dynamically() {
        let src = [
            ("repo.rb", "class Repo\n  def save(x)\n    puts(x)\n  end\nend\n"),
            ("app.rb", "def setup(repo)\n  $repo = repo\nend\n\ndef go(x)\n  $repo.save(x)\nend\n"),
        ];
        let t = trace(&src, "app.rb#go");
        assert!(t.contains("gap app.rb#go : dynamic-dispatch $repo.save"), "{t}");
    }

    #[test]
    fn ruby_s_own_globals_are_no_stores() {
        for global in [
            "$stdout",
            "$stderr",
            "$stdin",
            "$0",
            "$PROGRAM_NAME",
            "$LOAD_PATH",
            "$LOADED_FEATURES",
            "$!",
            "$-w",
            "$VERBOSE",
            "$DEBUG",
            "$PROCESS_ID",
            "$LAST_MATCH_INFO",
            "$INPUT_RECORD_SEPARATOR",
            "$PID",
            "$MATCH",
        ] {
            let src = format!("def go(x)\n  {global} = x\n  {global}\nend\n");
            let t = trace(&[("app.rb", &src)], "app.rb#go");
            assert!(!t.contains("store:"), "{global}\n{t}");
        }
    }

    // Rule 5, fixture mutation/through-callees in Ruby: a mutator on a local or a parameter changes it in place, and
    // the change is got back by every caller that passed it in.

    #[test]
    fn a_change_two_calls_deep_is_got_back_by_each_caller() {
        let src = [fixture!("mutation/through-callees", src "render.rb")];
        assert_eq!(trace(&src, "render.rb#Render.on_render"), fixture!("mutation/through-callees", trace));
    }

    #[test]
    fn an_entry_that_changes_its_parameter_hands_it_back() {
        let src = [("list.rb", "class List\n  def self.add(list, item)\n    list.push(item)\n    nil\n  end\nend\n")];
        let t = trace(&src, "list.rb#List.add");
        assert!(t.contains("exchange actor:Host -> list.rb#List.add : {item, list} -> {list}"), "{t}");
        assert!(t.contains("annotate list.rb#List.add : updates {list} from {item}"), "{t}");
    }

    #[test]
    fn an_index_write_on_a_parameter_changes_it_from_the_value_and_a_key_that_is_data() {
        let src = [(
            "opts.rb",
            "class Opts\n  def self.set(opts, key, made, value)\n    opts[:name] = value\n    opts[key] ||= made\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "opts.rb#Opts.set");
        assert!(t.contains("annotate opts.rb#Opts.set : updates {opts} from {key, made, value}"), "{t}");
    }

    #[test]
    fn a_change_to_a_part_changes_its_whole() {
        let src =
            [("opts.rb", "class Opts\n  def self.add(opts, item)\n    list = opts.fetch(:list)\n    list << item\n    nil\n  end\nend\n")];
        let t = trace(&src, "opts.rb#Opts.add");
        assert!(t.contains("annotate opts.rb#Opts.add : updates {opts} from {item}"), "{t}");
        assert!(t.contains("exchange actor:Host -> opts.rb#Opts.add : {item, opts} -> {opts}"), "{t}");
    }

    #[test]
    fn a_local_holding_a_field_writes_its_store() {
        let src = [(
            "cart.rb",
            "class Cart\n  def initialize\n    @items = []\n  end\n\n  def add(item)\n    items = @items\n    items << item\n    \
             nil\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@items : {item} -> ∅"), "{t}");
        assert!(t.contains("annotate store:cart.rb#Cart#@items : updates {items} from {item}"), "{t}");
    }

    #[test]
    fn changing_what_the_box_made_is_part_of_making_it() {
        let src = [("list.rb", "class List\n  def self.make(item)\n    list = []\n    list << item\n    list\n  end\nend\n")];
        let t = trace(&src, "list.rb#List.make");
        assert!(t.contains("annotate list.rb#List.make : creates {list} from {item}"), "{t}");
        assert!(!t.contains("updates"), "{t}");
    }

    #[test]
    fn a_datum_made_below_a_call_is_updated_only_where_it_is_changed() {
        let src = [(
            "list.rb",
            "class List\n  def self.run(item)\n    build(item)\n  end\n\n  def self.build(item)\n    list = {}\n    fill(list, item)\n    \
             list\n  end\n\n  def self.fill(list, item)\n    list[:first] = item\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "list.rb#List.run");
        assert!(t.contains("annotate list.rb#List.fill : updates {list} from {item}"), "{t}");
        assert!(!t.contains("annotate list.rb#List.build : updates"), "{t}");
        assert!(!t.contains("annotate list.rb#List.run : updates"), "{t}");
    }

    #[test]
    fn a_mutator_given_a_block_changes_a_parameter_from_what_the_block_decided_with() {
        let src = [("list.rb", "class List\n  def self.keep(list, limit)\n    list.select! { |x| x > limit }\n    nil\n  end\nend\n")];
        let t = trace(&src, "list.rb#List.keep");
        assert!(t.contains("annotate list.rb#List.keep : updates {list} from {limit}"), "{t}");
    }

    #[test]
    fn changing_a_copy_changes_no_original() {
        let src = [("list.rb", "class List\n  def self.with(list, item)\n    copy = list.dup\n    copy << item\n    copy\n  end\nend\n")];
        let t = trace(&src, "list.rb#List.with");
        assert!(t.contains("annotate list.rb#List.with : creates {copy} from {item, list}"), "{t}");
        assert!(t.contains("exchange actor:Host -> list.rb#List.with : {item, list} -> {copy}"), "{t}");
        assert!(!t.contains("updates"), "{t}");
    }

    #[test]
    fn an_index_write_on_a_parameter_of_no_known_class_when_the_code_defines_its_writer_is_a_gap() {
        let src = [
            ("conf.rb", "class Conf\n  def []=(key, value)\n    value\n  end\nend\n"),
            ("app.rb", "class App\n  def self.run(opts, key, made)\n    opts[key] ||= made\n    nil\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("gap app.rb#App.run : dynamic-dispatch opts.[]="), "{t}");
        assert!(!t.contains("updates"), "{t}");
    }

    #[test]
    fn a_field_set_up_with_an_empty_literal_writes_no_data() {
        for empty in ["[]", "{}"] {
            let body = format!(
                "class Cart\n  def initialize\n    @items = {empty}\n  end\n\n  def items\n    @items\n  end\n\n  def self.make\n    \
                 Cart.new.items\n  end\nend\n"
            );
            let t = trace(&[("cart.rb", body.as_str())], "cart.rb#Cart.make");
            assert!(t.contains("annotate store:cart.rb#Cart#@items : updates {items} from ∅"), "{empty}: {t}");
            assert!(!t.contains("items#2"), "{empty}: {t}");
            assert!(!t.contains("annotate cart.rb#Cart#initialize : creates"), "{empty}: {t}");
        }
    }

    #[test]
    fn an_empty_literal_a_mutator_puts_in_a_field_writes_no_data() {
        for (change, empty) in [("@items << ", "[]"), ("@items[:k] = ", "{}"), ("items = @items\n    items << ", "[]")] {
            let body = format!("class Cart\n  def add\n    {change}{empty}\n    nil\n  end\nend\n");
            let t = trace(&[("cart.rb", body.as_str())], "cart.rb#Cart#add");
            // The write carries nothing, so it draws no line (as `@items = []` does).
            assert!(!t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@items : {"), "{change}{empty}: {t}");
            assert!(t.contains("annotate store:cart.rb#Cart#@items : updates {items} from ∅"), "{change}{empty}: {t}");
        }
    }

    #[test]
    fn a_field_written_from_a_literal_a_callee_filled_in_writes_it() {
        let src = [(
            "cart.rb",
            "class Cart\n  def fill(item)\n    list = []\n    collect(list, item)\n    @items = list\n    nil\n  end\n\n  \
             def collect(list, item)\n    list << item\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart#fill");
        assert!(t.contains("exchange cart.rb#Cart#fill -> store:cart.rb#Cart#@items : {list} -> ∅"), "{t}");
        assert!(t.contains("annotate cart.rb#Cart#collect : updates {list} from {item}"), "{t}");
    }

    #[test]
    fn a_field_written_from_a_literal_filled_in_writes_what_filled_it() {
        let src = [("cart.rb", "class Cart\n  def fill(item)\n    list = []\n    list << item\n    @items = list\n    nil\n  end\nend\n")];
        let t = trace(&src, "cart.rb#Cart#fill");
        assert!(t.contains("exchange cart.rb#Cart#fill -> store:cart.rb#Cart#@items : {list} -> ∅"), "{t}");
        assert!(t.contains("annotate cart.rb#Cart#fill : creates {list} from {item}"), "{t}");
    }

    #[test]
    fn a_field_written_from_a_literal_the_callee_filled_in_itself_writes_it() {
        let src = [(
            "cart.rb",
            "class Cart\n  def fill(item)\n    keep([], item)\n    nil\n  end\n\n  \
             def keep(list, item)\n    list << item\n    @items = list\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart#fill");
        assert!(t.contains("exchange cart.rb#Cart#keep -> store:cart.rb#Cart#@items : {list} -> ∅"), "{t}");
        assert!(t.contains("annotate cart.rb#Cart#keep : updates {list} from {item}"), "{t}");
    }

    #[test]
    fn a_string_literal_changed_in_place_is_no_longer_a_constant() {
        let src =
            [("memo.rb", "class Memo\n  def put(name, made)\n    key = \"id:\"\n    key << name\n    @cache[key] = made\n  end\nend\n")];
        let t = trace(&src, "memo.rb#Memo#put");
        assert!(t.contains("exchange memo.rb#Memo#put -> store:memo.rb#Memo#@cache : {key, made} -> ∅"), "{t}");
    }

    #[test]
    fn a_method_that_returns_an_empty_literal_makes_it() {
        let src = [("cart.rb", "class Cart\n  def self.blank\n    return []\n  end\nend\n")];
        let t = trace(&src, "cart.rb#Cart.blank");
        assert!(t.contains("annotate cart.rb#Cart.blank : creates {"), "{t}");
    }

    #[test]
    fn an_index_op_write_on_a_literal_runs_the_reader_and_writer_the_code_adds_to_its_class() {
        let ext = ("ext.rb", "class Hash\n  def [](k)\n    @asked = k\n  end\n\n  def []=(k, v)\n    @put = v\n  end\nend\n");
        for change in ["h[key] = item", "h[key] ||= item", "h[key] += item", "h[key] &&= item"] {
            let app = format!("class App\n  def self.run(item, key)\n    h = {{}}\n    {change}\n    nil\n  end\nend\n");
            let t = trace(&[ext, ("app.rb", &app)], "app.rb#App.run");
            assert!(!t.contains("dynamic-dispatch"), "{change}: {t}");
            assert!(t.contains("exchange app.rb#App.run -> ext.rb#Hash#[]= : {h, item, key}"), "{change}: {t}");
            let reads = change != "h[key] = item";
            assert_eq!(t.contains("exchange app.rb#App.run -> ext.rb#Hash#[] : {h, key}"), reads, "{change}: {t}");
        }
    }

    #[test]
    fn an_index_or_write_on_an_object_of_a_class_with_a_writer_runs_it() {
        let src = [(
            "memo.rb",
            "class Memo\n  def []=(k, v)\n    @put = v\n  end\n\n  def self.run(item, key)\n    memo = Memo.new\n    \
             memo[key] ||= item\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "memo.rb#Memo.run");
        assert!(t.contains("exchange memo.rb#Memo.run -> memo.rb#Memo#[]= : {item, key, memo} -> {item}"), "{t}");
    }

    #[test]
    fn an_index_or_write_on_a_field_of_a_class_with_a_writer_runs_it() {
        let src = [(
            "memo.rb",
            "class Memo\n  def []=(k, v)\n    @put = v\n  end\nend\n\nclass App\n  def initialize\n    @memo = Memo.new\n  end\n\n  \
             def run(item, key)\n    @memo[key] ||= item\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "memo.rb#App#run");
        assert!(t.contains("exchange memo.rb#App#run -> memo.rb#Memo#[]= : {item, key, memo} -> {item}"), "{t}");
        assert!(!t.contains("updates {memo}"), "{t}");
    }

    #[test]
    fn an_index_op_write_through_rubys_own_reader_writes_what_it_held() {
        let src = [
            ("ext.rb", "class Hash\n  def []=(k, v)\n    @put = v\n  end\nend\n"),
            ("app.rb", "class App\n  def self.run(item, key, seed)\n    h = {key => seed}\n    h[key] += item\n    nil\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        // What `h[key]` held is a part of `h`, named by the writer's parameter it is handed in.
        assert!(t.contains("exchange app.rb#App.run -> ext.rb#Hash#[]= : {h, item, key, v} -> {item, v}"), "{t}");
    }

    #[test]
    fn an_index_op_write_on_a_field_through_rubys_own_reader_writes_what_it_held() {
        let src = [
            ("ext.rb", "class Hash\n  def []=(k, v)\n    @put = v\n  end\nend\n"),
            ("app.rb", "class App\n  def run(item, key, seed)\n    @h = {key => seed}\n    @h[key] += item\n    nil\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App#run");
        assert!(t.contains("exchange app.rb#App#run -> ext.rb#Hash#[]= : {h#2, item, key, v} -> {item, v}"), "{t}");
    }

    #[test]
    fn a_change_in_initialize_to_a_field_a_helper_hands_back_is_no_initialization() {
        let src = [(
            "cart.rb",
            "class Cart\n  def initialize(item)\n    @tags = []\n    tags = own_tags\n    tags << item\n  end\n\n  \
             def own_tags\n    @tags\n  end\n\n  def self.make(item)\n    Cart.new(item)\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart.make");
        assert!(t.contains("exchange cart.rb#Cart#initialize -> store:cart.rb#Cart#@tags : {item} -> ∅"), "{t}");
    }

    #[test]
    fn a_mutator_on_a_local_holding_a_ruby_collection_is_rubys_own_though_the_code_defines_it() {
        let stack = ("stack.rb", "class Stack\n  def <<(x)\n    x\n  end\n\n  def []=(k, v)\n    v\n  end\nend\n");
        for (made, change, from) in [
            ("Set.new", "bag << item", "{item}"),
            ("[]", "bag << item", "{item}"),
            ("\"\"", "bag << item", "{item}"),
            ("{}", "bag[key] = item", "{item, key}"),
            ("{}", "bag[key] ||= item", "{item, key}"),
            ("[].dup", "bag << item", "{item}"),
        ] {
            let app =
                format!("class App\n  def self.run(item, key)\n    bag = {made}\n    {change}\n    @all = bag\n    nil\n  end\nend\n");
            let t = trace(&[stack, ("app.rb", &app)], "app.rb#App.run");
            assert!(!t.contains("dynamic-dispatch"), "{made}: {t}");
            assert!(t.contains(&format!("annotate app.rb#App.run : creates {{bag}} from {from}")), "{made}: {t}");
        }
    }

    #[test]
    fn a_method_the_code_adds_to_a_core_class_runs_on_a_literal_of_it() {
        let src = [
            ("ext.rb", "class Array\n  def keep_in(store)\n    @kept = store\n  end\n\n  def <<(x)\n    @last = x\n  end\nend\n"),
            (
                "app.rb",
                "class App\n  def self.run(item, store)\n    list = [item]\n    list.keep_in(store)\n    list << item\n    \
                 copy = list.dup\n    copy << store\n    nil\n  end\nend\n",
            ),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(!t.contains("dynamic-dispatch"), "{t}");
        assert!(t.contains("exchange app.rb#App.run -> ext.rb#Array#keep_in : {list, store} -> "), "{t}");
        assert!(t.contains("exchange app.rb#App.run -> ext.rb#Array#<< : {item, list} -> "), "{t}");
        assert!(t.contains("exchange app.rb#App.run -> ext.rb#Array#<< : {copy, store} -> "), "{t}");
        assert!(!t.contains("creates {list} from"), "{t}");
    }

    #[test]
    fn a_method_the_code_adds_to_one_of_a_locals_core_classes_is_a_gap() {
        let src = [
            ("ext.rb", "class String\n  def <<(x)\n    @last = x\n  end\nend\n"),
            (
                "app.rb",
                "class App\n  def self.run(item, flag)\n    bag = flag ? [] : \"\"\n    bag << item\n    @all = bag\n    nil\n  end\nend\n",
            ),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("gap app.rb#App.run : dynamic-dispatch bag.<<"), "{t}");
    }

    #[test]
    fn a_change_in_initialize_through_a_local_holding_another_objects_field_is_no_initialization() {
        let src = [(
            "cart.rb",
            "class Cart\n  attr_reader :tags\n\n  def initialize(item)\n    @tags = []\n    other = Cart.new(nil)\n    \
             tags = other.tags\n    tags << item\n  end\n\n  def self.make(item)\n    Cart.new(item)\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart.make");
        assert!(t.contains("exchange cart.rb#Cart#initialize -> store:cart.rb#Cart#@tags : {item} -> ∅"), "{t}");
    }

    #[test]
    fn a_change_in_initialize_through_a_local_holding_selfs_attr_is_initialization() {
        let src = [(
            "cart.rb",
            "class Cart\n  attr_reader :tags\n\n  def initialize(item)\n    @tags = []\n    me = self\n    \
             tags = me.tags\n    tags << item\n  end\n\n  def self.make(item)\n    Cart.new(item)\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart.make");
        assert!(!t.contains("-> store:cart.rb#Cart#@tags : {item}"), "{t}");
    }

    #[test]
    fn a_change_through_a_local_holding_its_own_field_in_initialize_is_initialization() {
        let src = [(
            "cart.rb",
            "class Cart\n  def initialize(item)\n    @tags = []\n    tags = @tags\n    tags << item\n  end\n\n  \
             def self.make(item)\n    Cart.new(item)\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart.make");
        assert!(!t.contains("-> store:cart.rb#Cart#@tags : {item}"), "{t}");
        assert!(!t.contains("@tags"), "{t}");
    }

    #[test]
    fn a_local_changed_after_it_is_stored_in_a_field_writes_the_field() {
        let src = [(
            "cart.rb",
            "class Cart\n  def add(item, key, v)\n    list = []\n    @items = list\n    list << item\n    h = {}\n    @cache = h\n    h[key] = v\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@items : {item} -> ∅"), "{t}");
        assert!(t.contains("annotate store:cart.rb#Cart#@items : updates {items} from {item}"), "{t}");
        assert!(t.contains("annotate store:cart.rb#Cart#@cache : updates {cache} from {key, v}"), "{t}");
        assert!(!t.contains("reads"), "{t}");
    }

    #[test]
    fn a_local_a_callee_changes_after_it_is_stored_writes_the_field_from_the_callee() {
        let src = [(
            "cart.rb",
            "class Cart\n  def add(item)\n    list = []\n    @items = list\n    Cart.fill(list, item)\n    nil\n  end\n\n  \
             def self.fill(l, x)\n    l << x\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(t.contains("exchange cart.rb#Cart.fill -> store:cart.rb#Cart#@items : {item} -> ∅"), "{t}");
    }

    #[test]
    fn a_parameter_changed_after_it_is_stored_writes_the_field() {
        let src = [("cart.rb", "class Cart\n  def keep(list, item)\n    @items = list\n    list.push(item)\n    nil\n  end\nend\n")];
        let t = trace(&src, "cart.rb#Cart#keep");
        assert!(t.contains("annotate store:cart.rb#Cart#@items : updates {items} from {item, list}"), "{t}");
    }

    #[test]
    fn a_local_changed_in_initialize_after_it_sets_up_the_new_object_is_initialization() {
        let src = [(
            "cart.rb",
            "class Cart\n  def initialize(item)\n    tags = []\n    @tags = tags\n    tags << item\n  end\n\n  \
             def self.make(item)\n    Cart.new(item)\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart.make");
        assert!(!t.contains("@tags"), "{t}");
    }

    #[test]
    fn a_field_written_from_another_field_changes_with_it() {
        let src = [("cart.rb", "class Cart\n  def add(item)\n    @shown = @items\n    @items << item\n    nil\n  end\nend\n")];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(t.contains("annotate store:cart.rb#Cart#@items : updates {items} from {item}"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@shown : {item} -> ∅"), "{t}");
    }

    #[test]
    fn a_change_through_either_field_holding_one_object_writes_both() {
        let src = [("cart.rb", "class Cart\n  def add(x)\n    @shown = @items\n    @shown << x\n    nil\n  end\nend\n")];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@shown : {x} -> ∅"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@items : {x} -> ∅"), "{t}");
    }

    #[test]
    fn a_change_to_an_element_writes_what_holds_it_but_not_the_other_way_round() {
        let src = [(
            "cart.rb",
            "class Cart\n  def add(tag, x, y)\n    @items << tag\n    @first = tag\n    tag << x\n    @items << y\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@items : {x} -> ∅"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@first : {x} -> ∅"), "{t}");
        assert!(!t.contains("@first : {y}"), "{t}");
    }

    #[test]
    fn a_change_reaches_every_field_down_a_chain_of_shared_objects_and_ends_on_a_cycle() {
        let src = [(
            "cart.rb",
            "class Cart\n  def add(item)\n    @a = @items\n    @b = @a\n    @a = @b\n    @items << item\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@a : {item} -> ∅"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@b : {item} -> ∅"), "{t}");
    }

    #[test]
    fn a_field_given_a_new_object_does_not_change_with_the_fields_sharing_its_old_one() {
        for body in [
            "@shown = @items\n    @items = [item]\n    @items << x",
            "@shown = @items\n    @shown = []\n    @items << x",
            "@shown = @items\n    @items += [item]\n    @items << x",
            "@shown = @items\n    self.items = []\n    @items << x",
            "@shown = @items\n    self.items += []\n    @items << x",
        ] {
            let src = format!("class Cart\n  attr_accessor :items\n\n  def add(item, x)\n    {body}\n    nil\n  end\nend\n");
            let t = trace(&[("cart.rb", src.as_str())], "cart.rb#Cart#add");
            assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@items : {x} -> ∅"), "{body}\n{t}");
            assert!(!t.contains("@shown : {x}"), "{body}\n{t}");
        }
    }

    #[test]
    fn the_fields_keeping_an_old_object_keep_what_it_holds_and_what_holds_it() {
        let src = [(
            "cart.rb",
            "class Cart\n  def add(tag, y, z)\n    @shown = @items\n    @items << tag\n    @list << @items\n    @items = []\n    \
             tag << y\n    @shown << z\n    nil\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@shown : {y} -> ∅"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@list : {y} -> ∅"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@list : {z} -> ∅"), "{t}");
        assert!(!t.contains("@items : {y}"), "{t}");
        assert!(!t.contains("@items : {z}"), "{t}");
    }

    #[test]
    fn a_field_given_a_new_object_no_longer_changes_with_the_local_it_was_written_from() {
        let src = [("cart.rb", "class Cart\n  def add(x)\n    l = []\n    @items = l\n    @items = []\n    l << x\n    l\n  end\nend\n")];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(!t.contains("@items : {x}"), "{t}");
    }

    #[test]
    fn a_field_or_written_keeps_sharing_the_object_it_holds() {
        for body in ["@shown = @items\n    @items ||= []\n    @items << x", "@shown = @items\n    self.items ||= []\n    @items << x"] {
            let src = format!("class Cart\n  attr_accessor :items\n\n  def add(x)\n    {body}\n    nil\n  end\nend\n");
            let t = trace(&[("cart.rb", src.as_str())], "cart.rb#Cart#add");
            assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@shown : {x} -> ∅"), "{body}\n{t}");
        }
    }

    #[test]
    fn a_new_object_of_the_class_does_not_end_what_an_earlier_one_holds() {
        let src = "class Cart\n  def initialize(items)\n    @items = items\n  end\nend\n\nclass App\n  def self.run(x, y, z)\n    a = Cart.new(x)\n    b = Cart.new(z)\n    x << y\n    nil\n  end\nend\n";
        let t = trace(&[("cart.rb", src)], "cart.rb#App.run");
        assert!(t.contains("exchange cart.rb#App.run -> store:cart.rb#Cart#@items : {y} -> ∅"), "{t}");
    }

    #[test]
    fn a_field_given_a_new_object_later_in_the_same_initialize_no_longer_changes_with_the_first() {
        for second in ["@items = items.dup", "@items = []", "self.items = items.dup"] {
            let src = format!(
                "class Cart\n  attr_accessor :items\n\n  def initialize(items)\n    @items = items\n    {second}\n  end\nend\n\nclass App\n  def self.run(x, y)\n    a = Cart.new(x)\n    x << y\n    nil\n  end\nend\n"
            );
            let t = trace(&[("cart.rb", src.as_str())], "cart.rb#App.run");
            assert!(!t.contains("store:cart.rb#Cart#@items : {y}"), "{second}\n{t}");
        }
    }

    #[test]
    fn a_field_sharing_an_object_with_one_given_a_new_object_in_initialize_keeps_the_old_object() {
        let src = "class Cart\n  def initialize(items)\n    @items = items\n    @shown = @items\n    @items = items.dup\n  end\n\n  def add(z)\n    @items << z\n    nil\n  end\nend\n\nclass App\n  def self.run(x, y, z)\n    a = Cart.new(x)\n    a.add(z)\n    x << y\n    nil\n  end\nend\n";
        let t = trace(&[("cart.rb", src)], "cart.rb#App.run");
        assert!(!t.contains("store:cart.rb#Cart#@shown : {z}"), "{t}");
        assert!(t.contains("exchange cart.rb#App.run -> store:cart.rb#Cart#@shown : {y} -> ∅"), "{t}");
        assert!(!t.contains("store:cart.rb#Cart#@items : {y}"), "{t}");
    }

    #[test]
    fn what_initialize_put_in_a_field_stays_in_the_old_object_when_the_field_is_given_a_new_one() {
        let cart = |init: &str| {
            format!(
                "class Cart\n  def initialize(items, tag)\n    {init}\n  end\nend\n\nclass App\n  def self.run(x, t, y)\n    a = Cart.new(x, t)\n    t << y\n    nil\n  end\nend\n"
            )
        };
        let t = trace(&[("cart.rb", cart("@items = []\n    @items << tag\n    @items = []").as_str())], "cart.rb#App.run");
        assert!(!t.contains("store:cart.rb#Cart#@items : {y}"), "{t}");
        let src = cart("@items = []\n    @items << tag\n    @shown = @items\n    @items = []");
        let t = trace(&[("cart.rb", src.as_str())], "cart.rb#App.run");
        assert!(t.contains("exchange cart.rb#App.run -> store:cart.rb#Cart#@shown : {y} -> ∅"), "{t}");
        assert!(!t.contains("store:cart.rb#Cart#@items : {y}"), "{t}");
    }

    #[test]
    fn a_second_objects_initialize_giving_its_field_a_new_object_does_not_end_what_the_first_holds() {
        let src = "class Cart\n  def initialize(items)\n    @items = []\n    @items = items\n  end\nend\n\nclass App\n  def self.run(x, y, z)\n    a = Cart.new(x)\n    b = Cart.new(z)\n    x << y\n    nil\n  end\nend\n";
        let t = trace(&[("cart.rb", src)], "cart.rb#App.run");
        assert!(t.contains("exchange cart.rb#App.run -> store:cart.rb#Cart#@items : {y} -> ∅"), "{t}");
    }

    #[test]
    fn a_write_to_another_objects_field_does_not_end_what_the_others_hold() {
        let src = "class Cart\n  attr_accessor :items\n\n  def initialize(items)\n    @items = items\n  end\nend\n\nclass App\n  def self.run(x, y, list)\n    a = Cart.new(list)\n    b = Cart.new(list)\n    a.items = x\n    list << y\n    nil\n  end\nend\n";
        let t = trace(&[("cart.rb", src)], "cart.rb#App.run");
        assert!(t.contains("exchange cart.rb#App.run -> store:cart.rb#Cart#@items : {y} -> ∅"), "{t}");
    }

    #[test]
    fn a_local_changed_after_it_is_replaced_does_not_write_the_field() {
        let src = [(
            "cart.rb",
            "class Cart\n  def add(item)\n    list = []\n    @items = list\n    list = []\n    list << item\n    list\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(!t.contains("@items : {item}"), "{t}");
        assert!(!t.contains("updates {items} from {item}"), "{t}");
    }

    #[test]
    fn a_mutator_the_code_also_defines_on_a_parameter_of_no_known_class_is_a_gap() {
        let src = [
            ("stack.rb", "class Stack\n  def push(x)\n    x\n  end\nend\n"),
            ("app.rb", "class App\n  def self.run(list, item)\n    list.push(item)\n    nil\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App.run");
        assert!(t.contains("gap app.rb#App.run : dynamic-dispatch list.push"), "{t}");
        assert!(!t.contains("updates"), "{t}");
    }

    #[test]
    fn a_mutating_call_on_a_field_writes_its_store_without_reading_it() {
        let src = [(
            "cart.rb",
            "class Cart\n  def add(item, a, b)\n    @items << item\n    @items.push(a, b)\n    @log.merge!(item)\n  end\nend\n",
        )];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@items : {item} -> ∅"), "{t}");
        assert!(t.contains("exchange cart.rb#Cart#add -> store:cart.rb#Cart#@items : {a, b} -> ∅"), "{t}");
        assert!(t.contains("annotate store:cart.rb#Cart#@items : updates {items} from {a, b, item}"), "{t}");
        assert!(t.contains("annotate store:cart.rb#Cart#@log : updates {log} from {item}"), "{t}");
        assert!(!t.contains("∅ -> {items}"), "{t}");
        assert!(!t.contains("reads"), "{t}");
    }

    #[test]
    fn a_model_s_bang_method_on_a_field_is_not_a_change_to_it() {
        let src = [("job.rb", "class Job\n  def finish(state)\n    @record.save!\n    @record.update(state)\n  end\nend\n")];
        let t = trace(&src, "job.rb#Job#finish");
        assert!(t.contains("exchange job.rb#Job#finish -> store:job.rb#Job#@record : ∅ -> {record}"), "{t}");
        assert!(!t.contains("updates"), "{t}");
    }

    #[test]
    fn an_index_write_on_a_field_writes_its_store_from_the_value_and_a_key_that_is_data() {
        let src =
            [("cache.rb", "class Cache\n  def put(key, value, hits)\n    @data[key] = value\n    @stats[:hits] = hits\n  end\nend\n")];
        let t = trace(&src, "cache.rb#Cache#put");
        assert!(t.contains("annotate store:cache.rb#Cache#@data : updates {data} from {key, value}"), "{t}");
        assert!(t.contains("annotate store:cache.rb#Cache#@stats : updates {stats} from {hits}"), "{t}");
        assert!(!t.contains("∅ -> {data}"), "{t}");
    }

    #[test]
    fn a_mutator_that_hands_back_what_the_field_held_reads_it_too() {
        let src = [("queue.rb", "class Jobs\n  def take\n    job = @pending.shift\n    job\n  end\nend\n")];
        let t = trace(&src, "queue.rb#Jobs#take");
        assert!(t.contains("exchange queue.rb#Jobs#take -> store:queue.rb#Jobs#@pending : ∅ -> {pending}"), "{t}");
        assert!(t.contains("annotate queue.rb#Jobs#take : reads {pending}"), "{t}");
        assert!(t.contains("annotate store:queue.rb#Jobs#@pending : updates {pending} from ∅"), "{t}");
        assert!(t.contains("exchange actor:Host -> queue.rb#Jobs#take : ∅ -> {job}"), "{t}");
    }

    #[test]
    fn a_mutator_given_a_block_reads_the_field_and_writes_it_from_what_the_block_decided_with() {
        let src = [("list.rb", "class List\n  def prune(min)\n    @items.delete_if { |i| i.score < min }\n  end\nend\n")];
        let t = trace(&src, "list.rb#List#prune");
        assert!(t.contains("exchange list.rb#List#prune -> store:list.rb#List#@items : ∅ -> {items}"), "{t}");
        assert!(t.contains("annotate store:list.rb#List#@items : updates {items} from {min}"), "{t}");
    }

    #[test]
    fn a_mutating_call_on_a_field_of_a_class_with_that_method_runs_the_method() {
        let src = [
            ("log.rb", "class Log\n  def <<(line)\n    @lines = line\n  end\nend\n"),
            ("app.rb", "class App\n  def initialize\n    @log = Log.new\n  end\n\n  def run(line)\n    @log << line\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App#run");
        assert!(t.contains("exchange app.rb#App#run -> log.rb#Log#<< : "), "{t}");
        assert!(!t.contains("store:app.rb#App#@log : {line}"), "{t}");
    }

    #[test]
    fn a_mutator_on_a_field_of_an_outside_class_writes_it_though_the_code_has_a_method_of_that_name() {
        let src = [
            ("cart.rb", "class Cart\n  def add(item)\n    @x = item\n  end\n\n  def <<(item)\n    @x = item\n  end\nend\n"),
            (
                "tags.rb",
                "class Tags\n  def initialize\n    @seen = Set.new\n    @all = []\n  end\n\n  def tag(tag)\n    @seen.add(tag)\n    @all << tag\n  end\nend\n",
            ),
        ];
        let t = trace(&src, "tags.rb#Tags#tag");
        assert!(t.contains("annotate store:tags.rb#Tags#@seen : updates {seen} from {tag}"), "{t}");
        assert!(t.contains("annotate store:tags.rb#Tags#@all : updates {all} from {tag}"), "{t}");
        assert!(!t.contains("dynamic-dispatch"), "{t}");
    }

    #[test]
    fn a_mutator_on_a_field_sometimes_of_the_code_s_class_is_a_gap() {
        let src = [
            ("log.rb", "class Log\n  def <<(line)\n    @x = line\n  end\nend\n"),
            ("app.rb", "class App\n  def a = @out = []\n\n  def b = @out = Log.new\n\n  def run(line)\n    @out << line\n  end\nend\n"),
        ];
        let t = trace(&src, "app.rb#App#run");
        assert!(t.contains("gap app.rb#App#run : dynamic-dispatch @out.<<"), "{t}");
    }

    #[test]
    fn a_mutator_on_a_field_also_written_from_a_value_of_no_known_class_is_a_gap() {
        let src = [
            ("log.rb", "class Log\n  def <<(line)\n    @x = line\n  end\nend\n"),
            (
                "app.rb",
                "class App\n  def initialize(out)\n    @out = out\n  end\n\n  def reset = @out = []\n\n  def run(line)\n    @out << line\n  end\nend\n",
            ),
        ];
        let t = trace(&src, "app.rb#App#run");
        assert!(t.contains("gap app.rb#App#run : dynamic-dispatch @out.<<"), "{t}");
    }

    #[test]
    fn a_mutator_reopened_in_the_code_runs_on_a_literal_field() {
        let src = [
            ("ext.rb", "class Array\n  def <<(item)\n    @last = item\n  end\nend\n"),
            ("cart.rb", "class Cart\n  def initialize\n    @items = []\n  end\n\n  def add(item)\n    @items << item\n  end\nend\n"),
        ];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(t.contains("exchange cart.rb#Cart#add -> ext.rb#Array#<< : "), "{t}");
        assert!(!t.contains("store:cart.rb#Cart#@items"), "{t}");
    }

    #[test]
    fn a_mutator_given_a_block_hands_back_the_field() {
        let src = [("list.rb", "class List\n  def prune(min)\n    kept = @items.delete_if { |i| i.score < min }\n    kept\n  end\nend\n")];
        let t = trace(&src, "list.rb#List#prune");
        assert!(t.contains("exchange actor:Host -> list.rb#List#prune : {min} -> {items}"), "{t}");
    }

    #[test]
    fn an_index_or_write_on_a_field_reads_then_writes_it() {
        let src = [("memo.rb", "class Memo\n  def get(key, made)\n    @cache[key] ||= made\n  end\nend\n")];
        let t = trace(&src, "memo.rb#Memo#get");
        assert!(t.contains("exchange memo.rb#Memo#get -> store:memo.rb#Memo#@cache : ∅ -> {cache}"), "{t}");
        assert!(t.contains("annotate store:memo.rb#Memo#@cache : updates {cache} from {key, made}"), "{t}");
    }

    #[test]
    fn chained_appends_to_a_field_all_write_it() {
        let src = [("cart.rb", "class Cart\n  def add(a, b)\n    @items << a << b\n  end\nend\n")];
        let t = trace(&src, "cart.rb#Cart#add");
        assert!(t.contains("annotate store:cart.rb#Cart#@items : updates {items} from {a, b}"), "{t}");
    }

    /// The model of `e` in `list`, run by `actor`, with the built-in catalog and `more`, a project's.
    fn cataloged(list: &[(&str, &str)], e: &str, actor: &str, more: &str) -> Model {
        let catalog = Catalog::parse(Ruby.builtin_catalog()).unwrap().with(Catalog::parse(more).unwrap());
        let s = Settings { catalog, ..settings() };
        let mut by = entry(e);
        by.actor = actor.into();
        Ruby.analyze_files(Path::new("."), &files(list), &by, &s).unwrap()
    }

    fn has(trace: &str, lines: &[&str]) {
        for line in lines {
            assert!(trace.lines().any(|l| l == *line), "missing `{line}` in\n{trace}");
        }
    }

    const RECORDS: [(&str, &str); 2] = [
        ("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n"),
        ("app/models/order.rb", "class Order < ApplicationRecord\n  def pay\n    update(paid: true)\n  end\nend\n"),
    ];

    const STORIES: [(&str, &str); 3] = [
        (
            "app/models/story.rb",
            "class Story < ApplicationRecord\n  has_many :comments\n  has_many :notes, class_name: \"Comment\"\n  belongs_to :user\n\n  \
             def flag_notes\n    notes.each { |n| n.flag }\n  end\nend\n",
        ),
        (
            "app/models/comment.rb",
            "class Comment < ApplicationRecord\n  belongs_to :story\n\n  def flag\n    update(flagged: true)\n  end\nend\n",
        ),
        ("app/models/user.rb", "class User < ApplicationRecord\n  def notify\n    update(notified: true)\n  end\nend\n"),
    ];

    // An association is asked of the Database, given the record it is read on: `has_many` hands back a relation of its
    // model, so a block over it is yielded one of its records, and `belongs_to` one of its model's objects.
    #[test]
    fn an_association_hands_on_its_model_s_records() {
        let c = "class StoriesController < ActionController::Base\n  def show\n    story = Story.find(params[:id])\n    \
                 story.comments.each { |c| c.flag }\n    story.user.notify\n    story.flag_notes\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], STORIES[0], STORIES[1], STORIES[2], ("app/controllers/stories_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/stories_controller.rb#StoriesController#show", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(!t.contains("dynamic-dispatch"), "{t}");
        let show = "exchange app/controllers/stories_controller.rb#StoriesController#show -> ";
        assert!(t.contains(&format!("{show}app/models/comment.rb#Comment#flag : ")), "{t}");
        assert!(t.contains(&format!("{show}app/models/user.rb#User#notify : ")), "{t}");
        // `notes` in the model's own method, named `class_name: "Comment"`.
        assert!(t.contains("exchange app/models/story.rb#Story#flag_notes -> app/models/comment.rb#Comment#flag : "), "{t}");
        let models: BTreeSet<Option<String>> = m.touches().into_iter().filter(|t| t.actor == "Database").map(|t| t.model).collect();
        assert!(models.contains(&Some("Comment".to_owned())) && models.contains(&Some("User".to_owned())), "{models:?}\n{t}");
        // What the Database is given for the association is the story it is read on.
        let asked = t.lines().find(|l| l.starts_with(&format!("{show}actor:Database : {{story}} -> {{comments()}}")));
        assert!(asked.is_some(), "{t}");
    }

    // A symbol block naming an association (`map(&:user)`) reads it on each record.
    #[test]
    fn a_symbol_block_naming_an_association_reads_it() {
        let c = "class StoriesController < ActionController::Base\n  def index\n    render(json: Story.where(open: true).map(&:user))\n  end\nend\n";
        let src = [RECORDS[0], STORIES[0], STORIES[1], STORIES[2], ("app/controllers/stories_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/stories_controller.rb#StoriesController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        let models: BTreeSet<Option<String>> = m.touches().into_iter().filter(|t| t.actor == "Database").map(|t| t.model).collect();
        assert!(models.contains(&Some("User".to_owned())), "{models:?}\n{t}");
    }

    // An association a superclass declares is named from the superclass: `belongs_to :user` in `Admin::Record` is
    // `Admin::User` for `Story < Admin::Record` too.
    #[test]
    fn an_inherited_association_is_named_from_its_class() {
        let base = "module Admin\n  class Record < ApplicationRecord\n    self.abstract_class = true\n    belongs_to :user\n  end\nend\n";
        let story = "class Story < Admin::Record\nend\n";
        let admin = "module Admin\n  class User < ApplicationRecord\n    def notify\n      update(notified: true)\n    end\n  end\nend\n";
        let c = "class StoriesController < ActionController::Base\n  def show\n    Story.find(params[:id]).user.notify\n    head(:ok)\n  end\nend\n";
        let src = [
            RECORDS[0],
            STORIES[2],
            ("app/models/admin/record.rb", base),
            ("app/models/story.rb", story),
            ("app/models/admin/user.rb", admin),
            ("app/controllers/stories_controller.rb", c),
        ];
        let m = cataloged(&src, "app/controllers/stories_controller.rb#StoriesController#show", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(t.contains("-> app/models/admin/user.rb#Admin::User#notify : "), "{t}");
    }

    // A concern prepended to a superclass declares its association there: it is named from that superclass.
    #[test]
    fn a_prepended_concern_s_association_is_named_from_the_class_prepending_it() {
        let shared = "module Shared\n  extend ActiveSupport::Concern\n\n  prepended do\n    belongs_to :user\n  end\nend\n";
        let base = "module Admin\n  class Record < ApplicationRecord\n    self.abstract_class = true\n    prepend Shared\n  end\nend\n";
        let story = "class Story < Admin::Record\nend\n";
        let admin = "module Admin\n  class User < ApplicationRecord\n    def notify\n      update(notified: true)\n    end\n  end\nend\n";
        let c = "class StoriesController < ActionController::Base\n  def show\n    Story.find(params[:id]).user.notify\n    head(:ok)\n  end\nend\n";
        let src = [
            RECORDS[0],
            STORIES[2],
            ("app/models/concerns/shared.rb", shared),
            ("app/models/admin/record.rb", base),
            ("app/models/story.rb", story),
            ("app/models/admin/user.rb", admin),
            ("app/controllers/stories_controller.rb", c),
        ];
        let m = cataloged(&src, "app/controllers/stories_controller.rb#StoriesController#show", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(t.contains("-> app/models/admin/user.rb#Admin::User#notify : "), "{t}");
    }

    // A model's association comes before its superclass's methods, as Rails places it: `has_many :comments` in `Story`
    // answers though `ApplicationRecord` defines `comments`, on an object, in the model and in a symbol block.
    #[test]
    fn an_association_comes_before_a_superclass_s_method() {
        let base = "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\n\n  def comments(n)\n    [n]\n  end\n\n  def user(n)\n    n\n  end\n\n  def notes(n)\n    [n]\n  end\nend\n";
        let c = "class StoriesController < ActionController::Base\n  def show\n    story = Story.find(params[:id])\n    \
                 story.comments.each { |c| c.flag }\n    story.flag_notes\n    render(json: Story.all.map(&:user))\n  end\nend\n";
        let src =
            [("app/models/application_record.rb", base), STORIES[0], STORIES[1], STORIES[2], ("app/controllers/stories_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/stories_controller.rb#StoriesController#show", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(!t.contains("dynamic-dispatch"), "{t}");
        assert!(
            t.contains("exchange app/controllers/stories_controller.rb#StoriesController#show -> app/models/comment.rb#Comment#flag : "),
            "{t}"
        );
        assert!(t.contains("exchange app/models/story.rb#Story#flag_notes -> app/models/comment.rb#Comment#flag : "), "{t}");
        let models: BTreeSet<Option<String>> = m.touches().into_iter().filter(|t| t.actor == "Database").map(|t| t.model).collect();
        assert!(models.contains(&Some("User".to_owned())), "{models:?}\n{t}");
    }

    // A model's association readers sit after its mixins, as Rails includes its generated module first: a module the
    // model includes answers `comments` before `has_many :comments`, and so does the model's own `def` before a
    // prepended concern's association.
    #[test]
    fn a_model_s_mixins_and_own_methods_come_before_its_association() {
        let listing = "module Listing\n  def comments(n)\n    [n]\n  end\nend\n";
        let story = "class Story < ApplicationRecord\n  has_many :comments\n  include Listing\nend\n";
        let shared = "module Shared\n  extend ActiveSupport::Concern\n\n  prepended do\n    has_many :comments\n  end\nend\n";
        let page = "class Page < ApplicationRecord\n  prepend Shared\n\n  def comments(n)\n    [n]\n  end\nend\n";
        let c = "class StoriesController < ActionController::Base\n  def show\n    render(json: Story.find(params[:id]).comments(params[:n]))\n  end\n\n  \
                 def page\n    render(json: Page.find(params[:id]).comments(params[:n]))\n  end\nend\n";
        let src = [
            RECORDS[0],
            STORIES[1],
            ("app/models/listing.rb", listing),
            ("app/models/story.rb", story),
            ("app/models/concerns/shared.rb", shared),
            ("app/models/page.rb", page),
            ("app/controllers/stories_controller.rb", c),
        ];
        for (action, reader) in [("show", "app/models/listing.rb#Listing#comments"), ("page", "app/models/page.rb#Page#comments")] {
            let m = cataloged(&src, &format!("app/controllers/stories_controller.rb#StoriesController#{action}"), "Client", "");
            let t = m.trace_at(Level::Function).to_string();
            assert!(t.contains(&format!("-> {reader} : ")), "{t}");
            let models: BTreeSet<Option<String>> = m.touches().into_iter().filter(|t| t.actor == "Database").map(|t| t.model).collect();
            assert!(!models.contains(&Some("Comment".to_owned())), "{models:?}\n{t}");
        }
    }

    // Only an Active Record model's association is read from the Database: a plain class's own `has_many` is not one.
    #[test]
    fn a_plain_class_s_has_many_is_no_association() {
        let feed = "class Feed\n  has_many :orders\n\n  def go\n    orders.each { |o| o.pay }\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("lib/feed.rb", feed)];
        let m = cataloged(&src, "lib/feed.rb#Feed#go", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(!t.contains("actor:Database"), "{t}");
    }

    // An association a concern declares is named from the model that includes it: `belongs_to :user` in `Shared`,
    // included by `Admin::Story`, is `Admin::User`, not the `User` at the top.
    #[test]
    fn a_concern_s_association_is_named_from_the_including_model() {
        let shared = "module Shared\n  extend ActiveSupport::Concern\n\n  included do\n    belongs_to :user\n  end\nend\n";
        let story = "module Admin\n  class Story < ApplicationRecord\n    include Shared\n  end\nend\n";
        let admin = "module Admin\n  class User < ApplicationRecord\n    def notify\n      update(notified: true)\n    end\n  end\nend\n";
        let c = "class StoriesController < ActionController::Base\n  def show\n    Admin::Story.find(params[:id]).user.notify\n    head(:ok)\n  end\nend\n";
        let src = [
            RECORDS[0],
            STORIES[2],
            ("app/models/concerns/shared.rb", shared),
            ("app/models/admin/story.rb", story),
            ("app/models/admin/user.rb", admin),
            ("app/controllers/stories_controller.rb", c),
        ];
        let m = cataloged(&src, "app/controllers/stories_controller.rb#StoriesController#show", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(t.contains("-> app/models/admin/user.rb#Admin::User#notify : "), "{t}");
    }

    // A method of the model's own of the association's name answers instead, and a polymorphic `belongs_to` names no
    // model, so a call on what it hands back is of no known class.
    #[test]
    fn an_association_gives_way_to_a_method_and_names_no_polymorphic_model() {
        let story = "class Story < ApplicationRecord\n  has_many :comments\n  belongs_to :target, polymorphic: true\n\n  \
                     def comments(limit)\n    [limit]\n  end\nend\n";
        let c = "class StoriesController < ActionController::Base\n  def show\n    story = Story.find(params[:id])\n    \
                 story.target.flag\n    render(json: story.comments(params[:n]))\n  end\nend\n";
        let src = [RECORDS[0], ("app/models/story.rb", story), STORIES[1], ("app/controllers/stories_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/stories_controller.rb#StoriesController#show", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(t.contains("-> app/models/story.rb#Story#comments : "), "{t}");
        assert!(t.contains("dynamic-dispatch story.target.flag"), "{t}");
    }

    // An association naming no model the code defines still answers before a superclass's method of its name: it
    // hands back a value of no known class, made from the record it is read on.
    #[test]
    fn an_association_of_no_known_model_comes_before_a_superclass_s_method() {
        let base = "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\n\n  def target\n    Order.all\n  end\n\n  \
                    def cache\n    Order.all\n  end\nend\n";
        let model =
            "class Story < ApplicationRecord\n  belongs_to :target, polymorphic: true\n  has_one :cache, class_name: \"Redis\"\nend\n";
        let c = "class StoriesController < ActionController::Base\n  def show\n    story = Story.find(params[:id])\n    \
                 render(json: [story.target, story.cache])\n  end\nend\n";
        let src = [
            ("app/models/application_record.rb", base),
            RECORDS[1],
            ("app/models/story.rb", model),
            ("app/controllers/stories_controller.rb", c),
        ];
        let m = cataloged(&src, "app/controllers/stories_controller.rb#StoriesController#show", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(!t.contains("ApplicationRecord#"), "{t}");
        assert!(t.contains("annotate app/controllers/stories_controller.rb#StoriesController#show : creates {json} from {story}"), "{t}");
    }

    // A model's method overriding its association's reader reaches the association with `super`, before a superclass's
    // method of that name, as Rails' generated reader sits between them; on a subclass's object too (`Story < Post`).
    #[test]
    fn super_in_an_association_s_override_reads_the_association() {
        let base = "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\n\n  def comments\n    []\n  end\nend\n";
        let post = "class Post < ApplicationRecord\n  has_many :comments\n\n  def comments\n    super.where(open: true)\n  end\nend\n";
        let story = "class Story < Post\nend\n";
        for model in ["Post", "Story"] {
            let c = format!(
                "class StoriesController < ActionController::Base\n  def show\n    {model}.find(params[:id]).comments.each {{ |c| c.flag }}\n    \
                 head(:ok)\n  end\nend\n"
            );
            let src = [
                ("app/models/application_record.rb", base),
                ("app/models/post.rb", post),
                ("app/models/story.rb", story),
                STORIES[1],
                ("app/controllers/stories_controller.rb", c.as_str()),
            ];
            let m = cataloged(&src, "app/controllers/stories_controller.rb#StoriesController#show", "Client", "");
            let t = m.trace_at(Level::Function).to_string();
            assert!(t.contains("-> app/models/comment.rb#Comment#flag : "), "{model}\n{t}");
            assert!(!t.contains("ApplicationRecord#comments"), "{model}\n{t}");
        }
    }

    // A module's method run on the class itself (`extend`) reaches no association with `super`: readers are the
    // objects'.
    #[test]
    fn super_on_the_class_itself_reads_no_association() {
        let listing = "module Listing\n  def comments\n    super\n  end\nend\n";
        let story = "class Story < ApplicationRecord\n  has_many :comments\n  include Listing\n  extend Listing\nend\n";
        let c = "class StoriesController < ActionController::Base\n  def index\n    render(json: Story.comments)\n  end\nend\n";
        let src = [
            RECORDS[0],
            STORIES[1],
            ("app/models/listing.rb", listing),
            ("app/models/story.rb", story),
            ("app/controllers/stories_controller.rb", c),
        ];
        let m = cataloged(&src, "app/controllers/stories_controller.rb#StoriesController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        let models: BTreeSet<Option<String>> = m.touches().into_iter().filter(|t| t.actor == "Database").map(|t| t.model).collect();
        assert!(!models.contains(&Some("Comment".to_owned())), "{models:?}\n{t}");
        assert!(t.contains("unresolved-call super Listing#comments"), "{t}");
    }

    // A relation written to a field is one still where the field is read (`@orders.each` in another method).
    #[test]
    fn a_relation_in_a_field_hands_on_its_records() {
        let c = "class OrdersController < ActionController::Base\n  def index\n    @orders = Order.where(open: true)\n    settle\n    head(:ok)\n  end\n\n  def settle\n    @orders.each { |o| o.pay }\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(!t.contains("gap "), "{t}");
        let settle = "exchange app/controllers/orders_controller.rb#OrdersController#settle -> app/models/order.rb#Order#pay : ";
        assert!(t.lines().any(|l| l.starts_with(settle)), "{t}");
    }

    // A model's query that hands back a relation (`where`, `all`, a scope, `order`, `limit`) hands back the model's
    // records to come: a call on it is the class's own (a scope, a query asked of the Database, which names the model),
    // what it answers one record with (`first`, `find_by`) is one of the model's objects, and a block that runs over it
    // (`each`, `map`) is yielded them, so what is called on them is the model's.
    #[test]
    fn a_relation_hands_on_its_records() {
        let order = "class Order < ApplicationRecord\n  def pay\n    update(paid: true)\n  end\n\n  def self.open\n    where(open: true)\n  end\nend\n";
        let c = "class OrdersController < ActionController::Base\n  def index\n    Order.where(open: true).each { |o| o.pay }\n    @first = Order.where(open: true).order(:id).first\n    @first.pay\n    Order.open.limit(5).map { |o| o.pay }\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], ("app/models/order.rb", order), ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(!t.contains("gap "), "{t}");
        assert!(m.unknown_calls().is_empty(), "{:?}\n{t}", m.unknown_calls());
        let index = "exchange app/controllers/orders_controller.rb#OrdersController#index -> ";
        let pays: Vec<&str> = t.lines().filter(|l| l.starts_with(&format!("{index}app/models/order.rb#Order#pay : "))).collect();
        assert_eq!(pays.len(), 3, "{t}");
        // A query built on a relation (`limit(5)`) is one relation, made from what it is given: one record at a time.
        assert!(pays.iter().all(|l| !l.contains(", ")), "{t}");
        assert!(t.lines().any(|l| l.starts_with(&format!("{index}app/models/order.rb#Order.open : "))), "{t}");
        let models: Vec<(Option<String>, Option<String>)> =
            m.touches().into_iter().filter(|t| t.actor == "Database").map(|t| (t.function, t.model)).collect();
        assert!(models.iter().all(|(_, model)| model.as_deref() == Some("Order")), "{models:?}\n{t}");
        let functions: BTreeSet<&str> = models.iter().filter_map(|(f, _)| f.as_deref()).collect();
        assert_eq!(functions, BTreeSet::from(["Base.first", "Base.update", "Base.where"]), "{t}");
    }

    // What Ruby's own method over a relation hands back (`OVER`): `find` one of its records, `each` the relation (and
    // `each_with_index` yields the index beside the record), `map` what the block made; a relation's next query is asked with the relation, and a scope that may hand back `nil`
    // still hands back its relation.
    #[test]
    fn a_block_over_a_relation_hands_back_what_its_method_does() {
        let order = "class Order < ApplicationRecord\n  def pay\n    update(paid: true)\n  end\n\n  def self.pick(flag)\n    if flag\n      where(open: true)\n    end\n  end\nend\n";
        let c = "class OrdersController < ActionController::Base\n  def index\n    Order.where(open: true).find { |o| o.paid }.pay\n    Order.where(open: true).each_with_index { |o, i| o.pay }\n    totals = Order.where(open: params[:open]).map { |o| o.total }\n    days = Order.where(day: params[:day])\n    days.first\n    Order.pick(params[:flag]).each { |o| o.pay }\n    render(json: totals)\n  end\nend\n";
        let src = [RECORDS[0], ("app/models/order.rb", order), ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(!t.contains("gap "), "{t}");
        let index = "exchange app/controllers/orders_controller.rb#OrdersController#index -> ";
        let pays = t.lines().filter(|l| l.starts_with(&format!("{index}app/models/order.rb#Order#pay : "))).count();
        assert_eq!(pays, 3, "{t}");
        has(
            &t,
            &[
                "exchange actor:Client -> app/controllers/orders_controller.rb#OrdersController#index : {params} -> {totals}",
                &format!("{index}actor:Database : {{days}} -> {{first()}}"),
            ],
        );
    }

    // A method named as a block (`each(&:pay)`) runs on each of a relation's records, as `{ |o| o.pay }` does; one the
    // model does not define (a column's reader, `map(&:total)`) is a part of the record.
    #[test]
    fn a_symbol_block_over_a_relation_runs_the_model_s_method() {
        let c = "class OrdersController < ActionController::Base\n  def index\n    Order.where(open: true).each(&:pay)\n    totals = Order.where(day: 1).map(&:total)\n    render(json: totals)\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(!t.contains("gap "), "{t}");
        assert!(
            t.contains("exchange app/controllers/orders_controller.rb#OrdersController#index -> app/models/order.rb#Order#pay : "),
            "{t}"
        );
        has(&t, &["exchange actor:Client -> app/controllers/orders_controller.rb#OrdersController#index : ∅ -> {totals}"]);
    }

    // A symbol block the model does not define (`each(&:save)`) is what `o.save` is: the catalog's query, and the
    // model's callbacks around it.
    #[test]
    fn a_symbol_block_the_model_inherits_asks_the_database() {
        let order = "class Order < ApplicationRecord\n  before_save :stamp\n\n  def stamp\n    @stamped = true\n  end\nend\n";
        let c = "class OrdersController < ActionController::Base\n  def index\n    Order.all.each(&:save)\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], ("app/models/order.rb", order), ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        let functions: BTreeSet<Option<String>> = m.touches().into_iter().filter(|t| t.actor == "Database").map(|t| t.function).collect();
        assert!(functions.contains(&Some("Base.save".to_owned())), "{functions:?}\n{t}");
        assert!(t.contains("app/models/order.rb#Order#stamp"), "{t}");
    }

    // A symbol block naming a model's attribute reader (`map(&:note)`) reads the field, as `o.note` does.
    #[test]
    fn a_symbol_block_naming_an_attribute_reads_its_field() {
        let order = "class Order < ApplicationRecord\n  attr_reader :note\nend\n";
        let c = "class OrdersController < ActionController::Base\n  def index\n    notes = Order.all.map(&:note)\n    render(json: notes)\n  end\nend\n";
        let src = [RECORDS[0], ("app/models/order.rb", order), ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(t.contains("-> store:app/models/order.rb#Order#@note : "), "{t}");
    }

    // A symbol block may run on no record at all: what its method sends is not sent on every path, so an action whose
    // relation's records each raise still renders its view.
    #[test]
    fn a_symbol_block_may_run_on_no_record() {
        let order = "class Order < ApplicationRecord\n  def check!\n    raise \"bad\"\n  end\nend\n";
        let c = "class OrdersController < ActionController::Base\n  def index\n    @orders = Order.all\n    @orders.each(&:check!)\n  end\nend\n";
        let src = [RECORDS[0], ("app/models/order.rb", order), ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        has(&t, &["exchange actor:Client -> app/controllers/orders_controller.rb#OrdersController#index : ∅ -> {orders}"]);
    }

    // The Array `select` or `map` hands back is a datum of its own: a change to it is not a change to the relation's
    // field.
    #[test]
    fn a_relation_s_selected_array_is_its_own() {
        let c = "class OrdersController < ActionController::Base\n  def index\n    @orders = Order.where(open: true)\n    selected = @orders.select { |o| o.paid }\n    selected << params[:extra]\n    shown = @orders.map { |o| o }\n    shown << params[:more]\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(!t.lines().any(|l| l.contains("#@orders : {extra?}") || l.contains("#@orders : {more?}")), "{t}");
    }

    // A block Ruby's own method runs over a model's records, on the class (`Order.select { … }`), asks for every record
    // and hands back an Array: its `first` asks no one.
    #[test]
    fn a_block_over_the_model_s_records_hands_back_an_array() {
        let c = "class OrdersController < ActionController::Base\n  def index\n    @first = Order.select { |o| o.paid }.first\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        let functions: Vec<Option<String>> = m.touches().into_iter().filter(|t| t.actor == "Database").map(|t| t.function).collect();
        assert_eq!(functions, vec![Some("Base.select".to_owned())], "{t}");
    }

    // A method named as a block (`each(&:pay)`) is given no block of its own: a `yield` in it yields nothing.
    #[test]
    fn a_symbol_block_s_method_is_given_no_block() {
        let order = "class Order < ApplicationRecord\n  def pay\n    yield\n    update(paid: true)\n  end\nend\n";
        let c = "class OrdersController < ActionController::Base\n  def index\n    Order.all.each(&:pay)\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], ("app/models/order.rb", order), ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(!t.contains("gap "), "{t}");
        assert!(t.contains("-> app/models/order.rb#Order#pay : "), "{t}");
    }

    // A method named as a block and defined in two files is an `unresolved-call` gap, as `o.pay` is.
    #[test]
    fn a_symbol_block_s_method_in_two_files_is_a_gap() {
        let model = "class Order < ApplicationRecord\n  def pay\n    1\n  end\nend\n";
        let reopened = "class Order\n  def pay\n    2\n  end\nend\n";
        let c = "class OrdersController < ActionController::Base\n  def index\n    Order.all.each(&:pay)\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], ("app/models/order.rb", model), ("lib/order_pay.rb", reopened), ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(t.contains("unresolved-call Order#pay is defined in 2 files"), "{t}");
    }

    // The records `select` keeps are made from what its block decided with, and the Array it hands back is Ruby's own,
    // so a method the code adds to `Array` runs on it.
    #[test]
    fn a_relation_s_array_is_ruby_s_own_and_kept_by_its_block() {
        let ext = "class Array\n  def keep_in(store)\n    @kept = store\n  end\nend\n";
        let c = "class OrdersController < ActionController::Base\n  def index\n    kept = Order.all.select { |o| o.paid == params[:paid] }\n    Order.all.map { |o| o }.keep_in(params[:store])\n    render(json: kept)\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("lib/array_ext.rb", ext), ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(t.contains("-> lib/array_ext.rb#Array#keep_in : "), "{t}");
        let kept = t.lines().find(|l| l.contains(": creates {kept} from {")).unwrap_or_default();
        assert!(kept.contains("paid"), "{t}");
    }

    // An Array a block over a relation hands back keeps its class through a field: the method the code adds to
    // Array runs on it, as it does on an Array literal in a field.
    #[test]
    fn a_relation_s_array_in_a_field_runs_what_the_code_adds_to_array() {
        let ext = "class Array\n  def keep_in(store)\n    @kept = store\n  end\nend\n";
        let c = "class OrdersController < ActionController::Base\n  def index\n    @items = Order.all.map { |o| o }\n    @items.keep_in(params[:store])\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("lib/array_ext.rb", ext), ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(t.contains("-> lib/array_ext.rb#Array#keep_in : "), "{t}");
        assert!(!t.contains("dynamic-dispatch @items.keep_in"), "{t}");
    }

    // A copy of a value of Ruby's own class the code does not reopen (`"none".dup`) gives a field no class: the one
    // class of the code's its other writes give still answers its methods.
    #[test]
    fn a_field_s_ruby_value_leaves_its_one_class() {
        let money = "class Money\n  def initialize(cents)\n    @cents = cents\n  end\n\n  def format\n    @cents\n  end\nend\n";
        let cart =
            "class Cart\n  def set(cents)\n    @price = \"none\".dup\n    @price = Money.new(cents)\n    @price.format\n  end\nend\n";
        let src = [("lib/money.rb", money), ("lib/cart.rb", cart)];
        let m = cataloged(&src, "lib/cart.rb#Cart#set", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(t.contains("-> lib/money.rb#Money#format : "), "{t}");
    }

    // A local holding a field's Array of Ruby's own changes it in place, the code reopening `Array` or not.
    #[test]
    fn a_local_holding_a_field_s_array_changes_it() {
        let ext = "class Array\n  def keep_in(store)\n    @kept = store\n  end\nend\n";
        let c = "class OrdersController < ActionController::Base\n  def index\n    @items = Order.all.map { |o| o }\n    items = @items\n    items << params[:extra]\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("lib/array_ext.rb", ext), ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(t.contains("-> store:app/controllers/orders_controller.rb#OrdersController#@items : {extra?} -> ∅"), "{t}");
    }

    // A field only ever written an Array of Ruby's own is one when read: Ruby's `first` answers, whatever class of the
    // code defines one, until something else is written to it.
    #[test]
    fn a_field_s_array_of_ruby_s_own_is_one_when_read() {
        let deck = "class Deck\n  def first\n    1\n  end\nend\n";
        let body = |then: &str| {
            format!(
                "class OrdersController < ActionController::Base\n  def index\n    @items = Order.all.map {{ |o| o }}\n{then}    @items.first\n    head(:ok)\n  end\nend\n"
            )
        };
        let trace = |c: &str| {
            let src = [RECORDS[0], RECORDS[1], ("lib/deck.rb", deck), ("app/controllers/orders_controller.rb", c)];
            let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
            m.trace_at(Level::Function).to_string()
        };
        let only = trace(&body(""));
        assert!(!only.contains("dynamic-dispatch @items.first"), "{only}");
        let other = trace(&body("    @items.first\n    @items = params[:items]\n"));
        assert!(other.contains("dynamic-dispatch @items.first"), "{other}");
    }

    // A field once given something other than a relation (`params[:items]`) may hold that instead: its elements are of
    // no known class.
    #[test]
    fn a_field_given_other_data_is_no_longer_only_a_relation() {
        let c = "class OrdersController < ActionController::Base\n  def index\n    @orders = Order.where(open: true)\n    @orders = params[:items]\n    settle\n    head(:ok)\n  end\n\n  def settle\n    @orders.each { |o| o.pay }\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(!t.contains("app/models/order.rb#Order#pay"), "{t}");
        assert!(t.contains("dynamic-dispatch o.pay"), "{t}");
    }

    // Only an Active Record model's `where` and `all` hand back a relation: a class another catalog entry answers for
    // is answered with one of its objects, whose methods run.
    #[test]
    fn a_non_model_s_where_answers_one_of_its_objects() {
        let remote = "class Remote < Api::Base\n  def fetch\n    42\n  end\nend\n";
        let job = "class SyncJob\n  def perform\n    Remote.where(id: 1).fetch\n  end\nend\n";
        let src = [("app/models/remote.rb", remote), ("app/jobs/sync_job.rb", job)];
        let entries = "[[exchange]]\nmodule = \"Api\"\nfunction = \"Base.where\"\nactor = \"Server\"\n";
        let m = cataloged(&src, "app/jobs/sync_job.rb#SyncJob#perform", "Queue", entries);
        let t = m.trace_at(Level::Function).to_string();
        assert!(t.contains("exchange app/jobs/sync_job.rb#SyncJob#perform -> app/models/remote.rb#Remote#fetch : "), "{t}");
    }

    // `tap` hands its block the relation and hands it back, and `dup` copies it: the copy is the model's relation too.
    #[test]
    fn tap_and_dup_keep_a_relation() {
        let c = "class OrdersController < ActionController::Base\n  def index\n    Order.where(open: true).tap { |r| r.each { |o| o.pay } }\n    Order.where(open: true).dup.each { |o| o.pay }\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(!t.contains("gap "), "{t}");
        let index = "exchange app/controllers/orders_controller.rb#OrdersController#index -> app/models/order.rb#Order#pay : ";
        assert_eq!(t.lines().filter(|l| l.starts_with(index)).count(), 2, "{t}");
    }

    // A scope named as Ruby's own method is (`def self.freeze`) is the one a relation runs.
    #[test]
    fn a_model_s_own_method_wins_over_ruby_s_on_a_relation() {
        let order = "class Order < ApplicationRecord\n  def self.freeze\n    where(frozen: true)\n  end\nend\n";
        let c =
            "class OrdersController < ActionController::Base\n  def index\n    Order.where(open: true).freeze\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], ("app/models/order.rb", order), ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        assert!(
            t.contains("exchange app/controllers/orders_controller.rb#OrdersController#index -> app/models/order.rb#Order.freeze : "),
            "{t}"
        );
    }

    // A query that starts a relation on the model (`Order.order(…)`) asks the Database for its records, as `where` does;
    // one chained on a relation asks nothing new.
    #[test]
    fn a_fluent_query_on_the_model_asks_the_database() {
        let c = "class OrdersController < ActionController::Base\n  def index\n    ids = Order.order(params[:sort]).map { |o| o.id }\n    render(json: ids)\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        let asks: Vec<(Option<String>, Option<String>)> =
            m.touches().into_iter().filter(|t| t.actor == "Database").map(|t| (t.function, t.model)).collect();
        assert_eq!(asks, vec![(Some("Base.order".to_owned()), Some("Order".to_owned()))], "{t}");
    }

    // With a block, `select` and `map` hand back an Array, not a relation: its `first` is Ruby's own, asked of no one.
    #[test]
    fn a_block_s_array_over_a_relation_is_not_a_relation() {
        let c = "class OrdersController < ActionController::Base\n  def index\n    @a = Order.where(open: true).select { |o| o.paid }.first\n    @b = Order.where(open: true).map { |o| o }.first\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#index", "Client", "");
        let t = m.trace_at(Level::Function).to_string();
        let functions: BTreeSet<Option<String>> = m.touches().into_iter().filter(|t| t.actor == "Database").map(|t| t.function).collect();
        assert_eq!(functions, BTreeSet::from([Some("Base.where".to_owned())]), "{t}");
    }

    // Rule 6.7: a model's query and its saves are asked of the Database, keyed by the outside class its class comes
    // from (`ActiveRecord` / `Base.find`), through the code's own superclass, on the class, an object and `self`.
    #[test]
    fn a_model_s_queries_and_saves_ask_the_database() {
        let checkout = "class Checkout\n  def self.run(id, note)\n    order = Order.find(id)\n    order.update(note: note)\n    order.pay\n    Order.new(note: note).pay\n    order\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("app/services/checkout.rb", checkout)];
        let m = cataloged(&src, "app/services/checkout.rb#Checkout.run", "Host", "");
        let t = m.trace_at(Level::Function).to_string();
        has(
            &t,
            &[
                "actor Database : answers Base.find",
                "actor Database : answers Base.update",
                "exchange app/services/checkout.rb#Checkout.run -> actor:Database : {id} -> {order}",
                "exchange app/services/checkout.rb#Checkout.run -> actor:Database : {note, order} -> {update()}",
                // One call reached by two call paths is one line (Rule 1.19).
                "exchange app/models/order.rb#Order#pay -> actor:Database : {Order.new(), order, paid} -> {update()}",
                "exchange app/services/checkout.rb#Checkout.run -> app/models/order.rb#Order#pay : {order} -> {update()}",
            ],
        );
        let hits: Vec<(&str, &str, &str)> =
            m.catalog_hits().iter().map(|h| (h.kind.as_str(), h.module.as_str(), h.function.as_str())).collect();
        assert!(hits.contains(&("exchange", "ActiveRecord", "Base.find")), "{hits:?}");
        // A column's reader is the model's own: not something for a person to teach.
        assert!(m.unknown_calls().is_empty(), "{:?}", m.unknown_calls());
    }

    // Rule 6.3: what an action hands `render` is delivered to the Client, through every caller, and `params` is
    // what the Client gives.
    #[test]
    fn an_action_renders_to_the_client_what_it_makes_of_its_params() {
        let base = (
            "app/controllers/application_controller.rb",
            "class ApplicationController < ActionController::Base\n  private\n\n  def show_json(x)\n    render json: x\n  end\nend\n",
        );
        let orders = "class OrdersController < ApplicationController\n  def show\n    order = Order.find(params[:id])\n    show_json(order)\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], base, ("app/controllers/orders_controller.rb", orders)];
        let t = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#show", "Client", "")
            .trace_at(Level::Function)
            .to_string();
        has(
            &t,
            &[
                "exchange app/controllers/orders_controller.rb#OrdersController#show -> actor:Database : {id?} -> {order}",
                "annotate app/controllers/application_controller.rb#ApplicationController#show_json : delivers {order}",
                "exchange app/controllers/orders_controller.rb#OrdersController#show -> app/controllers/application_controller.rb#ApplicationController#show_json : {order} -> {order}",
                "exchange actor:Client -> app/controllers/orders_controller.rb#OrdersController#show : {params} -> {order}",
            ],
        );
        assert!(!t.contains("answers Base.params"), "the action asks the Client for its params:\n{t}");
    }

    // A model's call to the Database names the model (design: System view): its class's own (`Order.find`), one of
    // its objects' (`order.save`), or one with no receiver in the model's own methods (`update` in `Order#pay`).
    #[test]
    fn a_database_call_names_its_model() {
        let c = "class OrdersController < ActionController::Base\n  def create\n    order = Order.find(params[:id])\n    order.pay\n    order.save\n    Admin::Audit.create(what: :paid)\n    head(:ok)\n  end\nend\n";
        let audit = ("app/models/admin/audit.rb", "module Admin\n  class Audit < ApplicationRecord\n  end\nend\n");
        let src = [RECORDS[0], RECORDS[1], audit, ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#create", "Client", "");
        let models: Vec<(Option<String>, Option<String>)> =
            m.touches().into_iter().filter(|t| t.actor == "Database").map(|t| (t.function, t.model)).collect();
        let named = |f: &str, t: &str| (Some(f.to_owned()), Some(t.to_owned()));
        assert_eq!(
            models,
            [named("Base.find", "Order"), named("Base.update", "Order"), named("Base.save", "Order"), named("Base.create", "Admin::Audit")],
            "{}",
            m.trace_at(Level::Function)
        );
        // A sink a project's catalog adds for a model (`Order.import(rows)`) names it too.
        let c =
            "class OrdersController < ActionController::Base\n  def create\n    Order.import(params[:rows])\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("app/controllers/orders_controller.rb", c)];
        let sink = "[[sink]]\nmodule = \"ActiveRecord\"\nfunction = \"Base.import\"\npayload = 0\nactor = \"Database\"\n";
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#create", "Client", sink);
        let models: Vec<Option<String>> = m.touches().into_iter().filter(|t| t.actor == "Database").map(|t| t.model).collect();
        assert_eq!(models, [Some("Order".to_owned())], "{}", m.trace_at(Level::Function));
        // A concern's call runs on the model that includes it: `Payable#settle` saving an `Order` writes orders.
        let payable = ("app/models/concerns/payable.rb", "module Payable\n  def settle\n    update(settled: true)\n  end\nend\n");
        let order = ("app/models/order.rb", "class Order < ApplicationRecord\n  include Payable\nend\n");
        let c = "class OrdersController < ActionController::Base\n  def create\n    Order.new.settle\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], payable, order, ("app/controllers/orders_controller.rb", c)];
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#create", "Client", "");
        let models: Vec<Option<String>> = m.touches().into_iter().filter(|t| t.actor == "Database").map(|t| t.model).collect();
        assert_eq!(models, [Some("Order".to_owned())], "{}", m.trace_at(Level::Function));
        // Only the Database has tables: an ActiveRecord call a project sends to another actor names no model.
        let c = "class OrdersController < ActionController::Base\n  def create\n    Order.reindex(params[:id])\n    Order.broadcast(params[:id])\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("app/controllers/orders_controller.rb", c)];
        let entries = "[[exchange]]\nmodule = \"ActiveRecord\"\nfunction = \"Base.reindex\"\nactor = \"Search\"\n\n\
                       [[sink]]\nmodule = \"ActiveRecord\"\nfunction = \"Base.broadcast\"\npayload = 0\nactor = \"Cable\"\n";
        let m = cataloged(&src, "app/controllers/orders_controller.rb#OrdersController#create", "Client", entries);
        let models: Vec<(String, Option<String>)> =
            m.touches().into_iter().filter(|t| t.actor != "Client").map(|t| (t.actor, t.model)).collect();
        assert_eq!(models, [("Search".to_owned(), None), ("Cable".to_owned(), None)], "{}", m.trace_at(Level::Function));
    }

    // Rule 6.8: a job enqueued is handed to the Queue, by ActiveJob or Sidekiq.
    #[test]
    fn an_enqueued_job_goes_to_the_queue() {
        let jobs = [
            ("app/jobs/application_job.rb", "class ApplicationJob < ActiveJob::Base\nend\n"),
            ("app/jobs/receipt_job.rb", "class ReceiptJob < ApplicationJob\n  def perform(id); end\nend\n"),
            ("app/workers/mail_worker.rb", "class MailWorker\n  include Sidekiq::Job\n\n  def perform(id); end\nend\n"),
            (
                "app/services/pay.rb",
                "class Pay\n  def self.run(id)\n    ReceiptJob.perform_later(id)\n    MailWorker.perform_async(id)\n  end\nend\n",
            ),
        ];
        let t = cataloged(&jobs, "app/services/pay.rb#Pay.run", "Host", "").trace_at(Level::Function).to_string();
        has(
            &t,
            &[
                "actor Queue : receives Base.perform_later",
                "actor Queue : receives Job.perform_async",
                "annotate app/services/pay.rb#Pay.run : delivers {id}",
                "exchange app/services/pay.rb#Pay.run -> actor:Queue : {id} -> ∅",
            ],
        );
    }

    // Rule 6.7: an outside constant keys its calls by its path (`Net` / `HTTP.get`), and an object `new` makes of it
    // by its class's (`Faraday.new(…).post` is `Faraday` / `post`).
    #[test]
    fn calls_on_an_outside_constant_and_its_objects_reach_the_catalog() {
        let src = [(
            "lib/fetch.rb",
            "class Fetch\n  def self.run(uri, body)\n    page = Net::HTTP.get(uri)\n    conn = Faraday.new(url: uri)\n    conn.post(\"/x\", body)\n    puts(page)\n  end\nend\n",
        )];
        let t = cataloged(&src, "lib/fetch.rb#Fetch.run", "Host", "").trace_at(Level::Function).to_string();
        has(
            &t,
            &[
                "actor Server : answers HTTP.get",
                "actor Server : answers post",
                "actor Terminal : receives puts",
                "exchange lib/fetch.rb#Fetch.run -> actor:Server : {uri} -> {page}",
                "exchange lib/fetch.rb#Fetch.run -> actor:Server : {\"/x\", body, conn} -> {post()}",
                "exchange lib/fetch.rb#Fetch.run -> actor:Terminal : {page} -> ∅",
            ],
        );
    }

    // Rule 1.6: an outside call no entry covers is listed with its keys, narrowest first, unless the catalog
    // dismisses it, it is Ruby's own, or an entry goes on from it (`Rails.logger` before `.info`).
    #[test]
    fn an_outside_call_no_entry_covers_is_listed() {
        let src = [(
            "lib/charge.rb",
            "class Charge\n  LIMIT = 3\n\n  def self.run(amount)\n    LIMIT.clamp(1, amount)\n    Stripe::Charge.create(amount: amount)\n    Rails.logger.info(amount)\n    Statsd.increment(\"charge\")\n    Time.now\n    [amount].map { |a| a }\n  end\nend\n",
        )];
        let taught = "[[sink]]\nmodule = \"Rails\"\nfunction = \"logger.info\"\npayload = 0\nactor = \"Log\"\n\n[[ignore]]\nmodule = \"Statsd\"\nfunction = \"increment\"\n";
        let m = cataloged(&src, "lib/charge.rb#Charge.run", "Host", taught);
        let listed: Vec<(&str, Vec<String>)> = m
            .unknown_calls()
            .iter()
            .map(|u| (u.site.as_str(), u.keys.iter().map(|k| format!("{}.{}", k.module, k.function)).collect()))
            .collect();
        assert_eq!(listed, [("lib/charge.rb:6", vec!["Stripe.Charge.create".to_owned(), "Stripe.Charge.*".to_owned()])]);
        assert_eq!(m.unknown_calls()[0].callee, "Stripe::Charge.create");
        let t = m.trace_at(Level::Function).to_string();
        has(&t, &["actor Log : receives logger.info", "exchange lib/charge.rb#Charge.run -> actor:Log : {amount} -> ∅"]);
        assert!(m.catalog_hits().iter().any(|h| h.kind == "ignore" && h.module == "Statsd"), "{:?}", m.catalog_hits());
    }

    // Rule 6.12: a fluent entry hands back its receiver with what it was given, still keyed, so the call after it
    // reaches the catalog. `tap` hands back the receiver itself.
    #[test]
    fn a_fluent_call_keeps_its_receiver_keyed() {
        let src = [(
            "lib/fetch.rb",
            "class Fetch\n  def self.run(uri, token)\n    conn = Faraday.new(url: uri)\n    conn.authorize(token).tap { |c| c }.get(\"/x\")\n  end\nend\n",
        )];
        let taught = "[[fluent]]\nmodule = \"Faraday\"\nfunction = \"authorize\"\n";
        let m = cataloged(&src, "lib/fetch.rb#Fetch.run", "Host", taught);
        let t = m.trace_at(Level::Function).to_string();
        has(&t, &["exchange lib/fetch.rb#Fetch.run -> actor:Server : {\"/x\", conn, token} -> {get()}"]);
        assert!(m.catalog_hits().iter().any(|h| h.kind == "fluent" && h.function == "authorize"), "{:?}", m.catalog_hits());
        assert!(m.unknown_calls().is_empty(), "{:?}", m.unknown_calls());
    }

    // Rule 5.2: what an outside call hands back is still changed in place by Ruby's own mutators, and copied by `dup`,
    // when no catalog entry covers the call.
    #[test]
    fn ruby_s_own_mutators_change_what_an_outside_call_hands_back() {
        let svc = "class Svc\n  def self.run(body, x, y)\n    data = JSON.parse(body)\n    data[\"seen\"] = x\n    list = Redis.new.lrange(\"k\", 0, -1).dup\n    list << y\n    [data, list]\n  end\nend\n";
        let src = [("lib/svc.rb", svc)];
        let t = cataloged(&src, "lib/svc.rb#Svc.run", "Host", "").trace_at(Level::Function).to_string();
        has(&t, &["annotate lib/svc.rb#Svc.run : creates {_} from {body, x, y}"]);
    }

    // A library method named like one of Ruby's mutators (`delete`) changes what it is called on as Ruby's would, and is
    // still listed for a person to teach; one on what Ruby's own library handed back (`JSON.parse`) is not, nor is a
    // copy (`dup`), which is never a library's request.
    #[test]
    fn a_library_method_named_like_a_mutator_is_still_listed() {
        let cancel = "class Cancel\n  def self.run(id, s)\n    Stripe::Subscription.retrieve(id).delete\n    Stripe::Subscription.retrieve(s).dup\n    JSON.parse(s).delete(\"k\")\n  end\nend\n";
        let m = cataloged(&[("lib/cancel.rb", cancel)], "lib/cancel.rb#Cancel.run", "Host", "");
        let keys: Vec<String> =
            m.unknown_calls().iter().filter_map(|u| u.keys.first()).map(|k| format!("{}.{}", k.module, k.function)).collect();
        assert_eq!(
            keys,
            ["Stripe.Subscription.retrieve", "Stripe.Subscription.retrieve.delete", "Stripe.Subscription.retrieve"],
            "{:?}",
            m.unknown_calls()
        );
    }

    // Design: System view. A job enqueued by its class goes to the queue named for the class, and the job's `perform`
    // runs from it, a namespaced class's by its full name.
    #[test]
    fn a_job_s_queue_is_named_for_its_class_on_both_sides() {
        let worker =
            ("app/workers/mail_worker.rb", "module Mail\n  class Worker\n    include Sidekiq::Job\n    def perform(to); end\n  end\nend\n");
        let signup = ("app/services/signup.rb", "class Signup\n  def self.run(to)\n    Mail::Worker.perform_async(to)\n  end\nend\n");
        let src = [worker, signup];
        let queues = |e: &str, actor: &str| -> Vec<(bool, Option<String>)> {
            let m = cataloged(&src, e, actor, "");
            m.touches().into_iter().filter(|t| t.actor == "Queue").map(|t| (t.from_actor, t.target)).collect()
        };
        assert_eq!(queues("app/services/signup.rb#Signup.run", "Host"), [(false, Some("mail-worker".to_owned()))]);
        assert_eq!(queues("app/workers/mail_worker.rb#Mail::Worker#perform", "Queue"), [(true, Some("mail-worker".to_owned()))]);
    }

    // A job whose `perform` it inherits goes to the queue of the class that defines it: that `perform` is what runs it,
    // and the use case suggest offers for it.
    #[test]
    fn a_job_that_inherits_its_perform_goes_to_the_queue_its_perform_runs_from() {
        let base = ("app/jobs/base_job.rb", "class BaseJob < ActiveJob::Base\n  def perform(id); end\nend\n");
        let receipt = ("app/jobs/receipt_job.rb", "class ReceiptJob < BaseJob\nend\n");
        let order = ("app/models/order.rb", "class Order\n  def self.place(id)\n    ReceiptJob.perform_later(id)\n  end\nend\n");
        let src = [base, receipt, order];
        let queues = |e: &str, actor: &str| -> Vec<(bool, Option<String>)> {
            let m = cataloged(&src, e, actor, "");
            m.touches().into_iter().filter(|t| t.actor == "Queue").map(|t| (t.from_actor, t.target)).collect()
        };
        assert_eq!(queues("app/models/order.rb#Order.place", "Host"), [(false, Some("base-job".to_owned()))]);
        assert_eq!(queues("app/jobs/base_job.rb#BaseJob#perform", "Queue"), [(true, Some("base-job".to_owned()))]);
    }

    // A job configured before it is enqueued (`set(wait: …)`) is still the class, so it goes to its queue.
    #[test]
    fn a_job_set_up_before_it_is_enqueued_goes_to_its_queue() {
        let base = ("app/jobs/application_job.rb", "class ApplicationJob < ActiveJob::Base\nend\n");
        let mention = ("app/jobs/mention_job.rb", "class MentionJob < ApplicationJob\n  def perform(story); end\nend\n");
        let worker = ("app/workers/mail_worker.rb", "class MailWorker\n  include Sidekiq::Job\n  def perform(to); end\nend\n");
        let post = "class Post\n  def self.publish(story, to)\n    MentionJob.set(wait: 300).perform_later(story)\n    MailWorker.set(queue: \"low\").perform_async(to)\n  end\nend\n";
        let src = [base, mention, worker, ("app/models/post.rb", post)];
        let m = cataloged(&src, "app/models/post.rb#Post.publish", "Host", "");
        let queues: Vec<Option<String>> = m.touches().into_iter().filter(|t| t.actor == "Queue").map(|t| t.target).collect();
        assert_eq!(queues, [Some("mention-job".to_owned()), Some("mail-worker".to_owned())]);
        let t = m.trace_at(Level::Function).to_string();
        has(&t, &["annotate app/models/post.rb#Post.publish : delivers {story, to}"]);
    }

    // Rails sends what an action renders or redirects to, not what the action returns: the Client gets back only what
    // it delivered.
    #[test]
    fn the_client_gets_nothing_an_action_returns() {
        let base = ("app/controllers/application_controller.rb", "class ApplicationController < ActionController::Base\nend\n");
        let posts = "class PostsController < ApplicationController\n  def create\n    Post.transaction do\n      redirect_to \"/posts\"\n    end\n  end\n\n  def show\n    head 204\n    params[:id]\n  end\nend\n";
        let src = [
            RECORDS[0],
            ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"),
            base,
            ("app/controllers/posts_controller.rb", posts),
        ];
        let got = |e: &str| -> String {
            let t = cataloged(&src, e, "Client", "").trace_at(Level::Function).to_string();
            let entry = format!("exchange actor:Client -> {e} : ");
            t.lines().find_map(|l| l.strip_prefix(entry.as_str())).unwrap_or_else(|| panic!("no entry line in\n{t}")).to_owned()
        };
        assert_eq!(got("app/controllers/posts_controller.rb#PostsController#create"), "∅ -> {\"/posts\"}");
        assert_eq!(got("app/controllers/posts_controller.rb#PostsController#show"), "{params} -> {204}");
    }

    // Rails runs a controller's filters around its action, in the action's frame: a concern's `included` filter, the
    // class's own, a block filter, and after filters; `only:`, `except:` and `skip_` decide which run.
    #[test]
    fn a_controller_s_filters_run_around_its_action() {
        let auth = (
            "app/controllers/concerns/auth.rb",
            "module Auth\n  extend ActiveSupport::Concern\n\n  included do\n    before_action :authenticate\n  end\n\n  def authenticate\n    @user = User.find_by(token: params[:token])\n  end\nend\n",
        );
        let base = (
            "app/controllers/application_controller.rb",
            "class ApplicationController < ActionController::Base\n  include Auth\n  after_action :track\n  before_action :require_login\n  before_action do\n    @seen = true\n  end\n\n  def track\n    puts(@user, params[:id])\n  end\n\n  def require_login\n    path = \"/login\"\n    redirect_to(path) unless @user\n    path\n  end\nend\n",
        );
        let posts = "class PostsController < ApplicationController\n  before_action :find_post, only: [:show]\n  after_action :echo, only: [:show]\n  skip_before_action :authenticate, only: :index\n  before_action do\n    @page = params[:page]\n  end\n\n  def create\n    Post.create(author: @user, page: @page)\n  end\n\n  def index\n    head 200\n  end\n\n  def show\n    render(json: @post)\n  end\n\n  def find_post\n    @post = Post.find(params[:id])\n  end\n\n  def echo\n    @post\n  end\nend\n";
        let src = [
            RECORDS[0],
            ("app/models/user.rb", "class User < ApplicationRecord\nend\n"),
            ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"),
            auth,
            base,
            ("app/controllers/posts_controller.rb", posts),
        ];
        let trace = |action: &str| {
            cataloged(&src, &format!("app/controllers/posts_controller.rb#PostsController#{action}"), "Client", "")
                .trace_at(Level::Function)
                .to_string()
        };
        let create = trace("create");
        let c = "app/controllers/posts_controller.rb#PostsController";
        has(
            &create,
            &[
                &format!("exchange {c}#create -> app/controllers/concerns/auth.rb#Auth#authenticate : {{params}} -> ∅"),
                &format!("exchange app/controllers/concerns/auth.rb#Auth#authenticate -> store:{c}#@user : {{find_by()}} -> ∅"),
                &format!("exchange {c}#create -> store:{c}#@user : ∅ -> {{user}}"),
                &format!("exchange {c}#create -> store:{c}#@page : {{page?}} -> ∅"),
                &format!("exchange {c}#create -> app/controllers/application_controller.rb#ApplicationController#track : {{params}} -> ∅"),
                // What a filter returns is dropped, but what it redirects to is the Client's.
                &format!(
                    "exchange {c}#create -> app/controllers/application_controller.rb#ApplicationController#require_login : ∅ -> {{path}}"
                ),
                // A block filter written in another file is not run, and says so.
                &format!("gap {c}#create : unresolved-call ApplicationController before_action block not run"),
            ],
        );
        assert!(!create.contains("#find_post"), "find_post runs only for show:\n{create}");
        let index = trace("index");
        assert!(!index.contains("#authenticate"), "index skips authenticate:\n{index}");
        assert!(index.contains("ApplicationController#track"), "{index}");
        let show = trace("show");
        assert!(show.contains(&format!("{c}#show -> {c}#find_post")), "show runs find_post");
        // `echo` returns the post the action rendered: it delivered nothing itself, so it hands back nothing.
        has(&show, &[&format!("exchange {c}#show -> {c}#echo : ∅ -> ∅")]);
    }

    // An action that renders nothing itself renders its view, which Rails hands the controller's instance variables:
    // the Client gets each one the action and its filters wrote. One that renders, redirects or sends, here or in a
    // helper it calls, gets only that; a filter's redirect is not the action's own.
    #[test]
    fn an_action_that_renders_nothing_renders_its_view() {
        let base = "class ApplicationController < ActionController::Base\n  before_action :require_login\n  after_action :track\n\n  def require_login\n    redirect_to(\"/login\") unless @user\n  end\n\n  def track\n    puts(@post)\n    @tracked = [@post]\n  end\nend\n";
        let posts = "class PostsController < ApplicationController\n  before_action :find_post\n\n  def show\n    @comments = Comment.where(post: @post)\n  end\n\n  def destroy\n    @post.destroy\n    go_home\n  end\n\n  def find_post\n    @post = Post.find(params[:id])\n  end\n\n  def go_home\n    redirect_to(\"/\")\n  end\nend\n";
        let src = [
            RECORDS[0],
            ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"),
            ("app/models/comment.rb", "class Comment < ApplicationRecord\nend\n"),
            ("app/controllers/application_controller.rb", base),
            ("app/controllers/posts_controller.rb", posts),
        ];
        let c = "app/controllers/posts_controller.rb#PostsController";
        let trace = |action: &str| cataloged(&src, &format!("{c}#{action}"), "Client", "").trace_at(Level::Function).to_string();
        let show = trace("show");
        has(
            &show,
            &[
                &format!("exchange actor:Client -> {c}#show : {{params}} -> {{\"/login\", comments, post}}"),
                &format!("exchange {c}#show -> store:{c}#@comments : ∅ -> {{comments}}"),
                &format!("exchange {c}#show -> store:{c}#@post : ∅ -> {{post}}"),
                &format!("annotate {c}#show : delivers {{comments, post}}"),
            ],
        );
        // The view renders before the after filters run.
        assert!(
            show.contains(&format!("exchange {c}#show -> app/controllers/application_controller.rb#ApplicationController#track")),
            "{show}"
        );
        assert!(!show.contains(&format!("show -> store:{c}#@tracked")), "an after filter's field is rendered:\n{show}");
        let destroy = trace("destroy");
        has(&destroy, &[&format!("exchange actor:Client -> {c}#destroy : {{params}} -> {{\"/\", \"/login\"}}")]);
        // Not an action: a job's `perform` renders nothing.
        let job = ("app/jobs/sync_job.rb", "class SyncJob < ActiveJob::Base\n  def perform(id)\n    @post = Post.find(id)\n  end\nend\n");
        let src = [RECORDS[0], ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"), job];
        let t = cataloged(&src, "app/jobs/sync_job.rb#SyncJob#perform", "Queue", "").trace_at(Level::Function).to_string();
        has(&t, &["exchange actor:Queue -> app/jobs/sync_job.rb#SyncJob#perform : {id} -> {find()}"]);
    }

    // A request's `params` are what the Client gives the action: one datum, read by the action, its filters and its
    // helpers, each handed it by the box that calls it, not asked of the Client. A key read from it is that key's part.
    // An action that reads none is given none.
    #[test]
    fn the_client_gives_an_action_its_params() {
        let posts = "class PostsController < ActionController::Base\n  before_action :find_post, only: :show\n\n  def show\n    page = params.fetch(:page)\n    render(json: [@post, page])\n  end\n\n  def index\n    render(json: Post.all)\n  end\n\n  def find_post\n    @post = Post.find(post_id)\n  end\n\n  def post_id\n    params[:id]\n  end\nend\n";
        let src =
            [RECORDS[0], ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"), ("app/controllers/posts_controller.rb", posts)];
        let c = "app/controllers/posts_controller.rb#PostsController";
        let trace = |action: &str| cataloged(&src, &format!("{c}#{action}"), "Client", "").trace_at(Level::Function).to_string();
        let show = trace("show");
        // A key bound from it is its part too: what the action renders is made from it.
        has(
            &show,
            &[
                &format!("exchange actor:Client -> {c}#show : {{params}} -> {{json}}"),
                &format!("annotate {c}#show : creates {{json}} from {{page, post}}"),
                "part page of params",
            ],
        );
        has(
            &show,
            &[
                &format!("exchange {c}#show -> {c}#find_post : {{params}} -> ∅"),
                &format!("exchange {c}#find_post -> {c}#post_id : {{params}} -> {{id?}}"),
                // A key read from `params`, bound or not, is that key's part.
                &format!("exchange {c}#find_post -> actor:Database : {{id?}} -> {{find()}}"),
            ],
        );
        assert!(!show.contains("-> actor:Client :"), "the action asks the Client:\n{show}");
        let index = trace("index");
        assert!(index.lines().any(|l| l.starts_with(&format!("exchange actor:Client -> {c}#index : ∅ -> "))), "{index}");
    }

    // A key of a key of `params` is a part of that part (`params[:post][:title]`, `params.dig(:post, :title)`).
    // Strong parameters name the same parts: `require(:post)` and `expect(post: [...])` are part `post`, and what
    // `permit` makes is a copy, whose keys are still the request's parts (`post_params.fetch(:body)`) but whose changes
    // change no request.
    #[test]
    fn a_key_of_a_key_of_params_is_its_part() {
        let posts = "class PostsController < ActionController::Base\n  def create\n    Post.create(post_params)\n    Tag.find_by(name: params[:post][:tag])\n    Post.where(title: params.dig(:post, :title))\n    Post.where(body: post_params.fetch(:body))\n    Post.where(kind: params.expect(kind: [:name])[:name])\n    head(:ok)\n  end\n\n  def post_params\n    params.require(:post).permit(:title, :body)\n  end\nend\n";
        let src = [
            RECORDS[0],
            ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"),
            ("app/models/tag.rb", "class Tag < ApplicationRecord\nend\n"),
            ("app/controllers/posts_controller.rb", posts),
        ];
        let c = "app/controllers/posts_controller.rb#PostsController";
        let t = cataloged(&src, &format!("{c}#create"), "Client", "").trace_at(Level::Function).to_string();
        has(
            &t,
            &[
                "part post of params",
                "part tag of post",
                "part title of post",
                "part body of post",
                "part name of kind",
                &format!("exchange {c}#create -> {c}#post_params : {{params}} -> {{permit()}}"),
                &format!("exchange {c}#create -> actor:Database : {{permit()}} -> {{create()}}"),
                &format!("exchange {c}#create -> actor:Database : {{tag?}} -> {{find_by()}}"),
                &format!("exchange {c}#create -> actor:Database : {{title?}} -> {{where()}}"),
                &format!("exchange {c}#create -> actor:Database : {{body}} -> {{where()}}"),
                &format!("exchange {c}#create -> actor:Database : {{name?}} -> {{where()}}"),
            ],
        );
        assert!(!t.contains("gap "), "strong parameters leave no gap:\n{t}");
        // Changing the copy changes the copy: the Client gets no `params` back.
        let posts = "class PostsController < ActionController::Base\n  def create\n    Post.create(post_params)\n    head(:ok)\n  end\n\n  def post_params\n    ps = params.require(:post).permit(:title)\n    ps[:slug] = ps[:title]\n    ps\n  end\nend\n";
        let src =
            [RECORDS[0], ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"), ("app/controllers/posts_controller.rb", posts)];
        let t = cataloged(&src, &format!("{c}#create"), "Client", "").trace_at(Level::Function).to_string();
        has(&t, &[&format!("annotate {c}#post_params : creates {{ps}} from {{post, title?}}"), "part title of post"]);
        assert!(!t.contains("updates {params}"), "a change to the copy updates the request:\n{t}");
        // `permit!` marks the request's own parameters and hands them back: a change through it is the request's.
        let posts = posts.replace(".permit(:title)", ".permit!");
        let src =
            [RECORDS[0], ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"), ("app/controllers/posts_controller.rb", &posts)];
        let t = cataloged(&src, &format!("{c}#create"), "Client", "").trace_at(Level::Function).to_string();
        has(
            &t,
            &[
                &format!("exchange {c}#create -> {c}#post_params : {{params}} -> {{params, post}}"),
                &format!("annotate {c}#post_params : updates {{params}} from {{params}}"),
            ],
        );
        assert!(!t.contains("permit!()"), "`permit!` made a copy:\n{t}");
    }

    // A model's attribute writers change its object in place (Rule 5.2): `attributes =`, `assign_attributes` and a
    // column's writer the code does not define (`post.title = x`). So what a model saves carries what was written to
    // it, and a field holding the object is written.
    #[test]
    fn a_model_s_attribute_writes_change_its_object() {
        let posts = "class PostsController < ActionController::Base\n  before_action :find_post, only: :update\n\n  def create\n    draft = Post.new\n    draft.attributes = params.require(:post).permit(:body)\n    draft.assign_attributes(slug: params[:slug])\n    draft.title = params[:title]\n    draft.save\n    head(:ok)\n  end\n\n  def update\n    @post.attributes = params.require(:post).permit(:body)\n    @post.save\n    head(:ok)\n  end\n\n  def find_post\n    @post = Post.find(params[:id])\n  end\nend\n";
        let src =
            [RECORDS[0], ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"), ("app/controllers/posts_controller.rb", posts)];
        let c = "app/controllers/posts_controller.rb#PostsController";
        let trace = |action: &str| cataloged(&src, &format!("{c}#{action}"), "Client", "").trace_at(Level::Function).to_string();
        let t = trace("create");
        has(
            &t,
            &[
                &format!("annotate {c}#create : creates {{draft}} from {{post, slug?, title?}}"),
                &format!("exchange {c}#create -> actor:Database : {{draft}} -> {{save()}}"),
            ],
        );
        assert!(
            !t.contains("attributes=()") && !t.contains("title=()") && !t.contains("assign_attributes()"),
            "a writer made a datum:\n{t}"
        );
        let t = trace("update");
        has(&t, &[&format!("exchange {c}#update -> store:{c}#@post : {{permit()}} -> ∅")]);
        // In the model's own method, a writer with no receiver, or on `self`, changes the object it runs on.
        let post = "class Post < ApplicationRecord\n  def publish(at)\n    self.published_at = at\n    save\n  end\nend\n";
        let posts = "class PostsController < ActionController::Base\n  def create\n    post = Post.new\n    post.publish(params[:at])\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], ("app/models/post.rb", post), ("app/controllers/posts_controller.rb", posts)];
        let t = cataloged(&src, &format!("{c}#create"), "Client", "").trace_at(Level::Function).to_string();
        let model = "app/models/post.rb#Post";
        has(
            &t,
            &[
                &format!("exchange {c}#create -> {model}#publish : {{at?, post}} -> {{post, save()}}"),
                &format!("annotate {model}#publish : updates {{post}} from {{at?}}"),
            ],
        );
        // `post[:k] = v` and `write_attribute` write too; a writer the code defines runs as its own method (its bare
        // `write_attribute` changes the object it runs on); a class that is not a model is not changed.
        let post = "class Post < ApplicationRecord\n  def slug=(s)\n    write_attribute(:slug, s.downcase)\n  end\nend\nclass Form\nend\n";
        let posts = "class PostsController < ActionController::Base\n  def create\n    a = Post.new\n    a[:title] = params[:title]\n    a.write_attribute(:body, params[:body])\n    a.slug = params[:slug]\n    a.save\n    f = Form.new\n    f.name = params[:name]\n    render(json: f)\n  end\nend\n";
        let src = [RECORDS[0], ("app/models/post.rb", post), ("app/controllers/posts_controller.rb", posts)];
        let t = cataloged(&src, &format!("{c}#create"), "Client", "").trace_at(Level::Function).to_string();
        has(
            &t,
            &[
                &format!("annotate {c}#create : creates {{a}} from {{body?, title?}}"),
                &format!("exchange {c}#create -> {model}#slug= : {{a, slug?}} -> {{a}}"),
                &format!("annotate {model}#slug= : updates {{a}} from {{slug?}}"),
                &format!("exchange {c}#create -> actor:Database : {{a}} -> {{save()}}"),
                &format!("annotate {c}#create : creates {{f}}"),
            ],
        );
        assert!(!t.contains("creates {f} from"), "a class that is not a model was changed:\n{t}");
    }

    // Outside an action, a controller's own method (`def self.x`) asks the Client for `params` (the catalog's
    // `*.params`), and code of another class an action reaches (a mailer's `params` are its own) is not given the
    // request's.
    #[test]
    fn params_outside_an_action_are_not_the_requests() {
        let c = "class PostsController < ActionController::Base\n  def self.token\n    params[:token]\n  end\nend\n";
        let src = [RECORDS[0], ("app/controllers/posts_controller.rb", c)];
        let p = "app/controllers/posts_controller.rb#PostsController";
        let t = cataloged(&src, &format!("{p}.token"), "Client", "").trace_at(Level::Function).to_string();
        has(&t, &["actor Client : answers Base.params", &format!("exchange {p}.token -> actor:Client : ∅ -> {{params()}}")]);
        let m = "class NoticeMailer < ActionMailer::Base\n  def notice\n    @who = params[:who]\n  end\nend\n";
        let c = "class PostsController < ActionController::Base\n  def show\n    NoticeMailer.new.notice\n    head(:ok)\n  end\nend\n";
        let src = [RECORDS[0], ("app/mailers/notice_mailer.rb", m), ("app/controllers/posts_controller.rb", c)];
        let t = cataloged(&src, &format!("{p}#show"), "Client", "").trace_at(Level::Function).to_string();
        has(
            &t,
            &[
                &format!("exchange actor:Client -> {p}#show : ∅ -> {{:ok}}"),
                &format!("exchange {p}#show -> app/mailers/notice_mailer.rb#NoticeMailer#notice : {{NoticeMailer.new()}} -> {{who?}}"),
            ],
        );
    }

    // A method defined at the top level runs on the `self` that called it: called from an action, its `params` are
    // the request's, and its instance variables are the controller's.
    #[test]
    fn a_top_level_method_runs_on_its_callers_self() {
        let h = "def current_id\n  @seen = true\n  params[:id]\nend\n";
        let c = "class PostsController < ActionController::Base\n  def show\n    @post = Post.find(current_id)\n  end\nend\n";
        let src = [
            RECORDS[0],
            ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"),
            ("lib/helpers.rb", h),
            ("app/controllers/posts_controller.rb", c),
        ];
        let p = "app/controllers/posts_controller.rb#PostsController";
        let t = cataloged(&src, &format!("{p}#show"), "Client", "").trace_at(Level::Function).to_string();
        has(
            &t,
            &[
                &format!("exchange {p}#show -> lib/helpers.rb#current_id : {{params}} -> {{id?}}"),
                &format!("exchange {p}#show -> actor:Database : {{id?}} -> {{find()}}"),
                &format!("exchange lib/helpers.rb#current_id -> store:{p}#@seen : {{true}} -> ∅"),
            ],
        );
        assert!(t.lines().any(|l| l.starts_with(&format!("exchange actor:Client -> {p}#show : {{params}} -> "))), "{t}");
        // Called from the class's own method, it runs on the class: its instance variables are the class's own.
        let c = "class PostsController < ActionController::Base\n  def self.find_current\n    current_id\n  end\nend\n";
        let src = [RECORDS[0], ("lib/helpers.rb", h), ("app/controllers/posts_controller.rb", c)];
        let t = cataloged(&src, &format!("{p}.find_current"), "Client", "").trace_at(Level::Function).to_string();
        has(&t, &[&format!("exchange lib/helpers.rb#current_id -> store:{p}.@seen : {{true}} -> ∅")]);
    }

    // A before filter that sends a response on every path (`render`, `redirect_to`, `head`, here or in a helper, or
    // `raise`) halts the chain: the later filters, the action and its after filters do not run. One that sends on some
    // paths only, or whose `if:` or `unless:` may skip it, halts nothing.
    #[test]
    fn a_before_filter_that_always_sends_halts_the_action() {
        let posts = "class PostsController < ActionController::Base\n  before_action :must_login, only: :show\n  before_action :gate, only: :index\n  before_action :find_post\n  before_action :check, only: :edit\n  before_action :early, only: :new\n  before_action :pick, only: :feed\n  before_action :maybe, only: :ping\n  after_action :track\n\n  def show\n    @comments = Comment.where(post: @post)\n  end\n\n  def index\n    @posts = Post.all\n  end\n\n  def edit\n  end\n\n  def new\n  end\n\n  def feed\n  end\n\n  def pick\n    case @kind\n    in :admin then redirect_to(\"/admin\")\n    in _ then nil\n    end\n    @later = -> { redirect_to(\"/l\") }\n  end\n\n  def ping\n  end\n\n  def maybe\n    @user&.touch(redirect_to(\"/x\"))\n  end\n\n  def archive\n    raise(ActiveRecord::RecordNotFound)\n  end\n\n  def update\n    redirect_to(\"/p\") if @post\n  end\n\n  def destroy\n    if @post\n      redirect_to(\"/d\")\n    else\n      head(:gone)\n    end\n  end\n\n  def must_login\n    redirect_to(\"/login\")\n  end\n\n  def gate\n    if @admin\n      deny\n    else\n      redirect_to(\"/a\") and return\n    end\n  end\n\n  def deny\n    head(:forbidden)\n  end\n\n  def find_post\n    @post = Post.find(params[:id])\n  end\n\n  def check\n    redirect_to(\"/denied\") unless @post\n  end\n\n  def early\n    return if @post\n    raise(ActiveRecord::RecordNotFound)\n  end\n\n  def track\n    puts(@post)\n  end\nend\n";
        let src = [
            RECORDS[0],
            ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"),
            ("app/models/comment.rb", "class Comment < ApplicationRecord\nend\n"),
            ("app/controllers/posts_controller.rb", posts),
        ];
        let c = "app/controllers/posts_controller.rb#PostsController";
        let trace = |action: &str| cataloged(&src, &format!("{c}#{action}"), "Client", "").trace_at(Level::Function).to_string();
        let show = trace("show");
        has(&show, &[&format!("exchange actor:Client -> {c}#show : ∅ -> {{\"/login\"}}")]);
        for gone in ["#find_post", "#track", "Comment", "@comments"] {
            assert!(!show.contains(gone), "`{gone}` runs after a halting filter:\n{show}");
        }
        let index = trace("index");
        has(&index, &[&format!("exchange actor:Client -> {c}#index : ∅ -> {{\"/a\", :forbidden}}")]);
        assert!(!index.contains("#find_post") && !index.contains("@posts"), "{index}");
        // Sends on one path only: the action runs and renders its view.
        let edit = trace("edit");
        has(&edit, &[&format!("exchange actor:Client -> {c}#edit : {{params}} -> {{\"/denied\", post}}")]);
        assert!(edit.contains(&format!("{c}#track")), "{edit}");
        // Returns early on one path: the action runs.
        let new = trace("new");
        has(&new, &[&format!("exchange actor:Client -> {c}#new : {{params}} -> {{post}}")]);
        // An action that sends on one branch renders its view on the other; one that sends on both renders none.
        let update = trace("update");
        has(&update, &[&format!("exchange actor:Client -> {c}#update : {{params}} -> {{\"/p\", post}}")]);
        let destroy = trace("destroy");
        has(&destroy, &[&format!("exchange actor:Client -> {c}#destroy : {{params}} -> {{\"/d\", :gone}}")]);
        // A send the walk does not place on a path (a `case … in` branch, a lambda held) may not happen.
        let feed = trace("feed");
        has(&feed, &[&format!("exchange actor:Client -> {c}#feed : {{params}} -> {{\"/admin\", \"/l\", later, post}}")]);
        // The arguments of a safe-navigation call run only when its receiver is not nil.
        let ping = trace("ping");
        has(&ping, &[&format!("exchange actor:Client -> {c}#ping : {{params}} -> {{\"/x\", post}}")]);
        // One that raises on every path renders no view.
        let archive = trace("archive");
        assert!(!archive.contains(&format!("{c}#archive -> store:{c}#@post")), "{archive}");
    }

    // A block Ruby or Rails always runs once (`transaction`, `with_lock`, `tap`) sends what it sends on every path, so
    // the action renders no view; `raise ActiveRecord::Rollback` leaves a transaction sending nothing, and a block
    // that may run any number of times (`each`) may send nothing.
    #[test]
    fn a_block_an_outside_method_runs_once_sends_on_every_path() {
        let posts = "class PostsController < ActionController::Base\n  def create\n    @title = Title.first\n    Post.transaction do\n      redirect_to(\"/posts\")\n    end\n  end\n\n  def publish\n    @title = Title.first\n    Post.transaction do\n      if Post.first.save\n        redirect_to(\"/p\")\n      else\n        raise(ActiveRecord::Rollback)\n      end\n    end\n  end\n\n  def lock\n    @title = Title.first\n    Post.first.with_lock { redirect_to(\"/l\") }\n  end\n\n  def tapped\n    @title = Title.first\n    \"/t\".tap { |p| redirect_to(p) }\n  end\n\n  def each\n    @title = Title.first\n    [1].each { redirect_to(\"/e\") }\n  end\n\n  def rooted\n    @title = Title.first\n    Post.transaction do\n      raise(::ActiveRecord::Rollback) unless Post.first.save\n      redirect_to(\"/r\")\n    end\n  end\n\n  def made\n    @title = Title.first\n    Post.transaction do\n      raise(ActiveRecord::Rollback.new) unless Post.first.save\n      redirect_to(\"/m\")\n    end\n  end\n\n  def thened\n    @title = Title.first\n    \"/n\".then { |n| redirect_to(n) }\n  end\n\n  def selfed\n    @title = Title.first\n    \"/y\".yield_self { |y| redirect_to(y) }\n  end\n\n  def synced\n    @title = Title.first\n    Mutex.new.synchronize { redirect_to(\"/s\") }\n  end\n\n  def after\n    @title = Title.first\n    Post.transaction do\n      raise(ActiveRecord::Rollback) unless Post.first.save\n    end\n    redirect_to(\"/a\")\n  end\n\n  def finish\n    @title = Title.first\n    Post.transaction { save_or_roll_back }\n  end\n\n  def save_or_roll_back\n    raise(ActiveRecord::Rollback) unless Post.first.save\n    redirect_to(\"/h\")\n  end\n\n  def said\n    @title = Title.first\n    Post.transaction do\n      if Post.first.save\n        redirect_to(\"/said\")\n      else\n        raise(ActiveRecord::Rollback, \"no\")\n      end\n    end\n  end\n\n  def nested\n    @title = Title.first\n    Post.transaction do\n      Post.transaction do\n        raise(ActiveRecord::Rollback) unless Post.first.save\n      end\n      redirect_to(\"/in\")\n    end\n  end\n\n  def modified\n    @title = Title.first\n    Post.transaction do\n      raise(ActiveRecord::Rollback) rescue redirect_to(\"/rm\")\n    end\n  end\n\n  def ensured\n    @title = Title.first\n    Post.transaction do\n      begin\n        raise(ActiveRecord::Rollback) unless Post.first.save\n      ensure\n        redirect_to(\"/en\")\n      end\n    end\n  end\n\n  def skipped\n    @title = Title.first\n    Post.transaction do\n      next if Post.first.save\n      redirect_to(\"/sk\")\n    end\n  end\n\n  def broke\n    @title = Title.first\n    Post.first.with_lock do\n      break unless Post.first.save\n      redirect_to(\"/br\")\n    end\n  end\n\n  def leak\n    @title = Title.first\n    [1].each { next }\n    Post.transaction { redirect_to(\"/lk\") }\n  end\n\n  def yielded\n    @title = Title.first\n    each_post { next }\n    Post.transaction { redirect_to(\"/y\") }\n  end\n\n  def each_post\n    yield\n  end\n\n  def stray\n    @title = Title.first\n    raise(ActiveRecord::Rollback)\n  end\n\n  def locked\n    @title = Title.first\n    Post.first.with_lock do\n      if Post.first.save\n        redirect_to(\"/k\")\n      else\n        raise(ActiveRecord::Rollback)\n      end\n    end\n  end\n\n  def bare\n    @title = Title.first\n    Post.transaction do\n      begin\n        raise(ActiveRecord::Rollback) unless Post.first.save\n        redirect_to(\"/b\")\n      rescue\n        redirect_to(\"/b2\")\n      end\n    end\n  end\n\n  def caught\n    @title = Title.first\n    Post.transaction do\n      begin\n        raise(ActiveRecord::Rollback) unless Post.first.save\n        redirect_to(\"/c\")\n      rescue ActiveRecord::Rollback\n        redirect_to(\"/c2\")\n      end\n    end\n  end\n\n  def uncaught\n    @title = Title.first\n    Post.transaction do\n      begin\n        raise(ActiveRecord::Rollback) unless Post.first.save\n        redirect_to(\"/u\")\n      rescue ActiveRecord::RecordInvalid\n        redirect_to(\"/u2\")\n      end\n    end\n  end\n\n  def ens_rolled\n    @title = Title.first\n    Post.transaction do\n      begin\n        Post.first\n      ensure\n        raise(ActiveRecord::Rollback)\n      end\n      redirect_to(\"/ea\")\n    end\n  end\n\n  def ens_return\n    @title = Title.first\n    begin\n      redirect_to(\"/er\")\n    ensure\n      return\n    end\n  end\n\n  def ens_next\n    @title = Title.first\n    Post.transaction do\n      begin\n        next if Post.first.save\n      ensure\n        redirect_to(\"/eb\")\n      end\n    end\n  end\n\n  def ens_both\n    @title = Title.first\n    begin\n      return if Post.first.save\n      redirect_to(\"/eo\")\n    ensure\n      return\n    end\n  end\n\n  def ens_early\n    @title = Title.first\n    return if Post.first.save\n    begin\n      Post.first\n    ensure\n      redirect_to(\"/ee\")\n    end\n  end\n\n  def reraised\n    @title = Title.first\n    Post.transaction do\n      begin\n        raise(ActiveRecord::Rollback) unless Post.first.save\n        redirect_to(\"/rr\")\n      rescue ActiveRecord::Rollback => e\n        raise(e)\n      end\n    end\n  end\n\n  def rebare\n    @title = Title.first\n    Post.transaction do\n      begin\n        raise(ActiveRecord::Rollback) unless Post.first.save\n        redirect_to(\"/rb\")\n      rescue ActiveRecord::Rollback\n        raise\n      end\n    end\n  end\n\n  def reother\n    @title = Title.first\n    Post.transaction do\n      begin\n        Post.first.save!\n        redirect_to(\"/ro\")\n      rescue StandardError\n        raise\n      end\n    end\n  end\n\n  def renested\n    @title = Title.first\n    Post.transaction do\n      begin\n        raise(ActiveRecord::Rollback) unless Post.first.save\n        redirect_to(\"/rn\")\n      rescue ActiveRecord::Rollback\n        begin\n          Post.first.save!\n        rescue StandardError\n          raise\n        end\n        redirect_to(\"/rn2\")\n      end\n    end\n  end\n\n  def remodified\n    @title = Title.first\n    Post.transaction do\n      begin\n        raise(ActiveRecord::Rollback) unless Post.first.save\n        redirect_to(\"/rq\")\n      rescue ActiveRecord::Rollback\n        Post.first.save! rescue raise\n        redirect_to(\"/rq2\")\n      end\n    end\n  end\n\n  def remodagain\n    @title = Title.first\n    Post.transaction do\n      raise(ActiveRecord::Rollback) rescue raise\n    end\n  end\nend\n";
        let src = [
            RECORDS[0],
            ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"),
            ("app/models/title.rb", "class Title < ApplicationRecord\nend\n"),
            ("app/controllers/posts_controller.rb", posts),
        ];
        let c = "app/controllers/posts_controller.rb#PostsController";
        let got = |action: &str| -> String {
            let t = cataloged(&src, &format!("{c}#{action}"), "Client", "").trace_at(Level::Function).to_string();
            let entry = format!("exchange actor:Client -> {c}#{action} : ");
            t.lines().find_map(|l| l.strip_prefix(entry.as_str())).unwrap_or_else(|| panic!("no entry line in\n{t}")).to_owned()
        };
        assert_eq!(got("create"), "∅ -> {\"/posts\"}");
        assert_eq!(got("lock"), "∅ -> {\"/l\"}");
        assert_eq!(got("tapped"), "∅ -> {p}");
        assert_eq!(got("publish"), "∅ -> {\"/p\", title}");
        assert_eq!(got("each"), "∅ -> {\"/e\", title}");
        assert_eq!(got("rooted"), "∅ -> {\"/r\", title}");
        assert_eq!(got("made"), "∅ -> {\"/m\", title}");
        assert_eq!(got("thened"), "∅ -> {n}");
        assert_eq!(got("selfed"), "∅ -> {y}");
        assert_eq!(got("synced"), "∅ -> {\"/s\"}");
        // A rollback ends its transaction: what follows it sends on every path.
        assert_eq!(got("after"), "∅ -> {\"/a\"}");
        // A helper that may roll back does not always send.
        assert_eq!(got("finish"), "∅ -> {\"/h\", title}");
        // A rollback no transaction swallows ends the action, as any `raise` does; `with_lock` is a transaction too.
        assert_eq!(got("stray"), "∅ -> ∅");
        // A modifier rescue catches the rollback, and an `ensure` that sends sends on its path too.
        assert_eq!(got("modified"), "∅ -> {\"/rm\"}");
        assert_eq!(got("ensured"), "∅ -> {\"/en\"}");
        // `next` and `break` leave a block before what follows sends; one in another block leaves only that one.
        assert_eq!(got("skipped"), "∅ -> {\"/sk\", title}");
        assert_eq!(got("broke"), "∅ -> {\"/br\", title}");
        assert_eq!(got("leak"), "∅ -> {\"/lk\"}");
        assert_eq!(got("yielded"), "∅ -> {\"/y\"}");
        // A rollback with a message rolls back too, and an inner transaction keeps its own.
        assert_eq!(got("said"), "∅ -> {\"/said\", title}");
        assert_eq!(got("nested"), "∅ -> {\"/in\"}");
        assert_eq!(got("locked"), "∅ -> {\"/k\", title}");
        // A rescue that catches the rollback keeps it inside the transaction; one that catches something else does not.
        assert_eq!(got("caught"), "∅ -> {\"/c\", \"/c2\"}");
        assert_eq!(got("bare"), "∅ -> {\"/b\", \"/b2\"}");
        assert_eq!(got("uncaught"), "∅ -> {\"/u\", \"/u2\", title}");
        // An `ensure` sends on every path only when it sends with no exit of its own before; its own exits count only
        // where nothing was sent before it.
        assert_eq!(got("ens_rolled"), "∅ -> {\"/ea\", title}");
        assert_eq!(got("ens_return"), "∅ -> {\"/er\"}");
        assert_eq!(got("ens_next"), "∅ -> {\"/eb\"}");
        assert_eq!(got("ens_both"), "∅ -> {\"/eo\", title}");
        // It clears only the exits its own `begin` made: one before it never ran the `ensure`.
        assert_eq!(got("ens_early"), "∅ -> {\"/ee\", title}");
        // A rescue that raises the rollback it caught again (`raise e`, a bare `raise`) leaves the transaction sending
        // nothing on that path.
        assert_eq!(got("reraised"), "∅ -> {\"/rr\", title}");
        assert_eq!(got("rebare"), "∅ -> {\"/rb\", title}");
        // One whose body raised no rollback raises something else, which ends the action.
        assert_eq!(got("reother"), "∅ -> {\"/ro\"}");
        // A rescue inside the rollback's, a modifier one too, raises what it caught itself, not the rollback.
        assert_eq!(got("renested"), "∅ -> {\"/rn\", \"/rn2\"}");
        assert_eq!(got("remodified"), "∅ -> {\"/rq\", \"/rq2\"}");
        assert_eq!(got("remodagain"), "∅ -> {title}");
    }

    // A block filter that may `next` before it sends does not always send, so it halts nothing.
    #[test]
    fn a_block_filter_that_may_leave_halts_nothing() {
        let posts = "class PostsController < ActionController::Base\n  before_action do\n    next if Post.first\n    redirect_to(\"/login\")\n  end\n\n  def show\n    @post = Post.first\n  end\nend\n";
        let src =
            [RECORDS[0], ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"), ("app/controllers/posts_controller.rb", posts)];
        let c = "app/controllers/posts_controller.rb#PostsController";
        let t = cataloged(&src, &format!("{c}#show"), "Client", "").trace_at(Level::Function).to_string();
        has(&t, &[&format!("exchange actor:Client -> {c}#show : ∅ -> {{\"/login\", post}}")]);
    }

    // A `skip_` with `if:` or `unless:` skips the filter only when its condition says so: the filter stays on the chain,
    // as one that may not run, after the skip's condition. One with no condition takes it off.
    #[test]
    fn a_conditional_skip_keeps_the_filter() {
        let base = "class ApplicationController < ActionController::Base\n  before_action :authenticate\n\n  def authenticate\n    redirect_to(\"/login\")\n  end\nend\n";
        let api = "class ApiController < ApplicationController\n  skip_before_action :authenticate, if: :api?\n\n  def show\n    @token = Token.first\n  end\n\n  def api?\n    @key = Key.first\n  end\nend\n";
        let src = [
            RECORDS[0],
            ("app/models/token.rb", "class Token < ApplicationRecord\nend\n"),
            ("app/models/key.rb", "class Key < ApplicationRecord\nend\n"),
            ("app/controllers/application_controller.rb", base),
            ("app/controllers/api_controller.rb", api),
        ];
        let c = "app/controllers/api_controller.rb#ApiController";
        let show = cataloged(&src, &format!("{c}#show"), "Client", "").trace_at(Level::Function).to_string();
        has(
            &show,
            &[
                &format!("exchange actor:Client -> {c}#show : ∅ -> {{\"/login\", key, token}}"),
                &format!("exchange {c}#show -> {c}#api? : ∅ -> ∅"),
                &format!(
                    "exchange {c}#show -> app/controllers/application_controller.rb#ApplicationController#authenticate : ∅ -> {{\"/login\"}}"
                ),
            ],
        );
    }

    // `if:` and `unless:` name methods Rails calls to decide whether a callback runs: each is an exchange the box
    // asks, and the callback may not run, so it halts nothing. One that is not a method name is a gap.
    #[test]
    fn a_callbacks_conditions_run_and_make_it_conditional() {
        let posts = "class PostsController < ActionController::Base\n  before_action :must_login, unless: :open?\n  before_action :audit, if: [:admin?]\n  before_action :trace_it, if: -> { @debug }\n\n  def show\n    @post = Post.find(params[:id])\n  end\n\n  def must_login\n    redirect_to(\"/login\")\n  end\n\n  def open?\n    @site = Site.first\n  end\n\n  def admin?\n    puts(\"admin\")\n  end\n\n  def audit\n    puts(@site)\n  end\n\n  def trace_it\n    puts(@post)\n  end\nend\n";
        let src = [
            RECORDS[0],
            ("app/models/post.rb", "class Post < ApplicationRecord\nend\n"),
            ("app/models/site.rb", "class Site < ApplicationRecord\nend\n"),
            ("app/controllers/posts_controller.rb", posts),
        ];
        let c = "app/controllers/posts_controller.rb#PostsController";
        let show = cataloged(&src, &format!("{c}#show"), "Client", "").trace_at(Level::Function).to_string();
        has(
            &show,
            &[
                &format!("exchange actor:Client -> {c}#show : {{params}} -> {{\"/login\", post, site}}"),
                &format!("exchange {c}#show -> {c}#open? : ∅ -> ∅"),
                &format!("exchange {c}#show -> {c}#admin? : ∅ -> ∅"),
                &format!("exchange {c}#show -> {c}#audit : ∅ -> ∅"),
                &format!("gap {c}#show : unresolved-call PostsController before_action condition not run"),
            ],
        );
    }

    // Saving, creating, updating or destroying one of a model's objects runs the callbacks Rails runs for it, `on:`
    // deciding which.
    #[test]
    fn a_model_s_callbacks_run_when_it_is_saved() {
        let story = "class Story < ApplicationRecord\n  before_validation :normalize\n  after_commit :enqueue_sync, on: :create\n  after_destroy :cleanup\n  after_create -> { Audit.create(story: self) }\n  after_save :touch_up\n\n  def normalize\n    puts(self)\n  end\n\n  def enqueue_sync\n    SyncJob.perform_later(self)\n  end\n\n  def cleanup\n    puts(id)\n  end\n\n  def touch_up; end\n\n  def publish\n    update(published: true)\n  end\nend\n";
        let job = ("app/jobs/sync_job.rb", "class SyncJob < ActiveJob::Base\n  def perform(story); end\nend\n");
        let svc = "class Submit\n  def self.run(title)\n    story = Story.new(title: title)\n    story.save\n    Story.create(title: title)\n  end\nend\n";
        let twice = ("lib/story_ext.rb", "class Story\n  def touch_up; end\nend\n");
        let src = [RECORDS[0], ("app/models/story.rb", story), job, ("app/services/submit.rb", svc), twice];
        let m = cataloged(&src, "app/services/submit.rb#Submit.run", "Host", "");
        let t = m.trace_at(Level::Function).to_string();
        let s = "app/models/story.rb#Story";
        has(
            &t,
            &[
                &format!("exchange app/services/submit.rb#Submit.run -> {s}#normalize : {{create(), story}} -> ∅"),
                &format!("exchange {s}#enqueue_sync -> actor:Queue : {{create(), story}} -> ∅"),
            ],
        );
        assert!(!t.contains("#cleanup"), "no destroy, no after_destroy:\n{t}");
        has(
            &t,
            &[
                "gap app/services/submit.rb#Submit.run : unresolved-call Story after_create lambda not run",
                "gap app/services/submit.rb#Submit.run : unresolved-call touch_up defined in 2 files",
            ],
        );
        let queues: Vec<Option<String>> = m.touches().into_iter().filter(|t| t.actor == "Queue").map(|t| t.target).collect();
        // Once for the save, once for the create.
        assert_eq!(queues, [Some("sync-job".to_owned()), Some("sync-job".to_owned())]);
        // An update is no create: `on: :create` keeps the commit callback off it.
        let publish = cataloged(&src, "app/models/story.rb#Story#publish", "Host", "").trace_at(Level::Function).to_string();
        // `normalize` puts the entry's own object, which is no datum: its `puts` is what shows it ran.
        assert!(publish.contains("actor Terminal : receives puts"), "{publish}");
        assert!(!publish.contains("#enqueue_sync"), "{publish}");
    }

    // A taught entry on a mutator's name wins over Ruby's own mutator.
    #[test]
    fn a_taught_entry_on_a_mutator_s_name_wins() {
        let svc = "class Svc\n  def self.run(x)\n    Redis.new.lrange(\"k\", 0, -1) << x\n  end\nend\n";
        let taught = "[[sink]]\nmodule = \"Redis\"\nfunction = \"lrange.<<\"\npayload = 0\nactor = \"Database\"\n";
        let m = cataloged(&[("lib/svc.rb", svc)], "lib/svc.rb#Svc.run", "Host", taught);
        let t = m.trace_at(Level::Function).to_string();
        has(&t, &["actor Database : receives lrange.<<"]);
    }

    // Rule 6.7: a block given to a call an actor answers runs, with an element of the answer.
    #[test]
    fn a_block_given_to_an_answered_call_runs_on_its_answer() {
        let sweep = "class Sweep\n  def self.run\n    Order.find_each { |o| puts(o) }\n  end\nend\n";
        let src = [RECORDS[0], RECORDS[1], ("app/services/sweep.rb", sweep)];
        let t = cataloged(&src, "app/services/sweep.rb#Sweep.run", "Host", "").trace_at(Level::Function).to_string();
        has(
            &t,
            &[
                "exchange app/services/sweep.rb#Sweep.run -> actor:Database : ∅ -> {find_each()}",
                "exchange app/services/sweep.rb#Sweep.run -> actor:Terminal : {o} -> ∅",
                "part o of find_each()",
            ],
        );
    }

    // A constant the code gives a value is no class, where it is written: `Client = Struct.new` in one module leaves
    // `Aws::S3::Client` an outside class elsewhere.
    #[test]
    fn a_value_constant_hides_only_its_own_name() {
        let src = [
            ("lib/app.rb", "module App\n  Client = Struct.new(:id)\nend\n"),
            ("lib/upload.rb", "class Upload\n  def self.run(body)\n    Aws::S3::Client.new.put_object(body: body)\n  end\nend\n"),
        ];
        let m = cataloged(&src, "lib/upload.rb#Upload.run", "Host", "");
        let keys: Vec<String> = m.unknown_calls().iter().map(|u| format!("{}.{}", u.keys[0].module, u.keys[0].function)).collect();
        assert_eq!(keys, ["Aws.S3.Client.put_object"]);
    }

    // A call no entry covers hands back what the next call is keyed by: each is listed, so `Rails.logger.info` can be
    // taught from the list, and once it is, `Rails.logger` leads on to it and is no longer listed.
    #[test]
    fn each_call_of_an_unknown_chain_is_listed() {
        let src = [("lib/log.rb", "class Log\n  def self.run(x)\n    Rails.logger.info(x)\n  end\nend\n")];
        let keys = |m: &Model| -> Vec<String> {
            m.unknown_calls().iter().map(|u| format!("{}.{}", u.keys[0].module, u.keys[0].function)).collect()
        };
        assert_eq!(keys(&cataloged(&src, "lib/log.rb#Log.run", "Host", "")), ["Rails.logger", "Rails.logger.info"]);
        let taught = "[[sink]]\nmodule = \"Rails\"\nfunction = \"logger.info\"\npayload = 0\nactor = \"Log\"\n";
        assert!(keys(&cataloged(&src, "lib/log.rb#Log.run", "Host", taught)).is_empty());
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
