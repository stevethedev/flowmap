//! Flowmap's Rust frontend (design: Languages). It reads `.rs` files with `syn` and `Cargo.toml` manifests as
//! TOML, and never runs anything in them: no `cargo`, no build script, no proc macro, no `rustc`; macros are
//! never expanded. Tier 1 only.
//!
//! It reads the code ([`facts`], [`workspace`]), looks names up ([`resolve`]) and walks a use case from its entry
//! ([`walk`]): calls into the workspace are exchanges, data keep one name, projections are parts, statics are
//! stores, and what a box changes in place is got back by its callers (Rules 1 to 5). Calls that leave the
//! workspace are read by their whole path through `use`, and the catalog (`catalog.toml`, the project's added)
//! says which an actor answers or takes data from (Rule 6); the rest into other crates are listed for teaching.

mod facts;
mod resolve;
mod suggest;
mod walk;
mod workspace;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use flowmap_model::catalog::Catalog;
use flowmap_model::diagnostics::Diagnostics;
use flowmap_model::health::Health;
use flowmap_model::lang::{Done, Files, Kept, Language, Session, Settings, entry_file};
use flowmap_model::model::{D, Datum, Exchange, Model, Names};
use flowmap_model::suggestion::{Suggestion, slug};
use flowmap_model::{AnalyzeError, Entry};

use crate::facts::FnFact;
use crate::resolve::{Callee, Index, ModKey};
use crate::suggest::Offer;
use crate::walk::{Handled, Value, Walk};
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

/// Why an entry names no single function.
enum Lookup {
    Missing,
    /// Several functions share its id, such as one method from two trait impls: what each is, and where.
    Ambiguous(Vec<String>),
}

impl Lookup {
    /// What upkeep says about the entry.
    fn problem(&self, e: &Entry) -> String {
        match self {
            Self::Missing => format!("no function {} in {}", e.entry, entry_file(e)),
            Self::Ambiguous(which) => format!("{} is ambiguous: {}", e.entry, which.join(", ")),
        }
    }

    fn error(self, entry: &str) -> AnalyzeError {
        match self {
            Self::Missing => AnalyzeError::EntryNotFound(entry.to_owned()),
            Self::Ambiguous(which) => AnalyzeError::EntryNotFound(format!("{entry} (ambiguous: {})", which.join(", "))),
        }
    }
}

/// A site's file and line: Rust sites are lines (`src/routes.rs:12`), which name the closure or async block made
/// there (Rule 6.10).
fn line_site(site: &str) -> Option<(&str, u32)> {
    let (file, line) = site.rsplit_once(':')?;
    Some((file, line.parse().ok()?))
}

/// What is wrong with `site`, read without a walk (Rule 6.17): no line, or nothing made on it in its file.
fn site_problem(ws: &Workspace, files: &Files, site: &str) -> Option<String> {
    let Some((file, line)) = line_site(site) else { return Some(format!("{site}: a Rust site is a file and a line")) };
    let _spans = Spans;
    let text = files.as_slice().iter().find(|(rel, _)| rel == file).map(|(_, text)| text);
    match text.and_then(|t| syn::parse_file(t).ok()) {
        Some(parsed) if walk::made_on(&parsed, line) => None,
        Some(_) => Some(format!("{site}: no closure or async block is made on that line")),
        None if ws.facts.contains_key(file) || ws.broken.iter().any(|b| b.file == file) => Some(format!("{site}: the file does not parse")),
        None => Some(format!("{site}: no such file")),
    }
}

impl Workspace {
    /// The one function an entry names: `file#name`, `file#Type.method`, `file#module::name`.
    fn function(&self, entry: &str) -> Result<(&str, &FnFact), Lookup> {
        let (file, local) = entry.split_once('#').ok_or(Lookup::Missing)?;
        let (file, facts) = self.facts.get_key_value(file).ok_or(Lookup::Missing)?;
        let (built, tests): (Vec<&FnFact>, Vec<&FnFact>) = facts.fns.iter().filter(|f| f.local_id() == local).partition(|f| !f.test);
        // A build holds only the definitions outside tests; test-only ones answer when there are none.
        match if built.is_empty() { tests } else { built }.as_slice() {
            [] => Err(Lookup::Missing),
            [f] => Ok((file.as_str(), f)),
            many => Err(Lookup::Ambiguous(
                many.iter()
                    .map(|f| {
                        let what = f.trait_name.as_ref().map_or_else(|| "fn".to_owned(), |t| format!("impl {t}"));
                        format!("{what} at {file}:{}", f.line)
                    })
                    .collect(),
            )),
        }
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
/// something the actor gives), and the walk through its body finds the rest (Rules 1 to 5).
fn model(ws: &Workspace, files: &Files, entry: &Entry, catalog: &Catalog, names: &Names) -> Result<Model, AnalyzeError> {
    let wanted = match &entry.site {
        Some(site) => Some(line_site(site).ok_or_else(|| AnalyzeError::SiteNotFound(format!("{site}: a Rust site is a file and a line")))?),
        None => None,
    };
    let (file, f) = ws.function(&entry.entry).map_err(|l| l.error(&entry.entry))?;
    let at = format!("{file}:{}", f.line);
    // The walk parses each file it enters; their spans are freed when it is done.
    let _spans = Spans;
    let index = Index::new(ws);
    // A file in no module tree still runs; only its paths from the crate's root do not resolve.
    let module = index.module_of(file, &f.scope).unwrap_or(ModKey { krate: usize::MAX, root: 0, path: Vec::new() });
    let callee = Callee { id: entry.entry.clone(), file, fact: f, module };
    let texts = files.as_slice().iter().map(|(rel, text)| (rel.as_str(), text.as_str())).collect();
    let mut walk = Walk::new(&index, texts, catalog);
    if let Some((file, line)) = wanted {
        walk.wanting(file, line);
    } else {
        walk.parts.actors.push(format!("actor {} : entry {}", entry.actor, entry.entry));
    }
    let mut types = walk.param_types(&callee);
    let mut env = BTreeMap::new();
    let mut given = BTreeSet::new();
    // A pattern gives each name it binds; `_` gives nothing.
    for p in f.params.iter().filter(|p| p.name != "self") {
        let one = p.bindings.len() == 1;
        for name in &p.bindings {
            let d = walk.given(Datum {
                name: Some(name.clone()),
                site: Some(at.clone()),
                at: Some(at.clone()),
                optional: one && walk::is_optional(&p.ty),
                // The entry's own name for it, which names given in the app are keyed by (Rule 2.11).
                locals: vec![(entry.entry.clone(), name.clone())],
                ..Datum::default()
            });
            let mut value = types.remove(name).unwrap_or_default();
            value.data.insert(d);
            env.insert(name.clone(), value);
            given.insert(d);
        }
    }
    // The receiver is no datum, but its type finds the methods called on it.
    if f.params.iter().any(|p| p.name == "self") {
        env.insert("self".to_owned(), Value::of_type(f.owner.clone(), &callee.module));
    }
    let (got, changes) = walk.enter(&callee, env);
    if let Some(site) = &entry.site {
        // What the setup changed in place stays, for the data its handler uses (lineage).
        for (d, from) in changes.updated {
            walk.parts.updates.entry((entry.entry.clone(), d)).or_default().extend(from);
        }
        return handled(walk, ws, entry, site, given, names);
    }
    let mut parts = walk.parts;
    // What the entry changed of what it was given is got back by the actor (Rule 5.4), with what was delivered
    // to it (Rule 6.3).
    let mut back = got.data;
    back.extend(changes.delivered);
    for (d, from) in changes.updated {
        if given.contains(&d) {
            back.insert(d);
        }
        parts.updates.entry((entry.entry.clone(), d)).or_default().extend(from);
    }
    parts.exchanges.push(Exchange {
        asker: format!("actor:{}", entry.actor),
        answerer: entry.entry.clone(),
        given,
        got: back,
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
    let mut m = Model::new(parts);
    m.rename(names);
    m.diagnostics = ws.diagnostics();
    Ok(m)
}

/// The model of a site's use case (Rule 6.10): the setup has run, and only what it computed stays, for the
/// handler to use; then the handler runs as the use case, the actor giving its parameters and getting what it
/// hands back, delivers, or changes of what it was given.
fn handled(
    mut walk: Walk<'_>,
    ws: &Workspace,
    entry: &Entry,
    site: &str,
    setup_given: BTreeSet<D>,
    names: &Names,
) -> Result<Model, AnalyzeError> {
    let handler = walk
        .handler
        .take()
        .ok_or_else(|| AnalyzeError::SiteNotFound(format!("{site}: the setup makes no closure or async block there")))?;
    // The handler runs in the box it was made in; what that box had from the setup is its input.
    let box_id = handler.box_id().to_owned();
    let parts = &mut walk.parts;
    // The setup's own effects are not the use case: its requests to actors, store writes, deliveries and gaps.
    // What it changed in place stays: slicing keeps of it what the handler uses.
    // What the handler's box read from stores, and what any box of the setup got back from actors, each box has
    // as the setup saw it.
    parts.actors.clear();
    let mut given_to: BTreeMap<String, BTreeSet<D>> = BTreeMap::new();
    parts.exchanges.retain(|x| {
        let read = x.answerer.starts_with("store:") && x.given.is_empty();
        let asked = x.answerer.starts_with("actor:");
        if asked || (read && x.asker == box_id) {
            given_to.entry(x.asker.clone()).or_default().extend(&x.got);
        }
        let written = x.answerer.starts_with("store:") && !x.given.is_empty();
        !((read && x.asker == box_id) || asked || written)
    });
    parts.reads.remove(&box_id);
    parts.store_updates.clear();
    parts.delivers.clear();
    parts.sink_inputs.clear();
    parts.called.clear();
    parts.gaps.clear();
    given_to.entry(entry.entry.clone()).or_default().extend(setup_given);
    parts.setup_given = Some(given_to);
    parts.actors.push(format!("actor {} : handler {site}", entry.actor));
    let Handled { given, got, changes } = walk.handle(handler, site);
    let mut back = got.data;
    back.extend(changes.delivered);
    for (d, from) in changes.updated {
        if given.contains(&d) {
            back.insert(d);
        }
        walk.parts.updates.entry((box_id.clone(), d)).or_default().extend(from);
    }
    walk.parts.exchanges.push(Exchange {
        asker: format!("actor:{}", entry.actor),
        answerer: box_id,
        given,
        got: back,
        case: 1,
        when: None,
        written: None,
        site: None,
        function: None,
        target: None,
        model: None,
        at: None,
        line: Some(site.to_owned()),
    });
    let mut m = Model::new(walk.parts);
    m.rename(names);
    m.diagnostics = ws.diagnostics();
    Ok(m)
}

/// A binary's `fn main`: its package, the binary's name, its root file and the line `main` is on.
struct Main<'w> {
    package: &'w str,
    bin: &'w str,
    file: &'w str,
    line: u32,
}

/// Every binary's `fn main`, run by the User: one per entry, even when two targets share a file, and only
/// entries analysis accepts (a `main` per platform is ambiguous until cfg alternatives are told apart). A
/// binary's name is its id, with its package's in front when another package has a binary of that name, and
/// `-2`, `-3` … after an id already given.
fn suggestions(ws: &Workspace, files: &Files) -> Vec<Suggestion> {
    let mut entries = BTreeSet::new();
    let mains: Vec<Main<'_>> = ws
        .crates
        .iter()
        .flat_map(|c| c.roots.iter().map(move |r| (c, r)))
        .filter_map(|(c, root)| {
            let RootKind::Bin(bin) = &root.kind else { return None };
            let (_, main) = ws.function(&format!("{}#main", root.file)).ok().filter(|(_, f)| !f.test)?;
            Some(Main { package: &c.name, bin, file: &root.file, line: main.line })
        })
        .filter(|m| entries.insert(m.file))
        .collect();
    let packages_with = |bin: &str| mains.iter().filter(|m| m.bin == bin).map(|m| m.package).collect::<BTreeSet<_>>().len();
    let offers = mains.iter().map(|m| Offer {
        base: if packages_with(m.bin) > 1 { slug(&format!("{}-{}", m.package, m.bin)) } else { slug(m.bin) },
        title: m.bin.to_owned(),
        entry: Entry { entry: format!("{}#main", m.file), actor: "User".into(), event: None, site: None, language: None },
        at: format!("{}:{}", m.file, m.line),
        package: Some(m.package.to_owned()),
    });
    let all: Vec<Offer> = offers.chain(suggest::offers(ws, files)).collect();
    let mut ids = BTreeSet::new();
    let count = all.len();
    all.into_iter()
        .map(|o| {
            // Fewer ids are taken than there are offers, so one of these is free.
            let id = (1..=count + 1)
                .map(|n| if n == 1 { o.base.clone() } else { format!("{}-{n}", o.base) })
                .find(|id| ids.insert(id.clone()))
                .unwrap_or_else(|| o.base.clone());
            Suggestion { id, title: o.title, entry: o.entry, at: o.at, package: o.package }
        })
        .collect()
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
        model(&read(files), files, entry, &settings.catalog, &settings.names)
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
        let ws = read(&files);
        for (i, (entry, names)) in cases.iter().enumerate() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            done(i, model(&ws, &files, entry, catalog, names));
        }
        Ok(())
    }

    fn suggest(&self, src: &Path, _catalog: &Catalog) -> Result<Vec<Suggestion>, AnalyzeError> {
        let files = Files::load(src, self)?;
        Ok(suggestions(&read(&files), &files))
    }

    fn check(&self, src: &Path, cases: &[(String, Entry)], _catalog: &Catalog) -> Result<Vec<Health>, AnalyzeError> {
        let files = Files::load(src, self)?;
        let ws = read(&files);
        Ok(cases
            .iter()
            .map(|(id, e)| Health {
                id: id.clone(),
                entry: e.entry.clone(),
                site: e.site.clone(),
                problem: match ws.function(&e.entry) {
                    Err(l) => Some(l.problem(e)),
                    Ok(_) => e.site.as_ref().and_then(|site| site_problem(&ws, &files, site)),
                },
                candidates: Vec::new(),
                key_site: None,
            })
            .collect())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use flowmap_model::{Level, Tier};

    use super::*;

    fn files(list: &[(&str, &str)]) -> Files {
        Files::new(list.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect())
    }

    /// Tier 1 with the built-in catalog and `more`, a project's.
    fn settings_with(more: &str) -> Settings {
        let catalog = Catalog::parse(Rust.builtin_catalog()).unwrap().with(Catalog::parse(more).unwrap());
        Settings { tier: Tier::One, level: Level::Function, catalog, names: Names::default() }
    }

    pub(crate) fn settings() -> Settings {
        settings_with("")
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

    /// The model of `entry` (actor Host) in a crate `k` of `files`, with a project catalog `catalog`. The crate
    /// depends on the outside crates the tests call.
    fn model_of(sources: &[(&str, &str)], at: &str, catalog: &str) -> Model {
        let manifest = "[package]\nname = \"k\"\n[dependencies]\nactix-web = \"4\"\nanyhow = \"1\"\naxum = \"0.8\"\nhooks = \"1\"\nitertools = \"1\"\nreqwest = \"1\"\nrusqlite = \"1\"\ntokio = \"1\"\nureq = \"1\"\n";
        let mut all = vec![("Cargo.toml", manifest)];
        all.extend_from_slice(sources);
        let mut e = entry(at);
        e.actor = "Host".into();
        Rust.analyze_files(Path::new("."), &files(&all), &e, &settings_with(catalog)).unwrap()
    }

    /// The function-level trace of `entry` (actor Host) in a crate `k` of `files`.
    fn trace_of(sources: &[(&str, &str)], at: &str) -> String {
        model_of(sources, at, "").trace_at(Level::Function).to_string()
    }

    // Rule 1, fixture exchanges/basic in Rust: a call into the workspace is an exchange; an unbound returned
    // struct takes the caller's binding's name.
    #[test]
    fn a_call_is_an_exchange_and_a_returned_struct_takes_the_callers_name() {
        let trace = trace_of(
            &[
                ("src/lib.rs", "mod app;\nmod cards;\n"),
                (
                    "src/app.rs",
                    "use crate::cards::{make_card, BusinessCard};\n\n\
                     pub fn on_submit(name: String, email: String, phone: Option<String>) -> BusinessCard {\n\
                     \x20   let card = make_card(name, email, phone);\n\
                     \x20   card\n}\n",
                ),
                (
                    "src/cards.rs",
                    "pub struct BusinessCard { pub name: String, pub email: String, pub phone: Option<String> }\n\n\
                     pub fn make_card(name: String, email: String, phone: Option<String>) -> BusinessCard {\n\
                     \x20   BusinessCard { name, email, phone }\n}\n",
                ),
            ],
            "src/app.rs#on_submit",
        );
        assert_eq!(
            trace,
            "actor Host : entry src/app.rs#on_submit\n\
             exchange actor:Host -> src/app.rs#on_submit : {email, name, phone?} -> {card}\n\
             exchange src/app.rs#on_submit -> src/cards.rs#make_card : {email, name, phone?} -> {card}\n\
             annotate src/cards.rs#make_card : creates {card} from {email, name, phone?}\n"
        );
    }

    // Rule 2, fixture identity/rename in Rust: a datum keeps its name through every binding, and a struct
    // literal handed to a call is what it holds, each named by its key.
    #[test]
    fn a_datum_keeps_one_name_through_every_binding() {
        let trace = trace_of(
            &[
                ("src/lib.rs", "mod app;\nmod store;\n"),
                (
                    "src/app.rs",
                    "use crate::store::{save, Opts, Receipt};\n\n\
                     pub fn on_save(draft: String) -> Receipt {\n\
                     \x20   let confirmation = save(draft, Opts { tag: \"note\" });\n\
                     \x20   confirmation\n}\n",
                ),
                (
                    "src/store.rs",
                    "pub struct Opts { pub tag: &'static str }\n\
                     pub struct Receipt { pub id: usize, pub tag: &'static str }\n\n\
                     pub fn save(doc: String, opts: Opts) -> Receipt {\n\
                     \x20   let receipt = persist(doc, opts.tag);\n\
                     \x20   receipt\n}\n\n\
                     fn persist(record: String, tag: &'static str) -> Receipt {\n\
                     \x20   Receipt { id: record.len(), tag }\n}\n",
                ),
            ],
            "src/app.rs#on_save",
        );
        assert_eq!(
            trace,
            "actor Host : entry src/app.rs#on_save\n\
             exchange actor:Host -> src/app.rs#on_save : {draft} -> {receipt}\n\
             exchange src/app.rs#on_save -> src/store.rs#save : {draft, tag} -> {receipt}\n\
             exchange src/store.rs#save -> src/store.rs#persist : {draft, tag} -> {receipt}\n\
             annotate src/app.rs#on_save : creates {tag}\n\
             annotate src/store.rs#persist : creates {receipt} from {draft, tag}\n\
             name draft : src/app.rs#on_save=draft src/store.rs#persist=record src/store.rs#save=doc\n\
             name receipt : src/app.rs#on_save=confirmation src/store.rs#save=receipt\n\
             name tag : src/app.rs#on_save=tag src/store.rs#persist=tag src/store.rs#save=opts.tag\n"
        );
    }

    // Rule 4, fixture annotations/projections in Rust: destructuring makes parts, a loop element is traced to
    // its collection, and an accumulator is one creation.
    #[test]
    fn projections_are_parts_and_an_accumulator_is_one_creation() {
        let trace = trace_of(
            &[
                ("src/lib.rs", "mod order;\nmod sum;\n"),
                (
                    "src/order.rs",
                    "use crate::sum::total;\n\n\
                     pub struct Item { pub price: u32 }\n\
                     pub struct Order { pub items: Vec<Item>, pub coupon: Option<String> }\n\
                     pub struct Summary { pub total: u32, pub coupon: Option<String> }\n\n\
                     pub fn summarize(order: Order) -> Summary {\n\
                     \x20   let Order { items, coupon } = order;\n\
                     \x20   let t = total(&items);\n\
                     \x20   let summary = Summary { total: t, coupon };\n\
                     \x20   summary\n}\n",
                ),
                (
                    "src/sum.rs",
                    "use crate::order::Item;\n\n\
                     pub fn total(items: &[Item]) -> u32 {\n\
                     \x20   let mut sum = 0;\n\
                     \x20   for item in items {\n\
                     \x20       sum += item.price;\n\
                     \x20   }\n\
                     \x20   sum\n}\n",
                ),
            ],
            "src/order.rs#summarize",
        );
        assert_eq!(
            trace,
            "actor Host : entry src/order.rs#summarize\n\
             exchange actor:Host -> src/order.rs#summarize : {order} -> {summary}\n\
             exchange src/order.rs#summarize -> src/sum.rs#total : {items} -> {sum}\n\
             annotate src/order.rs#summarize : creates {summary} from {coupon?, sum}\n\
             annotate src/sum.rs#total : creates {sum} from {items}\n\
             name sum : src/order.rs#summarize=t src/sum.rs#total=sum\n\
             part coupon of order\n\
             part items of order\n"
        );
    }

    // Rule 1: a method is found by its receiver's written type, `Self::new` by the impl's own type, and what a
    // constructor returns is typed by it.
    #[test]
    fn methods_are_found_by_the_receivers_type() {
        let shop = "pub struct Cart { pub items: Vec<u32> }\n\
                    impl Cart {\n\
                    \x20   pub fn new(items: Vec<u32>) -> Self { Self { items } }\n\
                    \x20   pub fn empty() -> Self { Self::new(Vec::new()) }\n\
                    \x20   pub fn total(&self) -> u32 { self.items.iter().sum() }\n}\n\
                    pub fn checkout() -> u32 {\n\
                    \x20   let cart = Cart::empty();\n\
                    \x20   let paid = cart.total();\n\
                    \x20   paid\n}\n";
        let trace = trace_of(&[("src/lib.rs", "mod shop;\n"), ("src/shop.rs", shop)], "src/shop.rs#checkout");
        for line in [
            "exchange src/shop.rs#checkout -> src/shop.rs#Cart.empty : ∅ -> {cart}",
            "exchange src/shop.rs#Cart.empty -> src/shop.rs#Cart.new : {items} -> {cart}",
            "annotate src/shop.rs#Cart.new : creates {cart} from {items}",
            "exchange src/shop.rs#checkout -> src/shop.rs#Cart.total : {cart} -> {paid}",
            "annotate src/shop.rs#Cart.total : creates {paid} from {cart}",
        ] {
            assert!(trace.contains(line), "{line}\n{trace}");
        }
    }

    // A trait object, an `impl Trait` or a type parameter may be any type with the method: a gap, not a guess.
    #[test]
    fn a_call_through_a_trait_object_or_a_type_parameter_is_a_gap() {
        let shapes = "pub trait Shape { fn area(&self) -> u32; }\n\
                      pub struct Square(pub u32);\n\
                      impl Shape for Square { fn area(&self) -> u32 { self.0 * self.0 } }\n\
                      pub fn measure(s: &dyn Shape) -> u32 { s.area() }\n\
                      pub fn measure_any<T: Shape>(t: &T) -> u32 { t.area() }\n\
                      pub fn both(s: &dyn Shape, t: &Square) -> u32 { measure(s) + measure_any(t) }\n";
        let trace = trace_of(&[("src/lib.rs", shapes)], "src/lib.rs#both");
        assert!(trace.contains("gap src/lib.rs#measure : dynamic-dispatch s.area"), "{trace}");
        assert!(trace.contains("gap src/lib.rs#measure_any : dynamic-dispatch t.area"), "{trace}");
        assert!(!trace.contains("Square.area"), "{trace}");
    }

    // Rule 1.12: a function calling itself is an exchange with itself, and is not entered again; what that call
    // gets back is nothing.
    #[test]
    fn a_recursive_call_is_not_entered_again() {
        let src = "pub fn count(n: u32) -> u32 { let m = n + 1; let k = if n == 0 { m } else { count(m) }; k }\n";
        let trace = trace_of(&[("src/lib.rs", src)], "src/lib.rs#count");
        // The recursive branch gets nothing back, so `k` is `m` alone (Rule 2.14).
        assert!(trace.contains("exchange actor:Host -> src/lib.rs#count : {n} -> {m}"), "{trace}");
        assert!(trace.contains("annotate src/lib.rs#count : creates {m} from {n}"), "{trace}");
    }

    // A crate's dependencies on other workspace packages are followed: `shared::greet` is a call into it.
    #[test]
    fn a_call_into_another_workspace_crate_is_an_exchange() {
        let fs = files(&[
            ("Cargo.toml", "[workspace]\nmembers = [\"app\", \"shared\"]\n"),
            ("app/Cargo.toml", "[package]\nname = \"app\"\n[dependencies]\nshared = { path = \"../shared\" }\n"),
            (
                "app/src/main.rs",
                "fn main() {}\nfn hello() -> String {\n    let line = shared::greet(String::from(\"world\"));\n    line\n}\n",
            ),
            ("shared/Cargo.toml", "[package]\nname = \"shared\"\n"),
            ("shared/src/lib.rs", "pub fn greet(who: String) -> String { format!(\"hello {who}\") }\n"),
        ]);
        let m = Rust.analyze_files(Path::new("."), &fs, &entry("app/src/main.rs#hello"), &settings()).unwrap();
        let trace = m.trace_at(Level::Function).to_string();
        assert!(trace.contains("exchange app/src/main.rs#hello -> shared/src/lib.rs#greet : {who} -> {line}"), "{trace}");
    }

    // Rule 1.17: a closure handed to a call outside the workspace runs where it is written, with an element of
    // the receiver, so the calls it makes are exchanges of the box that holds it.
    #[test]
    fn a_closure_handed_to_an_iterator_runs_in_its_box() {
        let src = "pub struct Item { pub price: u32 }\n\
                   fn price(item: &Item) -> u32 { item.price }\n\
                   pub fn total(items: Vec<Item>) -> u32 {\n\
                   \x20   let sum = items.iter().map(|i| price(i)).sum();\n\
                   \x20   sum\n}\n";
        let trace = trace_of(&[("src/lib.rs", src)], "src/lib.rs#total");
        assert!(trace.contains("exchange src/lib.rs#total -> src/lib.rs#price"), "{trace}");
        // `i` crosses into `price`, so it is not traced through to `items` (Rule 4.4).
        assert!(trace.contains("annotate src/lib.rs#total : creates {sum} from {i, items}"), "{trace}");
    }

    // Rule 1.17: a `fold`'s closure takes the fold's first argument as its accumulator, so a method called on an
    // untyped accumulator resolves by that argument's type; the fold hands back what the closure does.
    #[test]
    fn a_folds_accumulator_is_typed_by_its_first_argument() {
        let src = "#[derive(Default)]\npub struct Bag { pub n: u32 }\n\
                   impl Bag { fn with(self, k: u32) -> Self { Bag { n: self.n + k } } }\n\
                   pub fn collect(ks: Vec<u32>) -> Bag {\n\
                   \x20   let bag = ks.into_iter().fold(Bag::default(), |all, k| all.with(k));\n\
                   \x20   bag\n}\n";
        let trace = trace_one(src, "collect");
        has(&trace, &["exchange src/lib.rs#collect -> src/lib.rs#Bag.with : "]);
        assert!(!trace.contains("dynamic-dispatch"), "{trace}");
    }

    // `try_fold` hands back the closure's `Result` or `Option`, not the accumulator: a method called on what it
    // hands back is no method of the accumulator's type.
    #[test]
    fn a_try_folds_result_is_not_its_accumulator() {
        let src = "#[derive(Default)]\npub struct Bag { pub n: u32 }\n\
                   impl Bag {\n\
                   \x20   fn with(self, k: u32) -> Self { Bag { n: self.n + k } }\n\
                   \x20   fn is_ok(&self) -> bool { self.n > 0 }\n}\n\
                   pub fn check(ks: Vec<u32>) -> bool {\n\
                   \x20   let ok = ks.into_iter().try_fold(Bag::default(), |all, k| Ok::<_, ()>(all.with(k))).is_ok();\n\
                   \x20   ok\n}\n";
        let trace = trace_one(src, "check");
        has(&trace, &["exchange src/lib.rs#check -> src/lib.rs#Bag.with : "]);
        assert!(!trace.contains("Bag.is_ok"), "{trace}");
    }

    /// The trace of `entry` in a one-file crate.
    fn trace_one(src: &str, at: &str) -> String {
        trace_of(&[("src/lib.rs", src)], &format!("src/lib.rs#{at}"))
    }

    fn has(trace: &str, lines: &[&str]) {
        for line in lines {
            assert!(trace.contains(line), "missing {line}\n{trace}");
        }
    }

    // An entry method's receiver is no datum the actor gives, but its type still finds the methods it calls.
    #[test]
    fn an_entry_methods_receiver_is_typed() {
        let src = "pub struct Cart { pub items: Vec<u32> }\n\
                   impl Cart {\n\
                   \x20   fn total(&self) -> u32 { let t = 1; t }\n\
                   \x20   pub fn checkout(&self) -> u32 { self.total() }\n}\n";
        has(&trace_one(src, "Cart.checkout"), &["exchange src/lib.rs#Cart.checkout -> src/lib.rs#Cart.total : ∅ -> {t}"]);
    }

    #[test]
    fn every_super_climbs_a_module() {
        let src = "pub fn make(x: u32) -> u32 { let y = x + 1; y }\n\
                   pub mod a { pub mod b { pub fn go(x: u32) -> u32 { super::super::make(x) } } }\n";
        has(&trace_one(src, "a::b::go"), &["exchange src/lib.rs#a::b::go -> src/lib.rs#make : {x} -> {y}"]);
    }

    #[test]
    fn a_glob_a_module_reexports_is_followed() {
        let src = "pub mod inner { pub fn make(x: u32) -> u32 { let y = x + 1; y } }\n\
                   pub mod api { pub use crate::inner::*; }\n\
                   pub fn go(x: u32) -> u32 { api::make(x) }\n";
        has(&trace_one(src, "go"), &["exchange src/lib.rs#go -> src/lib.rs#inner::make : {x} -> {y}"]);
    }

    // Two types of one name are told apart by where they are declared, and an imported alias is the type it names.
    #[test]
    fn a_method_is_its_own_types_whatever_shares_its_name() {
        let src = "pub mod a { pub struct Item; impl Item { pub fn name(&self) -> u32 { let n = 1; n } } }\n\
                   pub mod b { pub struct Item; impl Item { pub fn name(&self) -> u32 { let m = 2; m } } }\n\
                   use b::Item as Thing;\n\
                   pub fn by_alias(t: Thing) -> u32 { t.name() }\n\
                   pub fn by_path(t: b::Item) -> u32 { t.name() }\n";
        has(&trace_one(src, "by_alias"), &["exchange src/lib.rs#by_alias -> src/lib.rs#b::Item.name : {t} -> {m}"]);
        has(&trace_one(src, "by_path"), &["exchange src/lib.rs#by_path -> src/lib.rs#b::Item.name : {t} -> {m}"]);
    }

    // A `let` in a block, or a closure's parameter, hides an outer name only inside it.
    #[test]
    fn an_inner_binding_ends_with_its_scope() {
        let src = "pub fn f(x: u32, y: u32) -> u32 { { let x = y; } x }\n\
                   pub fn g(y: u32, v: Vec<u32>) -> u32 { let _s: u32 = v.iter().map(|y| *y).sum(); y }\n";
        has(&trace_one(src, "f"), &["exchange actor:Host -> src/lib.rs#f : {x, y} -> {x}"]);
        has(&trace_one(src, "g"), &["exchange actor:Host -> src/lib.rs#g : {v, y} -> {y}"]);
    }

    #[test]
    fn nothing_after_a_return_runs() {
        let src = "pub fn helper(x: u32) -> u32 { x }\n\
                   #[allow(unreachable_code)]\n\
                   pub fn entry(a: u32, b: u32) -> u32 { return a; helper(b) }\n";
        let trace = trace_one(src, "entry");
        has(&trace, &["exchange actor:Host -> src/lib.rs#entry : {a, b} -> {a}"]);
        assert!(!trace.contains("helper"), "{trace}");
    }

    // A bound choice is made from what chose it too (Rules 2.14 and 4.1).
    #[test]
    fn a_bound_choice_is_made_from_its_condition() {
        let src = "pub fn decide(n: u32) -> bool { let flag = n > 3; flag }\n\
                   pub fn entry(n: u32, a: u32, b: u32) -> u32 { let chosen = if decide(n) { a } else { b }; chosen }\n";
        has(
            &trace_one(src, "entry"),
            &[
                "exchange src/lib.rs#entry -> src/lib.rs#decide : {n} -> {flag}",
                "annotate src/lib.rs#entry : creates {chosen} from {a, b, flag}",
            ],
        );
    }

    #[test]
    fn a_unit_struct_is_a_value() {
        let src = "pub struct Marker;\npub fn entry() -> Marker { Marker }\n";
        has(&trace_one(src, "entry"), &["exchange actor:Host -> src/lib.rs#entry : ∅ -> {Marker}"]);
    }

    #[test]
    fn a_break_hands_its_value_to_its_loop() {
        let src = "pub fn transform(x: u32) -> u32 { let y = x + 1; y }\n\
                   pub fn entry(x: u32) -> u32 { 'outer: loop { loop { break 'outer transform(x); } } }\n";
        has(
            &trace_one(src, "entry"),
            &["exchange actor:Host -> src/lib.rs#entry : {x} -> {y}", "exchange src/lib.rs#entry -> src/lib.rs#transform : {x} -> {y}"],
        );
    }

    // Each arm starts from what the names held before it, and an `if` without `else` keeps the path that skips it.
    #[test]
    fn branches_start_alike_and_merge() {
        let by_if = "pub fn entry(flag: bool, a: u32, b: u32) -> u32 { let mut x = a; if flag { x = b; } x }\n";
        has(&trace_one(by_if, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, b, flag} -> {a, b}"]);
        let by_match = "pub fn entry(flag: bool, a: u32, b: u32, c: u32) -> u32 {\n\
                        \x20   let mut x = a;\n\
                        \x20   match flag { true => { x = b; } false => { x = c; } }\n\
                        \x20   x\n}\n";
        has(&trace_one(by_match, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, b, c, flag} -> {b, c}"]);
    }

    // A method no workspace type or trait has is the standard library's, whatever the receiver: no gap.
    #[test]
    fn a_method_nothing_in_the_workspace_has_is_no_gap() {
        let src = "pub fn entry<T: Clone>(t: T) -> T { t.clone() }\n";
        let trace = trace_one(src, "entry");
        assert!(!trace.contains("gap "), "{trace}");
    }

    // What a name holds when a `break` leaves the loop is what it holds after the loop; a `while` may not run.
    #[test]
    fn what_a_break_leaves_reaches_the_loops_end() {
        let by_loop = "pub fn entry(c: bool, a: u32, b: u32) -> u32 { let mut x = a; loop { if c { x = b; break; } } x }\n";
        has(&trace_one(by_loop, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, b, c} -> {b}"]);
        let by_while = "pub fn entry(c: bool, a: u32, b: u32) -> u32 { let mut x = a; while c { x = b; break; } x }\n";
        has(&trace_one(by_while, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, b, c} -> {a, b}"]);
    }

    // A `break` leaves the loop's own bindings behind, and the code after a loop runs when a `break` reaches it,
    // whatever the rest of the body does.
    #[test]
    fn a_break_leaves_its_scopes_and_reaches_past_a_return() {
        let scoped = "pub fn entry(c: bool, a: u32, b: u32, xs: Vec<u32>) -> u32 {\n\
                      \x20   let x = a;\n\
                      \x20   for _i in xs.iter() { let x = b; if c { break; } }\n\
                      \x20   x\n}\n";
        has(&trace_one(scoped, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, b, c, xs} -> {a}"]);
        let returning = "pub fn entry(c: bool, a: u32, b: u32) -> u32 { let mut x = a; loop { if c { x = b; break; } return a; } x }\n";
        has(&trace_one(returning, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, b, c} -> {a, b}"]);
    }

    // A `continue` runs a `loop` again: it never reaches the code after the loop.
    #[test]
    fn a_continue_does_not_leave_a_loop() {
        let src = "pub fn after(x: u32) -> u32 { x }\n\
                   #[allow(unreachable_code)]\n\
                   pub fn entry(c: bool, x: u32) -> u32 { loop { if c { continue; } return x; } after(x) }\n";
        let trace = trace_one(src, "entry");
        assert!(!trace.contains("#after"), "{trace}");
        // Nor does a `loop` no `break` leaves.
        let endless = "pub fn work(x: u32) -> u32 { x }\npub fn after(x: u32) -> u32 { x }\n\
                       #[allow(unreachable_code)]\n\
                       pub fn entry(x: u32) -> u32 { loop { work(x); } after(x) }\n";
        let trace = trace_one(endless, "entry");
        assert!(!trace.contains("#after"), "{trace}");
    }

    // A condition runs on every way through its `if`, the `else` included.
    #[test]
    fn a_condition_runs_before_either_branch() {
        let src = "pub fn entry(c: bool, a: u32, b: u32) -> u32 { let mut x = a; if { x = b; c } { 1 } else { 2 }; x }\n";
        has(&trace_one(src, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, b, c} -> {b}"]);
    }

    // Rule 1.12: a closure called where it is written runs in the box that holds it.
    #[test]
    fn a_closure_called_where_it_is_written_runs() {
        let src = "pub fn transform(x: u32) -> u32 { let y = x + 1; y }\n\
                   pub fn entry(input: u32) -> u32 { let out = (|v: u32| transform(v))(input); out }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#transform : {input} -> {y}"]);
    }

    // A workspace function is entered even when a built-in shortcut has its name.
    #[test]
    fn a_workspace_box_new_is_entered() {
        let src = "pub struct Box<T>(T);\n\
                   impl<T> Box<T> { pub fn new(x: T) -> Self { let b = Box(x); b } }\n\
                   pub fn entry(x: u32) -> Box<u32> { Box::new(x) }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#Box.new : {x} -> {b}"]);
    }

    // A trait object's method may be any implementation's: a gap, never its default body, and a gap even when
    // the trait only declares it.
    #[test]
    fn a_trait_object_is_never_its_default_method() {
        let src = "pub trait Shape { fn area(&self) -> u32 { let a = 1; a } }\n\
                   pub trait Named { fn name(&self) -> u32; }\n\
                   pub fn measure(s: &dyn Shape) -> u32 { s.area() }\n\
                   pub fn label(n: &dyn Named) -> u32 { n.name() }\n";
        let trace = trace_one(src, "measure");
        has(&trace, &["gap src/lib.rs#measure : dynamic-dispatch s.area"]);
        assert!(!trace.contains("Shape.area"), "{trace}");
        has(&trace_one(src, "label"), &["gap src/lib.rs#label : dynamic-dispatch n.name"]);
    }

    // An inherent method is called before a trait's of the same name, whichever is written first.
    #[test]
    fn an_inherent_method_comes_before_a_traits() {
        let src = "pub trait Tr { fn value(&self) -> u32; }\npub struct S;\n\
                   impl Tr for S { fn value(&self) -> u32 { let t = 1; t } }\n\
                   impl S { pub fn value(&self) -> u32 { let i = 2; i } }\n\
                   pub fn entry(s: S) -> u32 { s.value() }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#S.value : {s} -> {i}"]);
    }

    // A value made by a path is of the type that path names, not of another type of its last name.
    #[test]
    fn a_value_made_by_a_path_is_of_that_paths_type() {
        let src = "pub mod a { pub struct Item; impl Item { pub fn name(&self) -> u32 { let n = 1; n } } }\n\
                   pub mod b { pub struct Item; impl Item { pub fn name(&self) -> u32 { let m = 2; m } } }\n\
                   pub fn unit() -> u32 { let item = b::Item; item.name() }\n\
                   pub fn literal() -> u32 { let item = b::Item {}; item.name() }\n";
        has(&trace_one(src, "unit"), &["exchange src/lib.rs#unit -> src/lib.rs#b::Item.name : {item} -> {m}"]);
        has(&trace_one(src, "literal"), &["exchange src/lib.rs#literal -> src/lib.rs#b::Item.name : {item} -> {m}"]);
    }

    // An entry's destructured binding is of its field's type, not of the whole parameter's.
    #[test]
    fn an_entry_binding_is_of_its_fields_type() {
        let src = "pub struct Worker;\nimpl Worker { pub fn run(&self) -> u32 { let w = 1; w } }\n\
                   pub struct Container { pub worker: Worker }\n\
                   impl Container { pub fn run(&self) -> u32 { let c = 2; c } }\n\
                   pub fn entry(Container { worker }: Container) -> u32 { worker.run() }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#Worker.run : {worker} -> {w}"]);
    }

    // An impl's type parameters are type parameters of its methods too.
    #[test]
    fn an_impls_type_parameter_may_be_any_type() {
        let src = "pub trait Shape { fn area(&self) -> u32; }\npub struct Holder<T> { pub item: T }\n\
                   impl<T: Shape> Holder<T> { pub fn total(&self) -> u32 { self.item.area() } }\n";
        has(&trace_one(src, "Holder.total"), &["gap src/lib.rs#Holder.total : dynamic-dispatch self.item.area"]);
    }

    #[test]
    fn a_function_returning_unit_hands_back_nothing() {
        let src = "pub fn entry(s: String) { drop(s) }\n";
        has(&trace_one(src, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {s} -> ∅"]);
    }

    #[test]
    fn an_err_pattern_is_of_the_error_type() {
        let src = "pub struct Good;\nimpl Good { pub fn name(&self) -> u32 { let g = 1; g } }\n\
                   pub struct Bad;\nimpl Bad { pub fn name(&self) -> u32 { let e = 2; e } }\n\
                   pub fn entry(r: Result<Good, Bad>) -> u32 { match r { Ok(v) => v.name(), Err(x) => x.name() } }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#Bad.name : {r} -> {e}"]);
    }

    #[test]
    fn a_cast_is_of_its_target_type() {
        let src = "pub trait Shape { fn area(&self) -> u32; }\npub struct Square;\n\
                   impl Shape for Square { fn area(&self) -> u32 { let a = 1; a } }\n\
                   pub fn entry(square: Square) -> u32 { let s = &square as &dyn Shape; s.area() }\n";
        let trace = trace_one(src, "entry");
        has(&trace, &["gap src/lib.rs#entry : dynamic-dispatch s.area"]);
        assert!(!trace.contains("Square.area"), "{trace}");
    }

    // An async block's `return` ends the block, not the function around it.
    #[test]
    fn an_async_blocks_return_is_its_own() {
        let src = "#[allow(unreachable_code)]\npub fn entry(a: u32, b: u32) -> u32 { let _f = async { return a; }; b }\n";
        has(&trace_one(src, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, b} -> {b}"]);
    }

    #[test]
    fn an_if_let_choice_is_made_from_what_it_matches() {
        let src =
            "pub fn entry(input: Option<u32>, a: u32, b: u32) -> u32 { let chosen = if let Some(_) = input { a } else { b }; chosen }\n";
        has(&trace_one(src, "entry"), &["annotate src/lib.rs#entry : creates {chosen} from {a, b, input?}"]);
    }

    #[test]
    fn a_binary_operation_reads_its_left_side_first() {
        let src = "pub fn entry(a: u32, b: u32) -> u32 { let mut x = a; let result = { x = b; x } + x; result }\n";
        has(&trace_one(src, "entry"), &["annotate src/lib.rs#entry : creates {result} from {b}"]);
    }

    // The right side of `&&` may not run: after it a name holds what either way left in it.
    #[test]
    fn the_right_side_of_and_may_not_run() {
        let src = "pub fn entry(flag: bool, a: u32, b: u32) -> u32 { let mut x = a; let _ = flag && { x = b; true }; x }\n";
        has(&trace_one(src, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, b, flag} -> {a, b}"]);
    }

    // What a let chain binds after `&&` holds in the `then` branch; a cast to `_` keeps the type it had.
    #[test]
    fn a_let_chain_binds_for_its_branch_and_a_cast_to_any_type_keeps_its_own() {
        let chain = "pub struct Y;\nimpl Y { pub fn m(&self) -> u32 { let k = 1; k } }\n\
                     pub fn entry(a: bool, b: Option<Y>) -> u32 { if a && let Some(y) = b { y.m() } else { 0 } }\n";
        has(&trace_one(chain, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#Y.m : {b?} -> {k}"]);
        // A name a let chain binds hides the outer one in its branch.
        let shadow = "pub fn entry(c: bool, a: u32, opt: Option<u32>) -> u32 { let x = a; if c && let Some(x) = opt { x } else { 0 } }\n";
        has(&trace_one(shadow, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, c, opt?} -> {0, opt?}"]);
        let twice = "pub fn entry(a: Option<u32>, b: Option<u32>) -> u32 { if let Some(x) = a && let Some(x) = b { x } else { 0 } }\n";
        has(&trace_one(twice, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a?, b?} -> {0, b?}"]);
        // A name the right side binds in a block of its own is not one it binds for the branch.
        let inner = "pub fn entry(c: bool, a: u32, b: u32) -> u32 { let mut x = a; let _ = c && { x = b; let x = 1; x > 0 }; x }\n";
        has(&trace_one(inner, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, b, c} -> {a, b}"]);
        let cast = "pub struct Square;\nimpl Square { pub fn area(&self) -> u32 { let a = 1; a } }\n\
                    pub fn entry(sq: Square) -> u32 { let s = sq as _; s.area() }\n";
        has(&trace_one(cast, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#Square.area : {sq} -> {a}"]);
    }

    // A type written by a path the workspace does not declare is an outside type, whatever its last name.
    #[test]
    fn an_outside_type_is_not_a_workspace_type_of_its_name() {
        let src = "pub struct Worker;\nimpl Worker { pub fn run(&self) -> u32 { let r = 1; r } }\n\
                   pub struct Client { pub worker: Worker }\nimpl Client { pub fn send(&self) -> u32 { let s = 1; s } }\n\
                   pub fn entry(c: sdk::Client) -> u32 { c.send() + c.worker.run() }\n";
        let trace = trace_one(src, "entry");
        assert!(!trace.contains("src/lib.rs#Client.send"), "{trace}");
        assert!(!trace.contains("src/lib.rs#Worker.run"), "{trace}");
    }

    #[test]
    fn an_entry_tuple_struct_pattern_types_its_bindings() {
        let src = "pub struct Worker;\nimpl Worker { pub fn run(&self) -> u32 { let r = 1; r } }\n\
                   pub struct Container(pub u8, pub Worker);\n\
                   pub fn entry(Container(_, worker): Container) -> u32 { worker.run() }\n\
                   pub fn rest(Container(.., worker): Container) -> u32 { worker.run() }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#Worker.run : {worker} -> {r}"]);
        has(&trace_one(src, "rest"), &["exchange src/lib.rs#rest -> src/lib.rs#Worker.run : {worker} -> {r}"]);
    }

    // A `let` with no value still declares its name, of its written type.
    #[test]
    fn a_let_without_a_value_declares_its_name() {
        let typed = "pub struct Worker;\nimpl Worker { pub fn run(&self) -> u32 { let r = 1; r } }\n\
                     pub fn entry(x: u32) -> u32 { let worker: Worker; worker = make(x); worker.run() }\n";
        has(&trace_one(typed, "entry"), &["-> src/lib.rs#Worker.run : "]);
        let shadow = "pub fn entry(a: u32, b: u32) -> u32 { let y = a; { let y; y = b; let _ = y; } y }\n";
        has(&trace_one(shadow, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, b} -> {a}"]);
    }

    // Once a part of an expression ends the path, nothing after it runs.
    #[test]
    fn nothing_after_an_ending_operand_runs() {
        let src = "pub fn combine(a: u32, b: u32) -> u32 { let c = a + b; c }\n\
                   pub fn call(a: u32, b: u32) -> u32 { combine({ return a; }, { return b; }) }\n\
                   pub fn cond(a: u32, b: u32) -> u32 { if (return a) { b } else { b } }\n\
                   pub fn scrutinee(a: u32, b: u32) -> u32 { match (return a) { _ => b } }\n\
                   pub fn diverge(a: u32, b: u32) -> u32 { let Some(x) = (return a) else { return b }; combine(x, b) }\n";
        for at in ["call", "cond", "scrutinee", "diverge"] {
            let trace = trace_one(src, at);
            has(&trace, &[&format!("exchange actor:Host -> src/lib.rs#{at} : {{a, b}} -> {{a}}")]);
            assert!(!trace.contains("#combine"), "{trace}");
        }
    }

    // An empty collection is still a value.
    #[test]
    fn an_empty_collection_is_a_value() {
        for body in ["let items = []; items", "let r = ..; r", "let xs = vec![]; xs"] {
            let trace = trace_one(&format!("pub fn entry() -> Vec<u32> {{ {body} }}\n"), "entry");
            assert!(!trace.contains("-> ∅"), "{body}\n{trace}");
        }
        let unit = trace_one("pub fn entry() { let u = (); u }\n", "entry");
        has(&unit, &["-> ∅"]);
    }

    // A break in an `if let` leaves the names it bound behind.
    #[test]
    fn a_break_in_an_if_let_leaves_its_bindings() {
        let src = "pub fn entry(a: u32, opt: Option<u32>) -> u32 { let x = a; loop { if let Some(x) = opt { let _ = x; break; } } x }\n";
        has(&trace_one(src, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, opt?} -> {a}"]);
    }

    // A workspace type comes before a standard holder of the same name.
    #[test]
    fn a_workspace_type_named_like_a_holder_is_the_workspaces() {
        let src = "pub struct Box<T>(T);\nimpl<T> Box<T> { pub fn value(&self) -> u32 { let v = 1; v } }\n\
                   pub fn entry(b: Box<u32>) -> u32 { b.value() }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#Box.value : {b} -> {v}"]);
    }

    #[test]
    fn a_qualified_option_parameter_is_optional() {
        has(
            &trace_one("pub fn entry(x: std::option::Option<String>) {}\n", "entry"),
            &["exchange actor:Host -> src/lib.rs#entry : {x?} -> ∅"],
        );
    }

    // A type that implements a trait without overriding a method runs the trait's own body.
    #[test]
    fn a_concrete_receiver_runs_a_traits_default_body() {
        let src = "pub trait T { fn run(&self) -> u32 { let k = 1; k } }\npub struct S;\nimpl T for S {}\n\
                   pub fn entry(s: S) -> u32 { s.run() }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#T.run : {s} -> {k}"]);
    }

    #[test]
    fn a_tuple_is_typed_by_its_elements() {
        let src = "pub struct Worker;\nimpl Worker { pub fn run(&self) -> u32 { let r = 1; r } }\n\
                   pub fn entry((worker, _): (Worker, u32)) -> u32 { worker.run() }\n\
                   pub fn field(p: (u32, Worker)) -> u32 { p.1.run() }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#Worker.run : {worker} -> {r}"]);
        has(&trace_one(src, "field"), &["exchange src/lib.rs#field -> src/lib.rs#Worker.run : "]);
    }

    #[test]
    fn a_call_that_never_returns_ends_the_path() {
        let src = "pub fn die() -> ! { loop {} }\npub fn after(x: u32) -> u32 { let y = x + 1; y }\n\
                   pub fn entry(x: u32) -> u32 { die(); after(x) }\n";
        let trace = trace_one(src, "entry");
        assert!(!trace.contains("#after"), "{trace}");
    }

    #[test]
    fn a_choice_in_parentheses_is_still_bound() {
        let src = "pub fn entry(flag: bool, a: u32, b: u32) -> u32 { let chosen = (if flag { a } else { b }); chosen }\n";
        has(&trace_one(src, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, b, flag} -> {chosen}"]);
    }

    // `?` hands on what succeeded, of the type inside.
    #[test]
    fn a_try_hands_on_the_inner_type() {
        let src = "pub struct Worker;\nimpl Worker { pub fn run(&self) -> u32 { let r = 1; r } }\n\
                   pub fn entry(worker: Option<Worker>) -> Option<u32> { let w = worker?; Some(w.run()) }\n";
        has(&trace_one(src, "entry"), &["-> src/lib.rs#Worker.run : "]);
    }

    // A `while` leaves after its condition has run, and not at all when the condition ends the path.
    #[test]
    fn a_while_leaves_after_its_condition() {
        let src = "pub fn after(x: u32) -> u32 { let y = x + 1; y }\n\
                   pub fn entry(a: u32, b: u32, c: bool) -> u32 { let mut x = a; while { x = b; c } {} x }\n\
                   pub fn ret(a: u32, b: u32) -> u32 { while (return a) {} after(b) }\n";
        has(&trace_one(src, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a, b, c} -> {b}"]);
        let ret = trace_one(src, "ret");
        assert!(!ret.contains("#after"), "{ret}");
    }

    #[test]
    fn a_compound_assignment_keeps_what_its_target_held() {
        let trace = trace_one("pub fn entry(a: u32, b: u32) -> u32 { let mut x = a; x += b; x }\n", "entry");
        has(&trace, &["exchange actor:Host -> src/lib.rs#entry : {a, b} -> {x}"]);
    }

    // What picks a place an assignment writes to runs, after the value.
    #[test]
    fn an_assignments_index_runs() {
        let src = "pub fn index(n: usize) -> usize { let i = n + 1; i }\n\
                   pub fn entry(n: usize, v: u32) -> [u32; 2] { let mut xs = [0, 0]; xs[index(n)] = v; xs }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#index : {n} -> {i}"]);
    }

    // Two impls on one line each walk their own method.
    #[test]
    fn a_method_on_a_shared_line_is_its_own_impls() {
        let src = "pub struct A;\npub struct B;\n\
                   impl A { pub fn run(&self) -> u32 { let a = 1; a } } impl B { pub fn run(&self) -> u32 { let b = 2; b } }\n\
                   pub fn entry(x: B) -> u32 { x.run() }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#B.run : {x} -> {b}"]);
    }

    #[test]
    fn an_entry_at_binding_and_array_pattern_type_what_they_bind() {
        let src = "pub struct Worker;\nimpl Worker { pub fn run(&self) -> u32 { let r = 1; r } }\n\
                   pub struct Container { pub worker: Worker }\n\
                   pub fn entry(whole @ Container { worker }: Container) -> u32 { worker.run() }\n\
                   pub fn array([worker]: [Worker; 1]) -> u32 { worker.run() }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#Worker.run : "]);
        has(&trace_one(src, "array"), &["exchange src/lib.rs#array -> src/lib.rs#Worker.run : "]);
    }

    // A trait's provided body run for a concrete type has that type for `Self`.
    #[test]
    fn a_provided_methods_self_is_its_receivers_type() {
        let src = "pub trait T { fn same(self) -> Self { self } }\npub struct S;\n\
                   impl S { pub fn value(&self) -> u32 { let v = 1; v } }\nimpl T for S {}\n\
                   pub fn entry(s: S) -> u32 { s.same().value() }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#S.value : "]);
    }

    #[test]
    fn a_let_annotated_any_type_keeps_its_own() {
        let src = "pub struct Worker;\nimpl Worker { pub fn run(&self) -> u32 { let r = 1; r } }\n\
                   pub fn entry() -> u32 { let w: _ = Worker; w.run() }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#Worker.run : "]);
    }

    // Each alternative of an or-pattern may bind a name from a different part.
    #[test]
    fn an_or_pattern_binds_from_every_alternative() {
        let trace = trace_one("pub fn entry(p: (u32, u32)) -> u32 { match p { (x, 0) | (0, x) => x, _ => 0 } }\n", "entry");
        assert_eq!(trace.matches("\npart ").count(), 2, "{trace}");
    }

    // Once the path ends in a loop's iterable, a return's or a break's operand, nothing after runs.
    #[test]
    fn nothing_after_an_ending_jump_operand_runs() {
        let src = "pub fn die() -> ! { loop {} }\npub fn after(x: u32) -> u32 { let y = x + 1; y }\n\
                   pub fn iter(a: u32, b: u32) -> u32 { for _ in (return a) {} after(b) }\n\
                   pub fn brk(x: u32) -> u32 { loop { break die(); }; after(x) }\n";
        for at in ["iter", "brk"] {
            let trace = trace_one(src, at);
            assert!(!trace.contains("#after"), "{trace}");
        }
        let ret = "pub struct S { pub field: u32 }\npub fn entry(a: u32) -> S { return S { field: return a }; }\n";
        has(&trace_one(ret, "entry"), &["exchange actor:Host -> src/lib.rs#entry : {a} -> {a}"]);
    }

    #[test]
    fn an_enum_variant_is_a_value_of_its_enum() {
        let src = "pub enum Kind { A, B(u32) }\nimpl Kind { pub fn code(&self) -> u32 { let c = 1; c } }\n\
                   pub fn entry() -> Kind { Kind::A }\npub fn wrap(x: u32) -> u32 { Kind::B(x).code() }\n";
        let unit = trace_one(src, "entry");
        assert!(!unit.contains("-> ∅"), "{unit}");
        has(&trace_one(src, "wrap"), &["exchange src/lib.rs#wrap -> src/lib.rs#Kind.code : "]);
    }

    // A callee that is not a path runs before the arguments.
    #[test]
    fn a_callee_runs_before_its_arguments() {
        let src = "pub fn helper(x: u32) -> u32 { x }\n\
                   pub fn entry(a: u32, b: u32) -> u32 { let mut x = a; let out = ({ x = b; helper })(x); out }\n";
        has(&trace_one(src, "entry"), &["creates {out} from {b}"]);
    }

    // A call through a local of a callable type is dynamic: what it hands back is made by no box.
    #[test]
    fn a_call_through_a_callable_parameter_is_dynamic() {
        let src = "pub fn generic<F: Fn(u32) -> u32>(f: F, x: u32) -> u32 { let out = f(x); out }\n\
                   pub fn object(f: &dyn Fn(u32) -> u32, x: u32) -> u32 { let out = f(x); out }\n";
        for at in ["generic", "object"] {
            let trace = trace_one(src, at);
            has(&trace, &["dynamic-dispatch", "unbalanced {out}"]);
        }
    }

    #[test]
    fn a_struct_named_like_a_trait_elsewhere_is_not_dynamic() {
        let src = "pub mod a { pub trait Item { fn run(&self) -> u32; } }\n\
                   pub mod b { pub struct Item; impl Item { pub fn run(&self) -> u32 { let r = 1; r } } }\n\
                   pub fn entry(x: b::Item) -> u32 { x.run() }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#b::Item.run : "]);
    }

    // Names are captured only from a formatting macro's format string.
    #[test]
    fn only_a_format_string_captures_names() {
        for body in ["let v = vec![\"{input}\"]; v", "let v = format!(\"{}\", \"{input}\"); v"] {
            let trace = trace_one(&format!("pub fn entry(input: u32) -> String {{ {body} }}\n"), "entry");
            assert!(!trace.contains("from {input}"), "{body}\n{trace}");
        }
        let fmt = trace_one("pub fn entry(input: u32) -> String { let v = format!(\"{input}\"); v }\n", "entry");
        has(&fmt, &["from {input}"]);
    }

    // Only `Self` in a provided method's return type is the receiver's; the rest is read where the trait is.
    #[test]
    fn a_provided_methods_other_types_are_the_traits() {
        let src = "pub mod t { pub struct Item; impl Item { pub fn run(&self) -> u32 { let r = 1; r } }\n\
                   pub trait T { fn item(&self) -> Item { Item } } }\n\
                   pub mod s { pub struct S; impl crate::t::T for S {} }\npub struct Item;\n\
                   pub fn entry(x: s::S) -> u32 { x.item().run() }\n";
        has(&trace_one(src, "entry"), &["exchange src/lib.rs#entry -> src/lib.rs#t::Item.run : "]);
    }

    // A macro not known to take no format string still captures from its literals.
    #[test]
    fn an_unknown_macro_still_captures_names() {
        for mac in ["anyhow", "my_macro"] {
            let trace = trace_one(&format!("pub fn entry(input: u32) -> u32 {{ let e = {mac}!(\"{{input}}\"); e }}\n"), "entry");
            has(&trace, &["creates {e} from {input}"]);
        }
    }

    // A path on an enum that is not one of its variants (an associated constant) is not a value of the enum.
    #[test]
    fn an_enums_associated_item_is_not_a_variant() {
        let src = "pub enum Kind { A }\nimpl Kind { pub const MAX: u32 = 1; }\npub fn entry() -> u32 { let m = Kind::MAX; m }\n";
        has(&trace_one(src, "entry"), &["exchange actor:Host -> src/lib.rs#entry : ∅ -> ∅"]);
    }

    #[test]
    fn a_closure_in_parentheses_runs() {
        let src = "pub fn price(i: u32) -> u32 { let p = i + 1; p }\n\
                   pub fn entry(items: Vec<u32>) -> Vec<u32> { items.into_iter().map((|i| price(i))).collect() }\n";
        has(&trace_one(src, "entry"), &["-> src/lib.rs#price : "]);
    }

    // Rule 9.3: what a dynamic call hands back is made by no box, so a box passing it on is unbalanced.
    #[test]
    fn a_dynamic_calls_result_is_made_by_nothing() {
        let src = "pub trait Shape { fn area(&self) -> u32; }\npub fn measure(s: &dyn Shape) -> u32 { let a = s.area(); a }\n";
        let trace = trace_one(src, "measure");
        has(&trace, &["unbalanced {a}"]);
        assert!(!trace.contains("creates {a}"), "{trace}");
    }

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
        let mut sited = entry("src/main.rs#main");
        sited.site = Some("src/main.rs:3".into());
        let health = Rust.check(
            &dir,
            &[("todo".into(), entry("src/main.rs#main")), ("gone".into(), entry("src/main.rs#old")), ("sited".into(), sited)],
            &Catalog::default(),
        );
        std::fs::remove_dir_all(&dir).unwrap();
        let [one] = s.as_slice() else { panic!("{s:?}") };
        assert_eq!((one.id.as_str(), one.entry.entry.as_str(), one.at.as_str()), ("todo-cli", "src/main.rs#main", "src/main.rs:3"));
        assert_eq!(one.package.as_deref(), Some("todo-cli"));
        let health = health.unwrap();
        assert!(health[0].problem.is_none());
        assert!(health[1].problem.is_some());
        assert!(health[2].problem.as_deref().is_some_and(|p| p.starts_with("src/main.rs:3")), "{:?}", health[2]);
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
        let files = Files::load(&root, &Rust).unwrap();
        let m = Rust.analyze_files(&root, &files, &entry("crates/flowmap-cli/src/main.rs#main"), &settings()).unwrap();
        let trace = m.trace_at(Level::Function).to_string();
        assert!(trace.contains("exchange crates/flowmap-cli/src/main.rs#main -> crates/flowmap-cli/src/main.rs#run : {args}"), "{trace}");
    }

    #[test]
    fn an_entry_two_trait_impls_share_is_ambiguous() {
        let src = "pub struct T;\ntrait A { fn run(&self); }\ntrait B { fn run(&self); }\n\
                   impl A for T { fn run(&self) {} }\nimpl B for T { fn run(&self) {} }\n";
        let fs = files(&[("Cargo.toml", "[package]\nname = \"k\"\n"), ("src/lib.rs", src)]);
        let Err(AnalyzeError::EntryNotFound(why)) = Rust.analyze_files(Path::new("."), &fs, &entry("src/lib.rs#T.run"), &settings()) else {
            panic!("an ambiguous entry must not pick one")
        };
        assert!(why.contains("ambiguous") && why.contains("impl A at src/lib.rs:4") && why.contains("impl B at src/lib.rs:5"), "{why}");
    }

    #[test]
    fn a_test_only_twin_leaves_the_real_main_the_entry() {
        let src = "#[cfg(not(test))]\nfn main() {}\n#[cfg(test)]\nfn main() {}\n";
        let fs = files(&[("Cargo.toml", "[package]\nname = \"k\"\n"), ("src/main.rs", src)]);
        let m = Rust.analyze_files(Path::new("."), &fs, &entry("src/main.rs#main"), &settings()).unwrap();
        assert_eq!(m.code_of("src/main.rs#main").as_deref(), Some("src/main.rs:2"));
        let s = suggestions(&read(&fs), &fs);
        assert_eq!(s.iter().map(|s| s.entry.entry.as_str()).collect::<Vec<_>>(), ["src/main.rs#main"]);
    }

    #[test]
    fn a_name_given_in_the_app_renames_an_entry_parameter() {
        let mut s = settings();
        s.names.0.insert("src/store.rs#Store.add=title".into(), "headline".into());
        let m = Rust.analyze_files(Path::new("."), &files(&APP), &entry("src/store.rs#Store.add"), &s).unwrap();
        let trace = m.trace_at(Level::Function).to_string();
        assert!(trace.contains("exchange actor:User -> src/store.rs#Store.add : {headline} -> ∅"), "{trace}");
    }

    #[test]
    fn a_destructured_parameter_gives_what_it_binds() {
        let fs = files(&[("Cargo.toml", "[package]\nname = \"k\"\n"), ("src/lib.rs", "pub fn f((a, b): (u8, u8)) {}")]);
        let m = Rust.analyze_files(Path::new("."), &fs, &entry("src/lib.rs#f"), &settings()).unwrap();
        let trace = m.trace_at(Level::Function).to_string();
        assert!(trace.contains("exchange actor:User -> src/lib.rs#f : {a, b} -> ∅"), "{trace}");
    }

    #[test]
    fn suggestions_have_one_per_entry_and_ids_apart_across_crates() {
        let fs = files(&[
            (
                "a/Cargo.toml",
                "[package]\nname = \"a\"\n[[bin]]\nname = \"tool\"\npath = \"src/t.rs\"\n[[bin]]\nname = \"twin\"\npath = \"src/t.rs\"\n",
            ),
            ("a/src/t.rs", "fn main() {}"),
            ("b/Cargo.toml", "[package]\nname = \"b\"\n"),
            ("b/src/bin/tool.rs", "fn main() {}"),
        ]);
        let s = suggestions(&read(&fs), &fs);
        let got: Vec<(&str, &str)> = s.iter().map(|s| (s.id.as_str(), s.entry.entry.as_str())).collect();
        assert_eq!(got, [("a-tool", "a/src/t.rs#main"), ("b-tool", "b/src/bin/tool.rs#main")]);
    }

    #[test]
    fn a_binary_dropped_for_sharing_a_file_does_not_make_ids_carry_packages() {
        let fs = files(&[
            (
                "a/Cargo.toml",
                "[package]\nname = \"a\"\n[[bin]]\nname = \"tool\"\npath = \"src/t.rs\"\n[[bin]]\nname = \"twin\"\npath = \"src/t.rs\"\n",
            ),
            ("a/src/t.rs", "fn main() {}"),
            ("b/Cargo.toml", "[package]\nname = \"b\"\n"),
            ("b/src/bin/twin.rs", "fn main() {}"),
        ]);
        let ids: Vec<String> = suggestions(&read(&fs), &fs).into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["tool", "twin"]);
    }

    #[test]
    fn a_main_per_platform_is_not_suggested_and_ids_stay_unique() {
        let fs = files(&[
            ("a/Cargo.toml", "[package]\nname = \"a\"\n"),
            ("a/src/main.rs", "#[cfg(unix)]\nfn main() {}\n#[cfg(windows)]\nfn main() {}\n"),
            ("b/Cargo.toml", "[package]\nname = \"b\"\n"),
            ("b/src/bin/foo-bar.rs", "fn main() {}"),
            ("b/src/bin/foo_bar.rs", "fn main() {}"),
        ]);
        let ids: Vec<String> = suggestions(&read(&fs), &fs).into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["foo-bar", "foo-bar-2"]);
    }

    // Rule 5, fixture mutation/through-callees in Rust: a field changed two calls down is what each call gets back,
    // and each box updates it from what it handed down.
    #[test]
    fn a_mutation_through_callees_is_got_back_by_every_caller_that_passed_it() {
        let src = "pub struct Canvas { pub lines: Vec<String> }\n\
                   pub fn on_render(items: Vec<String>) -> Canvas {\n\
                   \x20   let mut canvas = Canvas { lines: Vec::new() };\n\
                   \x20   paint(&mut canvas, &items);\n\
                   \x20   canvas\n}\n\
                   fn paint(canvas: &mut Canvas, items: &[String]) {\n\
                   \x20   for item in items { add_line(canvas, item); }\n}\n\
                   fn add_line(canvas: &mut Canvas, item: &String) {\n\
                   \x20   canvas.lines.push(item.clone());\n}\n";
        let trace = trace_one(src, "on_render");
        has(
            &trace,
            &[
                "exchange actor:Host -> src/lib.rs#on_render : {items} -> {canvas}",
                "exchange src/lib.rs#on_render -> src/lib.rs#paint : {canvas, items} -> {canvas}",
                "exchange src/lib.rs#paint -> src/lib.rs#add_line : {canvas, item} -> {canvas}",
                "annotate src/lib.rs#add_line : updates {canvas} from {item}",
                "annotate src/lib.rs#paint : updates {canvas} from {items}",
            ],
        );
        assert!(!trace.contains("annotate src/lib.rs#on_render : updates"), "{trace}");
    }

    // Rule 5.4: an entry's parameter it changes is what the actor gets back.
    #[test]
    fn an_entry_that_changes_its_parameter_hands_it_back() {
        let src = "pub fn top_up(buf: &mut Vec<u8>, extra: Vec<u8>) { buf.extend(extra); }\n";
        has(
            &trace_one(src, "top_up"),
            &[
                "exchange actor:Host -> src/lib.rs#top_up : {buf, extra} -> {buf}",
                "annotate src/lib.rs#top_up : updates {buf} from {extra}",
            ],
        );
    }

    // Rule 5.2: a value handed by `&mut` to a call that leaves the workspace is changed from the call's other inputs.
    #[test]
    fn a_mut_borrow_handed_outside_is_updated() {
        let src = "pub struct Hand { pub cards: Vec<u8> }\n\
                   pub fn trade(mut a: Hand, mut b: Hand) -> u8 { std::mem::swap(&mut a, &mut b); 1 }\n";
        has(
            &trace_one(src, "trade"),
            &["annotate src/lib.rs#trade : updates {a} from {b}", "annotate src/lib.rs#trade : updates {b} from {a}"],
        );
    }

    // Rule 5.2: methods that only read change nothing.
    #[test]
    fn reading_methods_change_nothing() {
        let src = "pub fn count(items: Vec<u8>) -> usize { let n = items.len(); n }\n";
        let trace = trace_one(src, "count");
        assert!(!trace.contains("updates"), "{trace}");
    }

    // Rule 5.6, fixture mutation/made-below in Rust: a datum made and changed below a call is part of what the call
    // made, so no box above the one changing it shows the update.
    #[test]
    fn a_datum_made_below_a_call_is_updated_only_where_it_is_changed() {
        let src = "pub struct Config { pub clip: bool, pub scale: u32 }\n\
                   pub struct Job { pub config: Config, pub scale: u32 }\n\
                   pub fn on_export(scale: u32) -> bool { render(scale) }\n\
                   fn defaults() -> Config { let config = Config { clip: true, scale: 1 }; config }\n\
                   fn configure(scale: u32) -> Job {\n\
                   \x20   let mut config = defaults();\n\
                   \x20   config.clip = false;\n\
                   \x20   Job { config, scale }\n}\n\
                   fn render(scale: u32) -> bool { let job = configure(scale); job.config.clip }\n";
        let trace = trace_one(src, "on_export");
        has(&trace, &["annotate src/lib.rs#configure : updates {config} from ∅"]);
        for b in ["render", "on_export"] {
            assert!(!trace.contains(&format!("annotate src/lib.rs#{b} : updates")), "{trace}");
        }
    }

    // Rule 3, fixture stores/module-write in Rust: a static behind a `Mutex` is a store, read and written.
    #[test]
    fn a_static_behind_a_mutex_is_a_store_read_and_written() {
        let src = "use std::sync::Mutex;\n\
                   static THEME: Mutex<String> = Mutex::new(String::new());\n\
                   pub fn on_toggle() {\n\
                   \x20   let current = THEME.lock().unwrap().clone();\n\
                   \x20   let next = flip(&current);\n\
                   \x20   *THEME.lock().unwrap() = next;\n}\n\
                   fn flip(current: &str) -> String { let next = if current == \"light\" { \"dark\" } else { \"light\" }; next.to_owned() }\n";
        let trace = trace_one(src, "on_toggle");
        has(
            &trace,
            &[
                "exchange actor:Host -> src/lib.rs#on_toggle : ∅ -> ∅",
                "exchange src/lib.rs#on_toggle -> src/lib.rs#flip : {THEME} -> {next}",
                "exchange src/lib.rs#on_toggle -> store:src/lib.rs#THEME : ∅ -> {THEME}",
                "exchange src/lib.rs#on_toggle -> store:src/lib.rs#THEME : {next} -> ∅",
                "annotate src/lib.rs#on_toggle : reads {THEME}",
                "annotate store:src/lib.rs#THEME : updates {THEME} from {next}",
            ],
        );
        // Writing through the lock is no read of it.
        assert_eq!(trace.matches("-> store:src/lib.rs#THEME : ∅").count(), 1, "{trace}");
    }

    // Rule 3.3: a field read from a static is a part of the store's datum, named by the field.
    #[test]
    fn a_field_of_a_static_is_read_as_its_part() {
        let src = "pub struct Config { pub name: String, pub zoom: u32 }\n\
                   static CONFIG: Config = Config { name: String::new(), zoom: 1 };\n\
                   pub fn label() -> String { let label = format!(\"{}!\", CONFIG.name); label }\n";
        has(
            &trace_one(src, "label"),
            &[
                "exchange src/lib.rs#label -> store:src/lib.rs#CONFIG : ∅ -> {name}",
                "annotate src/lib.rs#label : reads {name}",
                "part name of CONFIG",
            ],
        );
    }

    // Rule 3: a static in an inline module is its own store, and a path to it finds it.
    #[test]
    fn a_static_is_found_by_its_path() {
        let src = "pub mod cfg { pub static LIMIT: u32 = 3; }\n\
                   pub fn cap(n: u32) -> u32 { let c = n.min(crate::cfg::LIMIT); c }\n";
        has(&trace_one(src, "cap"), &["exchange src/lib.rs#cap -> store:src/lib.rs#cfg::LIMIT : ∅ -> {LIMIT}"]);
    }

    // Rule 3.4: a `thread_local!` written through `with` is written, not read.
    #[test]
    fn a_thread_local_written_through_with_is_a_store_write() {
        let src = "use std::cell::RefCell;\n\
                   thread_local! { static SEEN: RefCell<Vec<String>> = RefCell::new(Vec::new()); }\n\
                   pub fn remember(id: String) { SEEN.with(|s| s.borrow_mut().push(id)); }\n";
        let trace = trace_one(src, "remember");
        has(
            &trace,
            &[
                "exchange src/lib.rs#remember -> store:src/lib.rs#SEEN : {id} -> ∅",
                "annotate store:src/lib.rs#SEEN : updates {SEEN} from {id}",
            ],
        );
        assert!(!trace.contains("-> store:src/lib.rs#SEEN : ∅"), "{trace}");
    }

    // Rule 3.4: a guard taken from a static's lock is the store: changing through it writes the store.
    #[test]
    fn a_guard_from_a_static_writes_the_store() {
        let src = "use std::sync::Mutex;\n\
                   pub struct Tally { pub count: u32 }\n\
                   static TALLY: Mutex<Tally> = Mutex::new(Tally { count: 0 });\n\
                   pub fn bump(by: u32) { let mut tally = TALLY.lock().unwrap(); tally.count = by; }\n";
        has(
            &trace_one(src, "bump"),
            &[
                "exchange src/lib.rs#bump -> store:src/lib.rs#TALLY : {by} -> ∅",
                "annotate store:src/lib.rs#TALLY : updates {TALLY} from {by}",
            ],
        );
    }

    // Rule 3.4: an atomic's `store` and `fetch_add` write it.
    #[test]
    fn an_atomic_is_written_by_its_mutating_methods() {
        let src = "use std::sync::atomic::{AtomicU32, Ordering};\n\
                   static HITS: AtomicU32 = AtomicU32::new(0);\n\
                   pub fn hit(n: u32) { HITS.fetch_add(n, Ordering::Relaxed); }\n";
        has(&trace_one(src, "hit"), &["annotate store:src/lib.rs#HITS : updates {HITS} from {n}"]);
    }

    // Rule 5.2: `*x = v` through a `&mut` parameter changes the caller's datum.
    #[test]
    fn a_write_through_a_mut_reference_updates_the_callers_datum() {
        let src = "pub fn reset(count: &mut u32, to: u32) { set(count, to); }\n\
                   fn set(count: &mut u32, to: u32) { *count = to; }\n";
        has(
            &trace_one(src, "reset"),
            &[
                "exchange actor:Host -> src/lib.rs#reset : {count, to} -> {count}",
                "exchange src/lib.rs#reset -> src/lib.rs#set : {count, to} -> {count}",
                "annotate src/lib.rs#reset : updates {count} from {to}",
                "annotate src/lib.rs#set : updates {count} from {to}",
            ],
        );
    }

    // Rule 3.4: `+=` on a `static mut` reads the store, then writes it.
    #[test]
    fn a_compound_write_to_a_static_reads_and_writes_it() {
        let src = "static mut HITS: u32 = 0;\n\
                   pub fn hit(n: u32) { unsafe { HITS += n; } }\n";
        has(
            &trace_one(src, "hit"),
            &[
                "exchange src/lib.rs#hit -> store:src/lib.rs#HITS : ∅ -> {HITS}",
                "exchange src/lib.rs#hit -> store:src/lib.rs#HITS : {n} -> ∅",
                "annotate store:src/lib.rs#HITS : updates {HITS} from {n}",
            ],
        );
    }

    // Rule 3.4: an element of a store, picked by an index, is written into the store from the value and the pick.
    #[test]
    fn an_indexed_place_in_a_store_writes_it() {
        let src = "use std::sync::Mutex;\n\
                   static SLOTS: Mutex<Vec<u32>> = Mutex::new(Vec::new());\n\
                   pub fn put(at: usize, v: u32) { SLOTS.lock().unwrap()[at] = v; }\n";
        let trace = trace_one(src, "put");
        has(&trace, &["exchange src/lib.rs#put -> store:src/lib.rs#SLOTS : {at, v} -> ∅"]);
        assert!(!trace.contains("-> store:src/lib.rs#SLOTS : ∅"), "{trace}");
    }

    // Rule 5.2: a place reached through a call (`*v.get_mut(0).unwrap() = x`) changes what the call reaches into.
    #[test]
    fn a_place_reached_through_a_call_changes_its_value() {
        let src = "pub fn first(v: &mut Vec<u32>, x: u32) { *v.get_mut(0).unwrap() = x; }\n";
        has(&trace_one(src, "first"), &["annotate src/lib.rs#first : updates {v} from {x}"]);
    }

    // A workspace method named like an accessor is entered, not peeled as the standard library's.
    #[test]
    fn a_workspace_accessor_on_a_store_is_entered() {
        let src = "pub struct Holder { pub items: Vec<u32> }\n\
                   impl Holder { pub fn lock(&self) -> &Holder { audit(); self } }\n\
                   fn audit() {}\n\
                   static STATE: Holder = Holder { items: Vec::new() };\n\
                   pub fn add(v: u32) { STATE.lock().items.push(v); }\n";
        has(&trace_one(src, "add"), &["exchange src/lib.rs#add -> src/lib.rs#Holder.lock"]);
    }

    // `expect` reaches what a lock holds as `unwrap` does: writing through it is no read.
    #[test]
    fn writing_through_expect_is_no_read() {
        let src = "use std::sync::Mutex;\n\
                   static THEME: Mutex<String> = Mutex::new(String::new());\n\
                   pub fn set(next: String) { *THEME.lock().expect(\"poisoned\") = next; }\n";
        let trace = trace_one(src, "set");
        has(&trace, &["exchange src/lib.rs#set -> store:src/lib.rs#THEME : {next} -> ∅"]);
        assert!(!trace.contains("-> store:src/lib.rs#THEME : ∅"), "{trace}");
    }

    // `+=` on an element of a store reads it once and writes it from the value and the index.
    #[test]
    fn a_compound_indexed_store_write_keeps_its_index() {
        let src = "use std::sync::Mutex;\n\
                   static SLOTS: Mutex<Vec<u32>> = Mutex::new(Vec::new());\n\
                   pub fn add(at: usize, v: u32) { SLOTS.lock().unwrap()[at] += v; }\n";
        let trace = trace_one(src, "add");
        has(
            &trace,
            &[
                "exchange src/lib.rs#add -> store:src/lib.rs#SLOTS : {at, v} -> ∅",
                "exchange src/lib.rs#add -> store:src/lib.rs#SLOTS : ∅ -> {SLOTS}",
            ],
        );
        assert_eq!(trace.matches("-> store:src/lib.rs#SLOTS : ∅").count(), 1, "{trace}");
    }

    // A field reached through a call (`v.get_mut(0).unwrap().count = x`) changes what the call reaches into.
    #[test]
    fn a_field_reached_through_a_call_changes_its_value() {
        let src = "pub struct Item { pub count: u32 }\n\
                   pub fn first(v: &mut Vec<Item>, x: u32) { v.get_mut(0).unwrap().count = x; }\n";
        has(&trace_one(src, "first"), &["annotate src/lib.rs#first : updates {v} from {x}"]);
    }

    // Writing one field of a struct literal handed to a call changes only what that field holds.
    #[test]
    fn writing_one_field_of_a_handed_literal_changes_only_it() {
        let src = "pub struct Pair { pub first: u32, pub second: u32 }\n\
                   pub fn go(a: u32, b: u32, x: u32) -> u32 { set(Pair { first: a, second: b }, x); 1 }\n\
                   fn set(mut pair: Pair, x: u32) { pair.first = x; }\n";
        let trace = trace_one(src, "go");
        has(&trace, &["exchange src/lib.rs#go -> src/lib.rs#set : {a, b, x} -> {a}", "annotate src/lib.rs#set : updates {a} from {x}"]);
        assert!(!trace.contains("updates {b}"), "{trace}");
    }

    // An `RwLock`'s `write()` guard is the store, as a `Mutex`'s `lock()` guard is.
    #[test]
    fn an_rwlock_guard_writes_the_store() {
        let src = "use std::sync::RwLock;\n\
                   static STATE: RwLock<Vec<u32>> = RwLock::new(Vec::new());\n\
                   pub fn add(x: u32) { let mut guard = STATE.write().unwrap(); guard.push(x); }\n";
        has(&trace_one(src, "add"), &["annotate store:src/lib.rs#STATE : updates {STATE} from {x}"]);
    }

    // A thread-local's value in `with`'s closure has the static's type: its workspace methods are entered.
    #[test]
    fn a_thread_locals_value_in_with_keeps_its_type() {
        let src = "use std::cell::RefCell;\n\
                   pub struct Counter { pub n: u32 }\n\
                   impl Counter { pub fn bump(&mut self, by: u32) { self.n += by; } }\n\
                   thread_local! { static STATE: RefCell<Counter> = RefCell::new(Counter { n: 0 }); }\n\
                   pub fn hit(by: u32) { STATE.with(|s| s.borrow_mut().bump(by)); }\n";
        has(
            &trace_one(src, "hit"),
            &["exchange src/lib.rs#hit -> src/lib.rs#Counter.bump", "annotate store:src/lib.rs#STATE : updates {STATE} from {by}"],
        );
    }

    // What picks the element a mutator changes in a store runs, and the store is written from it.
    #[test]
    fn a_stores_picked_element_runs_its_pick() {
        let src = "use std::sync::Mutex;\n\
                   static STATE: Mutex<Vec<Vec<u32>>> = Mutex::new(Vec::new());\n\
                   fn pick() -> usize { let i = 0; i }\n\
                   pub fn add(x: u32) { STATE.lock().unwrap()[pick()].push(x); }\n";
        has(
            &trace_one(src, "add"),
            &["exchange src/lib.rs#add -> src/lib.rs#pick : ∅ -> {i}", "exchange src/lib.rs#add -> store:src/lib.rs#STATE : {i, x} -> ∅"],
        );
    }

    // A mutator that hands back what the store held (`pop`) reads it, and its result is made from it.
    #[test]
    fn popping_a_store_reads_it() {
        let src = "use std::sync::Mutex;\n\
                   static STACK: Mutex<Vec<u32>> = Mutex::new(Vec::new());\n\
                   pub fn take() -> Option<u32> { let top = STACK.lock().unwrap().pop(); top }\n";
        has(
            &trace_one(src, "take"),
            &["exchange src/lib.rs#take -> store:src/lib.rs#STACK : ∅ -> {STACK}", "annotate src/lib.rs#take : creates {top} from {STACK}"],
        );
    }

    // A mutator given a closure (`retain`) hands it the store's elements, and what it decides with writes the store.
    #[test]
    fn a_store_mutators_closure_gets_its_elements() {
        let src = "use std::sync::Mutex;\n\
                   static STACK: Mutex<Vec<u32>> = Mutex::new(Vec::new());\n\
                   fn above(x: u32, min: u32) -> bool { let up = x > min; up }\n\
                   pub fn keep(min: u32) { STACK.lock().unwrap().retain(|x| above(*x, min)); }\n";
        has(
            &trace_one(src, "keep"),
            &[
                "exchange src/lib.rs#keep -> src/lib.rs#above : {min, x} -> {up}",
                "part x of STACK",
                "annotate store:src/lib.rs#STACK : updates {STACK} from {up}",
            ],
        );
    }

    // An atomic's read-modify-write hands back what it held: it reads the store as it writes it. A slice's
    // `swap(i, j)` on a store hands back nothing.
    #[test]
    fn an_atomics_fetch_and_swap_read_it() {
        let src = "use std::sync::Mutex;\n\
                   use std::sync::atomic::{AtomicU32, Ordering};\n\
                   static HITS: AtomicU32 = AtomicU32::new(0);\n\
                   static ITEMS: Mutex<Vec<u32>> = Mutex::new(Vec::new());\n\
                   pub fn hit(n: u32) -> u32 { let old = HITS.fetch_add(n, Ordering::Relaxed); old }\n\
                   pub fn trade(n: u32) -> u32 { let old = HITS.swap(n, Ordering::Relaxed); old }\n\
                   pub fn flip() { ITEMS.lock().unwrap().swap(0, 1); }\n";
        let read = |at: &str| format!("exchange src/lib.rs#{at} -> store:src/lib.rs#HITS : ∅ -> {{HITS}}");
        has(&trace_one(src, "hit"), &[&read("hit"), "annotate src/lib.rs#hit : creates {old} from {HITS, n}"]);
        has(&trace_one(src, "trade"), &[&read("trade")]);
        let flip = trace_one(src, "flip");
        assert!(!flip.contains("store:src/lib.rs#ITEMS : ∅ -> {ITEMS}"), "{flip}");
    }

    // An accessor's own arguments run when a store is written through it.
    #[test]
    fn an_accessors_argument_runs_when_a_store_is_written_through_it() {
        let src = "use std::sync::Mutex;\n\
                   static STATE: Mutex<u32> = Mutex::new(0);\n\
                   static SEEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());\n\
                   pub fn set(code: u32, next: u32) { *STATE.lock().expect(&message(code)) = next; }\n\
                   fn message(code: u32) -> String { SEEN.lock().unwrap().push(code); format!(\"{code}\") }\n";
        has(
            &trace_one(src, "set"),
            &[
                "annotate store:src/lib.rs#SEEN : updates {SEEN} from {code}",
                "annotate store:src/lib.rs#STATE : updates {STATE} from {next}",
            ],
        );
    }

    // A mutator's closure decides how its receiver changes: what it decides with is written in.
    #[test]
    fn a_mutators_closure_decides_the_update() {
        let src = "pub fn keep(mut items: Vec<u32>, min: u32) -> Vec<u32> { items.retain(|x| *x > min); items }\n";
        has(&trace_one(src, "keep"), &["annotate src/lib.rs#keep : updates {items} from {min}"]);
    }

    // A `&mut` held in a local is still a mutable borrow when handed outside.
    #[test]
    fn a_mut_borrow_bound_to_a_local_is_updated_outside() {
        let src = "pub fn reset(mut n: u32, to: u32) -> u32 { let r = &mut n; std::mem::replace(r, to); n }\n";
        has(&trace_one(src, "reset"), &["annotate src/lib.rs#reset : updates {n} from {to}"]);
    }

    // A `&mut` with a lifetime is still a mutable borrow.
    #[test]
    fn a_mut_reference_with_a_lifetime_handed_outside_is_updated() {
        let src = "pub fn trade<'a>(a: &'a mut Vec<u8>, b: Vec<u8>) { std::mem::replace(a, b); }\n";
        has(&trace_one(src, "trade"), &["annotate src/lib.rs#trade : updates {a} from {b}"]);
    }

    // A copy or a shared borrow of a `&mut` is no mutable borrow: handing it outside changes nothing.
    #[test]
    fn a_copy_of_a_mut_borrow_changes_nothing() {
        let src = "pub fn snap(mut n: Vec<u32>) -> Vec<u32> { let r = &mut n; let c = r.clone(); drop(c); let s = r.as_ref(); drop(s); n }\n\
                   pub fn copy(r: &mut Vec<u32>) { let c = r.clone(); drop(c); }\n\
                   pub fn temp(n: Vec<u32>) -> Vec<u32> { std::mem::take(&mut n.clone()); n }\n";
        for (at, datum) in [("snap", "n"), ("copy", "r"), ("temp", "n")] {
            let trace = trace_one(src, at);
            assert!(!trace.contains(&format!("updates {{{datum}}}")), "{trace}");
        }
    }

    // Rule 6.7: a call the catalog says an actor answers is an exchange with it, named by its path through `use`.
    #[test]
    fn the_file_system_answers_a_read_named_through_use() {
        let src = "use std::fs;\n\
                   pub fn load(path: String) -> String { let text = fs::read_to_string(path).unwrap(); text }\n";
        has(
            &trace_one(src, "load"),
            &["actor FileSystem : answers fs.read_to_string", "exchange src/lib.rs#load -> actor:FileSystem : {path} -> {text}"],
        );
    }

    // Rule 6.8: a sink with its own actor receives its payload. A printing macro delivers what it formats.
    #[test]
    fn the_terminal_receives_what_a_macro_prints() {
        let src = "pub fn greet(name: String) { println!(\"hello {name}\"); }\n";
        let trace = trace_one(src, "greet");
        has(
            &trace,
            &[
                "actor Terminal : receives println!",
                "exchange src/lib.rs#greet -> actor:Terminal : {println!()} -> ∅",
                "annotate src/lib.rs#greet : creates {println!()} from {name}",
                "annotate src/lib.rs#greet : delivers {println!()}",
            ],
        );
    }

    // `write!` is a `write_fmt` call on its destination: to stdout, it is the terminal's.
    #[test]
    fn writing_to_stdout_is_the_terminals() {
        let src = "use std::io::Write;\n\
                   pub fn show(n: u32) { let mut out = std::io::stdout(); writeln!(out, \"{n}\").unwrap(); }\n";
        has(
            &trace_one(src, "show"),
            &["actor Terminal : receives io.Stdout.write_fmt", "annotate src/lib.rs#show : creates {writeln!()} from {n}"],
        );
    }

    // A method is named by its receiver's written type, and `Type::f` hands back a value of that type.
    #[test]
    fn a_files_methods_are_named_by_its_type() {
        let src = "use std::fs::File;\n\
                   use std::io::Write;\n\
                   pub fn save(path: String, body: Vec<u8>) -> std::io::Result<()> {\n\
                   \x20   let mut f = File::create(path)?;\n\
                   \x20   f.write_all(&body)?;\n\
                   \x20   Ok(())\n\
                   }\n";
        has(
            &trace_one(src, "save"),
            &[
                "actor FileSystem : answers fs.File.create",
                "actor FileSystem : receives fs.File.write_all",
                "exchange src/lib.rs#save -> actor:FileSystem : {path} -> {f}",
                "exchange src/lib.rs#save -> actor:FileSystem : {body} -> ∅",
            ],
        );
    }

    // Rule 1.6: a call into an outside crate that no entry covers is listed, keys narrowest first; the standard
    // library's are not, nor are dismissed ones. A project's entry covers it.
    #[test]
    fn an_outside_call_no_entry_covers_is_listed() {
        let src = "pub fn fetch(url: String, names: &[String]) -> String {\n\
                   \x20   let body = ureq::get(&url).call();\n\
                   \x20   let n = String::from(\"x\");\n\
                   \x20   let k = names.len() + n.trim().len() + nothing::here(1);\n\
                   \x20   let o = ureq::Agent::new().map_err(drop);\n\
                   \x20   body\n\
                   }\n\
                   pub fn quiet(x: u32) -> u32 { let y = itertools::max(x); y }\n";
        let m = model_of(&[("src/lib.rs", src)], "src/lib.rs#fetch", "");
        let keys: Vec<(&str, &str)> =
            m.unknown_calls().iter().flat_map(|u| &u.keys).map(|k| (k.module.as_str(), k.function.as_str())).collect();
        // Only paths into crates the package depends on are outside calls; a `Result` method on what `Type::f`
        // hands back is no method of `Type`.
        assert_eq!(keys, [("ureq", "get"), ("ureq", "Agent.new"), ("ureq", "Agent.*")], "{:?}", m.unknown_calls());
        let ignored = model_of(&[("src/lib.rs", src)], "src/lib.rs#quiet", "[[ignore]]\nmodule = \"itertools\"\nfunction = \"*\"\n");
        assert!(ignored.unknown_calls().is_empty(), "{:?}", ignored.unknown_calls());
        assert!(ignored.catalog_hits().iter().any(|h| h.kind == "ignore"), "{:?}", ignored.catalog_hits());
        let taught = model_of(
            &[("src/lib.rs", src)],
            "src/lib.rs#fetch",
            "[[exchange]]\nmodule = \"ureq\"\nfunction = \"get\"\nactor = \"Server\"\n",
        );
        assert!(!taught.unknown_calls().iter().any(|u| u.callee == "ureq::get"), "{:?}", taught.unknown_calls());
        assert!(taught.catalog_hits().iter().any(|h| h.kind == "exchange" && h.function == "get"), "{:?}", taught.catalog_hits());
        has(&taught.trace_at(Level::Function).to_string(), &["actor Server : answers get"]);
    }

    // A request builder is read as its client: its setters hand it back with what they are given, and `send`
    // asks the server.
    #[test]
    fn a_request_built_on_a_client_asks_the_server() {
        let src = "pub async fn fetch(client: reqwest::Client, url: String, token: String) -> reqwest::Response {\n\
                   \x20   let res = client.get(url).bearer_auth(token).send().await.unwrap();\n\
                   \x20   res\n\
                   }\n";
        has(
            &trace_one(src, "fetch"),
            &["actor Server : answers Client.send", "exchange src/lib.rs#fetch -> actor:Server : {client, token, url} -> {res}"],
        );
    }

    // A channel's sender, typed through `use`, hands its job to the queue.
    #[test]
    fn a_channels_sender_hands_the_queue_its_job() {
        let src = "use tokio::sync::mpsc;\n\
                   pub async fn enqueue(tx: mpsc::Sender<u32>, job: u32) { tx.send(job).await.unwrap(); }\n";
        has(
            &trace_one(src, "enqueue"),
            &["actor Queue : receives sync.mpsc.Sender.send", "exchange src/lib.rs#enqueue -> actor:Queue : {job} -> ∅"],
        );
    }

    // The User answers a read from stdin, and the line it fills is written from the answer; the program's
    // arguments are the User's too.
    #[test]
    fn the_user_gives_a_line_and_the_arguments() {
        let src = "pub fn ask() -> String { let mut line = String::new(); std::io::stdin().read_line(&mut line).unwrap(); line }\n\
                   pub fn args() -> Vec<String> { let all: Vec<String> = std::env::args().collect(); all }\n";
        has(
            &trace_one(src, "ask"),
            &["actor User : answers io.Stdin.read_line", "annotate src/lib.rs#ask : creates {line} from {read_line()}"],
        );
        has(&trace_one(src, "args"), &["actor User : answers env.args", "exchange src/lib.rs#args -> actor:User : ∅ -> {args()}"]);
    }

    // `write!` into a value no entry covers writes what it formats into that value (Rule 5.2).
    #[test]
    fn writing_into_a_string_changes_it() {
        let src = "use std::fmt::Write;\n\
                   pub fn label(n: u32, mut out: String) -> String { write!(out, \"{n}\").unwrap(); out }\n";
        has(&trace_one(src, "label"), &["annotate src/lib.rs#label : updates {out} from {n}"]);
    }

    // `use reqwest;` and `use reqwest::{self, …}` name the crate itself: its paths still reach the catalog.
    #[test]
    fn a_use_of_a_crates_root_names_the_crate() {
        for import in ["use reqwest;", "use reqwest::{self, Client};"] {
            let src =
                format!("{import}\npub async fn fetch(url: String) -> String {{ let res = reqwest::get(url).await.unwrap(); res }}\n");
            has(&trace_one(&src, "fetch"), &["actor Server : answers get"]);
        }
    }

    // A name one outside glob brings in is that glob's: two globs leave it unknown, and the prelude's names are
    // never a glob's.
    #[test]
    fn a_call_through_one_glob_import_is_named_by_it() {
        let one = "use std::fs::*;\npub fn load(path: String) -> String { let text = read_to_string(path).unwrap(); text }\n";
        has(&trace_one(one, "load"), &["actor FileSystem : answers fs.read_to_string"]);
        let two =
            "use std::fs::*;\nuse std::io::*;\npub fn load(path: String) -> String { let text = read_to_string(path).unwrap(); text }\n";
        let trace = trace_one(two, "load");
        assert!(!trace.contains("FileSystem"), "{trace}");
        // Neither are a type parameter, an item declared in the body, nor a macro.
        let dep = "use hooks::*;\n\
                   pub fn run<T: Default>(x: u32, s: &str) -> Vec<u32> {\n\
                   \x20   send(x);\n\
                   \x20   let v = Vec::new();\n\
                   \x20   drop(x + x.count_ones() + s.len() as u32 + helper(x));\n\
                   \x20   let t = T::default();\n\
                   \x20   let o = Ord::cmp(&x, &x);\n\
                   \x20   println!(\"cmp\");\n\
                   \x20   fn helper(v: u32) -> u32 { v }\n\
                   \x20   drop((t, o));\n\
                   \x20   v\n\
                   }\n";
        let m = model_of(&[("src/lib.rs", dep)], "src/lib.rs#run", "");
        has(&m.trace_at(Level::Function).to_string(), &["actor Terminal : receives println!"]);
        let keys: Vec<(&str, &str)> =
            m.unknown_calls().iter().flat_map(|u| &u.keys).map(|k| (k.module.as_str(), k.function.as_str())).collect();
        assert_eq!(keys, [("hooks", "send")], "{:?}", m.unknown_calls());
    }

    // An item a block declares is that block's own: past it, the name is the one a `use` brings in.
    #[test]
    fn an_item_a_block_declares_hides_a_use_only_inside_it() {
        let src = "use std::fs::read_to_string;\n\
                   pub fn load(path: String) -> String {\n\
                   \x20   { fn read_to_string(p: String) -> String { p } drop(read_to_string(String::new())); }\n\
                   \x20   let text = read_to_string(path).unwrap();\n\
                   \x20   text\n\
                   }\n";
        has(&trace_one(src, "load"), &["actor FileSystem : answers fs.read_to_string"]);
    }

    // A `use` inside a body binds its names there: the module's `use` of the same name is not the one called.
    #[test]
    fn a_use_inside_a_body_hides_the_modules() {
        let src = "use std::fs::read_to_string;\n\
                   pub fn load(path: String) -> String { use hooks::read_to_string; let text = read_to_string(path); text }\n";
        let trace = trace_one(src, "load");
        assert!(!trace.contains("FileSystem"), "{trace}");
    }

    // A method called by its path takes its receiver first: the catalog's payload counts past it.
    #[test]
    fn a_method_called_by_its_path_hands_on_its_receiver_apart() {
        let src = "use std::fs::File;\n\
                   use std::io::Write;\n\
                   pub fn save(mut f: File, body: Vec<u8>) { File::write_all(&mut f, &body).unwrap(); }\n";
        has(&trace_one(src, "save"), &["exchange src/lib.rs#save -> actor:FileSystem : {body} -> ∅"]);
    }

    // A catalog entry for an outside type's method wins over what its name alone would say: `read()` is no
    // lock's read, and `set` on a static is the entry's sink.
    #[test]
    fn a_catalog_entry_wins_over_a_methods_name() {
        let src = "static SLOT: hooks::Slot = hooks::Slot::new();\n\
                   pub fn poll(sensor: hooks::Sensor) -> u32 { let v = sensor.read(); v }\n\
                   pub fn put(x: u32) { SLOT.set(x); }\n";
        let catalog = "[[exchange]]\nmodule = \"hooks\"\nfunction = \"Sensor.read\"\nactor = \"Server\"\n\n\
                       [[sink]]\nmodule = \"hooks\"\nfunction = \"Slot.set\"\npayload = 0\nactor = \"Queue\"\n";
        let poll = model_of(&[("src/lib.rs", src)], "src/lib.rs#poll", catalog);
        has(&poll.trace_at(Level::Function).to_string(), &["actor Server : answers Sensor.read"]);
        let put = model_of(&[("src/lib.rs", src)], "src/lib.rs#put", catalog);
        has(&put.trace_at(Level::Function).to_string(), &["actor Queue : receives Slot.set"]);
    }

    // `Option`'s and `Result`'s names are skipped only on a type guessed from `Type::f`: on a written type they
    // are its own methods, listed when no entry covers them.
    #[test]
    fn a_written_types_ok_is_its_own_method() {
        let src = "pub fn finish(reply: hooks::Reply) -> u32 { let r = reply.ok(); r }\n";
        let m = model_of(&[("src/lib.rs", src)], "src/lib.rs#finish", "");
        assert!(m.unknown_calls().iter().any(|u| u.keys.iter().any(|k| k.function == "Reply.ok")), "{:?}", m.unknown_calls());
        // On a written `Result`, they are still `Result`'s.
        let wrapped = "pub fn wrap(r: anyhow::Result<u32>) -> anyhow::Result<u32> { let x = r.context(\"c\"); x }\n";
        let m = model_of(&[("src/lib.rs", wrapped)], "src/lib.rs#wrap", "");
        assert!(m.unknown_calls().is_empty(), "{:?}", m.unknown_calls());
        let taught = model_of(
            &[("src/lib.rs", src)],
            "src/lib.rs#finish",
            "[[exchange]]\nmodule = \"hooks\"\nfunction = \"Reply.ok\"\nactor = \"Server\"\n",
        );
        has(&taught.trace_at(Level::Function).to_string(), &["actor Server : answers Reply.ok"]);
    }

    // A macro is the one its path names before it is the standard library's by name: `hooks::write!` is no
    // `write!`, and `p!` after `use std::println as p` formats as `println!` does.
    #[test]
    fn a_macro_is_read_by_what_it_resolves_to() {
        let src = "use std::println as p;\n\
                   pub fn run(channel: u32, job: u32) { hooks::write!(channel, job); }\n\
                   pub fn show(v: u32) { p!(\"{}\", v); }\n";
        let m = model_of(&[("src/lib.rs", src)], "src/lib.rs#run", "[[sink]]\nmodule = \"hooks\"\nfunction = \"write!\"\npayload = 1\n");
        let trace = m.trace_at(Level::Function).to_string();
        has(&trace, &["annotate src/lib.rs#run : delivers {job}"]);
        assert!(!trace.contains("updates {channel"), "{trace}");
        has(&trace_one(src, "show"), &["actor Terminal : receives println!", "annotate src/lib.rs#show : creates {p!()} from {v}"]);
    }

    // A macro given nothing still reaches the catalog, and is listed when no entry covers it.
    #[test]
    fn an_empty_outside_macro_reaches_the_catalog() {
        let src = "pub fn get() -> u32 { let value = hooks::fetch!(); hooks::other!(); value }\n";
        let m = model_of(
            &[("src/lib.rs", src)],
            "src/lib.rs#get",
            "[[exchange]]\nmodule = \"hooks\"\nfunction = \"fetch!\"\nactor = \"Server\"\n",
        );
        has(&m.trace_at(Level::Function).to_string(), &["actor Server : answers fetch!"]);
        assert!(m.unknown_calls().iter().any(|u| u.keys.iter().any(|k| k.function == "other!")), "{:?}", m.unknown_calls());
    }

    // A `macro_rules!` a body declares is no standard macro of the same name.
    #[test]
    fn a_body_macro_hides_the_standard_one() {
        let src = "pub fn quiet(v: u32) -> u32 { macro_rules! println { ($e:expr) => { $e }; } let w = println!(v); w }\n";
        let trace = trace_one(src, "quiet");
        assert!(!trace.contains("Terminal"), "{trace}");
    }

    // A dependency renamed in the manifest is its package's crate to the catalog.
    #[test]
    fn a_renamed_dependency_is_its_packages_crate() {
        let all = [
            ("Cargo.toml", "[package]\nname = \"k\"\n[dependencies]\nhttp = { package = \"reqwest\", version = \"1\" }\n"),
            ("src/lib.rs", "pub async fn fetch(url: String) -> String { let res = http::get(url).await.unwrap(); res }\n"),
        ];
        let mut e = entry("src/lib.rs#fetch");
        e.actor = "Host".into();
        let m = Rust.analyze_files(Path::new("."), &files(&all), &e, &settings()).unwrap();
        has(&m.trace_at(Level::Function).to_string(), &["actor Server : answers get"]);
    }

    // A value a renamed dependency's call made keeps its type's whole path: its methods are the package's.
    #[test]
    fn a_renamed_dependencys_value_keeps_its_methods() {
        let all = [
            ("Cargo.toml", "[package]\nname = \"k\"\n[dependencies]\nhttp = { package = \"reqwest\", version = \"1\" }\n"),
            (
                "src/lib.rs",
                "pub async fn fetch(url: String) -> String { let res = http::Client::new().get(url).send().await.unwrap(); res }\n",
            ),
        ];
        let mut e = entry("src/lib.rs#fetch");
        e.actor = "Host".into();
        let m = Rust.analyze_files(Path::new("."), &files(&all), &e, &settings()).unwrap();
        has(&m.trace_at(Level::Function).to_string(), &["actor Server : answers Client.send"]);
    }

    /// The model of `entry` at `site`, run by `actor`, in a crate `k` of `sources` (`model_of`'s manifest).
    fn sited(sources: &[(&str, &str)], at: &str, site: &str, actor: &str) -> Result<Model, AnalyzeError> {
        let manifest = "[package]\nname = \"k\"\n[dependencies]\naxum = \"0.8\"\ntokio = \"1\"\n";
        let mut all = vec![("Cargo.toml", manifest)];
        all.extend_from_slice(sources);
        let mut e = entry(at);
        e.actor = actor.into();
        e.site = Some(site.into());
        Rust.analyze_files(Path::new("."), &files(&all), &e, &settings())
    }

    // Rule 6.10 in Rust: a closure the setup makes on the site's line is the use case. The actor gives its
    // parameters and gets what it hands back; the setup runs first, and its own effects are not the use case.
    #[test]
    fn a_closure_at_the_site_is_the_use_case() {
        let src = "use axum::{routing::get, Router};\n\
                   pub fn app(pool: u32) -> Router {\n\
                   \x20   println!(\"ready\");\n\
                   \x20   Router::new().route(\"/notes\", get(move |title: String| async move { save(title, pool) }))\n}\n\
                   fn save(title: String, pool: u32) -> u32 { pool }\n";
        let trace =
            sited(&[("src/lib.rs", src)], "src/lib.rs#app", "src/lib.rs:4", "Client").unwrap().trace_at(Level::Function).to_string();
        has(
            &trace,
            &[
                "actor Client : handler src/lib.rs:4",
                "exchange actor:Client -> src/lib.rs#app : {title} -> {pool}",
                "exchange src/lib.rs#app -> src/lib.rs#save : {pool, title} -> {pool}",
            ],
        );
        assert!(!trace.contains("Terminal") && !trace.contains(": entry "), "{trace}");
    }

    // A spawned async block is a site too: it is given nothing, and uses what the setup's names held.
    #[test]
    fn an_async_block_at_the_site_is_the_use_case() {
        let src = "pub async fn run(jobs: Vec<u32>) {\n\
                   \x20   tokio::spawn(async move { for job in jobs { work(job); } });\n}\n\
                   fn work(job: u32) { println!(\"{job}\"); }\n";
        let trace = sited(&[("src/lib.rs", src)], "src/lib.rs#run", "src/lib.rs:2", "Host").unwrap().trace_at(Level::Function).to_string();
        has(
            &trace,
            &[
                "actor Host : handler src/lib.rs:2",
                "exchange actor:Host -> src/lib.rs#run : ∅ -> ∅",
                "exchange src/lib.rs#run -> src/lib.rs#work :",
                "actor Terminal : receives println!",
            ],
        );
    }

    // A handler made in a helper the setup calls runs in the helper's box: the actor's line reaches that box.
    #[test]
    fn a_handler_made_in_a_helper_is_that_helpers() {
        let src = "use axum::{routing::get, Router};\n\
                   pub fn app() -> Router { routes() }\n\
                   fn routes() -> Router {\n\
                   \x20   Router::new().route(\"/n\", get(|id: u32| async move { id }))\n}\n";
        let m = sited(&[("src/lib.rs", src)], "src/lib.rs#app", "src/lib.rs:4", "Client").unwrap();
        let trace = m.trace_at(Level::Function).to_string();
        has(&trace, &["exchange actor:Client -> src/lib.rs#routes : {id} -> {id}"]);
        assert!(!trace.contains("unbalanced"), "{trace}");
    }

    // What the setup got from an actor and the handler uses is the setup's input, as a store read is: the
    // request is the setup's, and the handler's use of the reply is balanced.
    #[test]
    fn a_setups_reply_the_handler_uses_is_balanced() {
        let src = "use axum::{routing::get, Router};\n\
                   pub fn app() -> Router {\n\
                   \x20   let text = std::fs::read_to_string(\"notes.txt\").unwrap();\n\
                   \x20   Router::new().route(\"/n\", get(move || async move { text }))\n}\n";
        let trace =
            sited(&[("src/lib.rs", src)], "src/lib.rs#app", "src/lib.rs:4", "Client").unwrap().trace_at(Level::Function).to_string();
        has(&trace, &["exchange actor:Client -> src/lib.rs#app : ∅ -> {text}"]);
        assert!(!trace.contains("unbalanced") && !trace.contains("FileSystem"), "{trace}");
    }

    // A helper that reads what its handler uses has it as the setup's input: the handler runs in its box.
    #[test]
    fn a_helpers_reply_its_handler_uses_is_balanced() {
        let src = "use axum::{routing::get, Router};\n\
                   pub fn app() -> Router { routes() }\n\
                   fn routes() -> Router {\n\
                   \x20   let text = std::fs::read_to_string(\"notes.txt\").unwrap();\n\
                   \x20   Router::new().route(\"/n\", get(move || async move { text }))\n}\n";
        let trace =
            sited(&[("src/lib.rs", src)], "src/lib.rs#app", "src/lib.rs:5", "Client").unwrap().trace_at(Level::Function).to_string();
        has(&trace, &["exchange actor:Client -> src/lib.rs#routes : ∅ -> {text}"]);
        assert!(!trace.contains("unbalanced") && !trace.contains("FileSystem"), "{trace}");
    }

    // What a setup helper got back from an actor and the handler uses is that helper's input: no false gap.
    #[test]
    fn a_setup_helpers_reply_the_handler_uses_is_balanced() {
        let src = "use axum::{routing::get, Router};\n\
                   fn load() -> String { std::fs::read_to_string(\"x\").unwrap() }\n\
                   pub fn app() -> Router { let t = load();\n\
                   \x20   Router::new().route(\"/n\", get(move || async move { t }))\n}\n";
        let trace =
            sited(&[("src/lib.rs", src)], "src/lib.rs#app", "src/lib.rs:4", "Client").unwrap().trace_at(Level::Function).to_string();
        assert!(trace.contains("exchange src/lib.rs#app -> src/lib.rs#load : ∅ -> {t}"), "{trace}");
        assert!(!trace.contains("gap") && !trace.contains("FileSystem"), "{trace}");
    }

    // A store another box of the setup read stays when the handler uses it, as lineage, as in TypeScript.
    #[test]
    fn a_store_the_entry_reads_for_its_handler_is_lineage() {
        let src = "use axum::{routing::get, Router};\n\
                   static PORT: u32 = 80;\n\
                   pub fn app() -> Router { let port = PORT; routes(port) }\n\
                   fn routes(port: u32) -> Router {\n\
                   \x20   Router::new().route(\"/n\", get(move |id: u32| async move { id + port }))\n}\n";
        let trace =
            sited(&[("src/lib.rs", src)], "src/lib.rs#app", "src/lib.rs:5", "Client").unwrap().trace_at(Level::Function).to_string();
        assert!(trace.contains("exchange src/lib.rs#app -> store:src/lib.rs#PORT : ∅ -> {PORT}"), "{trace}");
        assert!(trace.contains("annotate src/lib.rs#routes : creates {_} from {PORT, id}"), "{trace}");
        assert!(!trace.contains("gap"), "{trace}");
    }

    // A closure bound to a local, or handed to a workspace function, is claimed where it is made; one claimed
    // and then handed to an outside call is not run during the setup.
    #[test]
    fn a_closure_made_anywhere_on_the_line_is_the_handler() {
        let bound = "use axum::{routing::get, Router};\n\
                     pub fn app() -> Router {\n\
                     \x20   let handler = |n: u32| async move { n };\n\
                     \x20   Router::new().route(\"/n\", get(handler))\n}\n";
        let handed = "pub fn app() {\n\
                      \x20   register(|n: u32| { println!(\"{n}\"); n });\n}\n\
                      fn register(f: fn(u32) -> u32) {}\n";
        let around = "pub fn app(v: Vec<u32>) {\n\
                      \x20   v.iter().map(|n| { println!(\"{n}\"); *n });\n}\n";
        for (src, line) in [(bound, 3), (handed, 2), (around, 2)] {
            let trace = sited(&[("src/lib.rs", src)], "src/lib.rs#app", &format!("src/lib.rs:{line}"), "Client")
                .unwrap()
                .trace_at(Level::Function)
                .to_string();
            has(&trace, &["exchange actor:Client -> src/lib.rs#app : {n}"]);
            assert_eq!(trace.matches("Terminal : receives").count(), usize::from(src != bound), "{trace}");
        }
    }

    // A site that names no closure or async block, or is no line, is an error, not an empty diagram.
    #[test]
    fn a_site_that_makes_nothing_is_not_found() {
        let src = "pub fn run(x: u32) -> u32 {\n\
                   \x20   x\n}\n";
        for site in ["src/lib.rs:2", "src/lib.rs:/notes", "src/other.rs:2"] {
            let got = sited(&[("src/lib.rs", src)], "src/lib.rs#run", site, "Host");
            assert!(matches!(&got, Err(AnalyzeError::SiteNotFound(s)) if s.starts_with(site)), "{site}: {got:?}");
        }
    }

    // Upkeep finds a line site by a lookup: a closure or async block made on that line of the site's file.
    #[test]
    fn upkeep_finds_a_line_site_by_what_is_made_there() {
        let dir = std::env::temp_dir().join(format!("flowmap-rust-sites-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"k\"\n").unwrap();
        std::fs::write(dir.join("src/lib.rs"), "pub fn run(v: Vec<u32>) {\n    v.iter().map(|x| x + 1);\n    let n = 2;\n}\n").unwrap();
        let at = |site: &str| {
            let mut e = entry("src/lib.rs#run");
            e.site = Some(site.into());
            (site.to_owned(), e)
        };
        let health = Rust.check(&dir, &[at("src/lib.rs:2"), at("src/lib.rs:3"), at("src/lib.rs:x")], &Catalog::default());
        std::fs::remove_dir_all(&dir).unwrap();
        let health = health.unwrap();
        assert!(health[0].problem.is_none(), "{:?}", health[0]);
        assert!(health[1].problem.as_deref().is_some_and(|p| p.starts_with("src/lib.rs:3")), "{:?}", health[1]);
        assert!(health[2].problem.is_some(), "{:?}", health[2]);
    }

    // A closure written in a macro's arguments the walk reads is made there too: a site on it is found, by the
    // analysis and by upkeep.
    #[test]
    fn a_closure_in_a_macros_arguments_is_the_handler() {
        let src = "pub fn app(n: u32) -> usize {\n    let hs = vec![move |x: u32| x + n];\n    hs.len()\n}\n";
        let trace =
            sited(&[("src/lib.rs", src)], "src/lib.rs#app", "src/lib.rs:2", "Client").unwrap().trace_at(Level::Function).to_string();
        assert!(trace.contains("exchange actor:Client -> src/lib.rs#app : {x} -> {_}"), "{trace}");
        let dir = std::env::temp_dir().join(format!("flowmap-rust-macro-sites-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"k\"\n").unwrap();
        std::fs::write(dir.join("src/lib.rs"), src).unwrap();
        let mut e = entry("src/lib.rs#app");
        e.site = Some("src/lib.rs:2".into());
        let health = Rust.check(&dir, &[("src/lib.rs:2".to_owned(), e)], &Catalog::default());
        std::fs::remove_dir_all(&dir).unwrap();
        let health = health.unwrap();
        assert!(health[0].problem.is_none(), "{:?}", health[0]);
    }

    // What the setup changed in place, of data the handler uses, stays: a helper's `updates` with what it wrote
    // in, and the entry's own.
    #[test]
    fn a_setup_helpers_update_the_handler_uses_stays() {
        let src = "use axum::{routing::get, Router};\n\
                   static SEED: u32 = 1;\n\
                   fn fill(v: &mut Vec<u32>) { v.push(SEED); }\n\
                   pub fn app() -> Router { let mut v = Vec::new(); fill(&mut v); v.push(SEED);\n\
                   \x20   Router::new().route(\"/n\", get(move || async move { v }))\n}\n";
        let trace =
            sited(&[("src/lib.rs", src)], "src/lib.rs#app", "src/lib.rs:5", "Client").unwrap().trace_at(Level::Function).to_string();
        assert!(trace.contains("annotate src/lib.rs#fill : updates {v} from {SEED}"), "{trace}");
        assert!(trace.contains("exchange src/lib.rs#fill -> store:src/lib.rs#SEED : ∅ -> {SEED}"), "{trace}");
        assert!(trace.contains("annotate src/lib.rs#app : creates {v} from {SEED}"), "{trace}");
        assert!(!trace.contains("gap"), "{trace}");
    }

    // A `macro_rules!` is seen only from where it is written: a call before it is still the standard macro's.
    #[test]
    fn a_body_macro_is_seen_from_where_it_is_written() {
        let src = "pub fn run(v: u32) -> u32 { println!(\"x\"); macro_rules! println { ($e:expr) => { $e }; } let w = println!(v); w }\n";
        has(&trace_one(src, "run"), &["actor Terminal : receives println!"]);
    }

    // A static's method no entry covers is listed, and still writes the static.
    #[test]
    fn a_statics_outside_method_is_listed() {
        let src = "static SLOT: hooks::Slot = hooks::Slot::new();\npub fn put(x: u32) { SLOT.set(x); }\n";
        let m = model_of(&[("src/lib.rs", src)], "src/lib.rs#put", "");
        assert!(m.unknown_calls().iter().any(|u| u.keys.iter().any(|k| k.function == "Slot.set")), "{:?}", m.unknown_calls());
        has(&m.trace_at(Level::Function).to_string(), &["store:src/lib.rs#SLOT : updates"]);
    }

    // A closure that maps an actor's answer to nothing hands back nothing: the answer is no output.
    #[test]
    fn a_mapper_that_makes_nothing_hands_back_nothing() {
        let src = "pub fn touch(conn: rusqlite::Connection) -> u32 { let n = conn.query_row(\"q\", [], |_| Ok(())); n }\n";
        has(&trace_one(src, "touch"), &["exchange actor:Host -> src/lib.rs#touch : {conn} -> ∅"]);
    }

    // A macro whose body reads as no expressions is still the one its path names, listed when no entry covers it.
    #[test]
    fn a_macro_of_odd_tokens_is_still_listed() {
        let src = "pub fn run(channel: u32, job: u32) { hooks::emit!(channel => job); }\n";
        let m = model_of(&[("src/lib.rs", src)], "src/lib.rs#run", "");
        assert!(m.unknown_calls().iter().any(|u| u.keys.iter().any(|k| k.function == "emit!")), "{:?}", m.unknown_calls());
    }

    // An unknown method call's callee is what is called, without its arguments.
    #[test]
    fn an_unknown_methods_callee_is_written_without_its_arguments() {
        let src = "pub fn fetch(agent: ureq::Agent, url: String) -> String { let r = agent.get::<u8>(&url); r }\n";
        let m = model_of(&[("src/lib.rs", src)], "src/lib.rs#fetch", "");
        let call = m.unknown_calls().first().cloned().unwrap();
        assert_eq!((call.callee.as_str(), call.args), ("agent.get::<u8>", vec!["&url".to_owned()]));
    }

    // `map_err` and `context` keep the success's type: a file made through them still writes to the file system.
    #[test]
    fn an_adapter_keeps_the_success_type() {
        let src = "use std::fs::File;\n\
                   use std::io::Write;\n\
                   pub fn save(path: String, body: Vec<u8>) -> Result<(), String> {\n\
                   \x20   let mut f = File::create(path).map_err(|e| e.to_string())?;\n\
                   \x20   f.write_all(&body).map_err(|e| e.to_string())?;\n\
                   \x20   Ok(())\n\
                   }\n";
        has(&trace_one(src, "save"), &["actor FileSystem : receives fs.File.write_all"]);
    }

    // A closure handed to a call an actor answers runs with the answer: `query_row`'s row mapper calls into the
    // workspace, and the call hands back what it makes.
    #[test]
    fn a_closure_handed_to_an_actors_call_runs_with_its_answer() {
        let src = "fn first(r: u32) -> u32 { r }\n\
                   pub fn count(conn: rusqlite::Connection) -> u32 { let n = conn.query_row(\"q\", [], |row| first(row)).unwrap(); n }\n";
        has(
            &trace_one(src, "count"),
            &["actor Database : answers Connection.query_row", "exchange src/lib.rs#count -> src/lib.rs#first : {row} -> {row}"],
        );
    }

    // `println!()` prints a newline: the terminal still receives it.
    #[test]
    fn an_empty_println_is_the_terminals() {
        let src = "pub fn blank() { println!(); eprintln!(); }\n";
        has(&trace_one(src, "blank"), &["actor Terminal : receives println!", "actor Terminal : receives eprintln!"]);
    }

    // A macro that formats nothing hands each of its arguments to the catalog: a sink takes its payload argument.
    #[test]
    fn an_outside_macro_hands_on_each_argument() {
        let src = "pub fn run(channel: u32, job: u32) { hooks::emit!(channel, job); }\n";
        let m = model_of(&[("src/lib.rs", src)], "src/lib.rs#run", "[[sink]]\nmodule = \"hooks\"\nfunction = \"emit!\"\npayload = 1\n");
        let trace = m.trace_at(Level::Function).to_string();
        has(&trace, &["annotate src/lib.rs#run : delivers {job}"]);
        assert!(!trace.contains("delivers {channel"), "{trace}");
    }

    // A sink with no actor of its own delivers to the use case's actor, through every caller (Rule 6.3).
    #[test]
    fn a_sink_without_an_actor_delivers_to_the_use_cases() {
        let src = "pub fn run(x: u32) { emit(x); }\nfn emit(v: u32) { hooks::send(v); }\n";
        let m = model_of(&[("src/lib.rs", src)], "src/lib.rs#run", "[[sink]]\nmodule = \"hooks\"\nfunction = \"send\"\npayload = 0\n");
        has(
            &m.trace_at(Level::Function).to_string(),
            &[
                "exchange actor:Host -> src/lib.rs#run : {x} -> {x}",
                "exchange src/lib.rs#run -> src/lib.rs#emit : {x} -> {x}",
                "annotate src/lib.rs#emit : delivers {x}",
            ],
        );
    }

    // A parameter written `&mut` handed to a call that leaves the workspace is changed by it.
    #[test]
    fn a_mut_reference_parameter_handed_outside_is_updated() {
        let src = "pub fn trade(a: &mut Vec<u8>, b: &mut Vec<u8>) { std::mem::swap(a, b); }\n";
        has(
            &trace_one(src, "trade"),
            &["annotate src/lib.rs#trade : updates {a} from {b}", "annotate src/lib.rs#trade : updates {b} from {a}"],
        );
    }

    // `take` and `swap_remove` change what they are called on: on a store, they write it as they read it.
    #[test]
    fn taking_from_a_store_writes_it() {
        let src = "use std::sync::Mutex;\n\
                   static SLOT: Mutex<Option<u32>> = Mutex::new(None);\n\
                   pub fn grab() -> Option<u32> { let got = SLOT.lock().unwrap().take(); got }\n";
        has(
            &trace_one(src, "grab"),
            &["exchange src/lib.rs#grab -> store:src/lib.rs#SLOT : ∅ -> {SLOT}", "annotate store:src/lib.rs#SLOT : updates {SLOT} from ∅"],
        );
    }

    // Methods named like mutators that make a new value change nothing: the iterator's `take(n)` and the string's
    // `replace(a, b)`.
    #[test]
    fn take_n_and_a_strings_replace_change_nothing() {
        let src = "pub fn head(s: Vec<u8>) -> Vec<u8> { let t: Vec<u8> = s.iter().take(2).copied().collect(); t }\n\
                   pub fn clean(s: String) -> String { let t = s.replace(\"a\", \"b\"); t }\n";
        for at in ["head", "clean"] {
            let trace = trace_one(src, at);
            assert!(!trace.contains("updates"), "{trace}");
        }
    }

    // `Option::replace(v)` changes the option, from `v`.
    #[test]
    fn an_options_replace_changes_it() {
        let src = "pub fn swap_in(slot: &mut Option<u32>, v: u32) { slot.replace(v); }\n";
        has(&trace_one(src, "swap_in"), &["annotate src/lib.rs#swap_in : updates {slot?} from {v}"]);
    }
}
