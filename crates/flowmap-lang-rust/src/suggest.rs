//! Finding use cases in Rust code (Rule 6.13), read without a walk: axum routes and actix route attributes are
//! the Client's, and tasks handed to `tokio::spawn` are the host application's. A named function is its own
//! entry; a closure or async block is the function that makes it, at the site of its line (Rule 6.10).

use std::collections::BTreeSet;

use flowmap_model::Entry;
use flowmap_model::lang::Files;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Expr, Item, Lit, Token};

use crate::Spans;
use crate::facts::{FnFact, line_of, name_of};
use crate::resolve::{Index, ModKey};
use crate::walk;
use crate::workspace::Workspace;

/// The HTTP methods a route names: axum's method routers, and actix's route attributes.
const METHODS: [&str; 8] = ["get", "post", "put", "delete", "patch", "head", "options", "trace"];

/// The paths of the functions that spawn a task.
const SPAWNS: [&[&str]; 2] = [&["tokio", "spawn"], &["tokio", "task", "spawn"]];

/// A use case found in the code, before it has an id: the base its id is made from, what it is called, its
/// entry, where it is, and its package.
pub(crate) struct Offer {
    pub(crate) base: String,
    pub(crate) title: String,
    pub(crate) entry: Entry,
    pub(crate) at: String,
    pub(crate) package: Option<String>,
}

/// The routes and spawned tasks of every file in a module tree outside tests, in file order and in the order
/// each function writes them. A handler offered twice to one actor (two routes to one function) is offered once.
pub(crate) fn offers(ws: &Workspace, files: &Files) -> Vec<Offer> {
    let _spans = Spans;
    let index = Index::new(ws);
    let mut out = Vec::new();
    for (rel, text) in files.as_slice() {
        let Some(facts) = ws.facts.get(rel) else { continue };
        let Some(module) = ws.modules.iter().find(|m| m.file == *rel).filter(|m| !m.test) else { continue };
        let Ok(parsed) = syn::parse_file(text) else { continue };
        let package = ws.crates.get(module.krate).map(|c| c.name.clone());
        for fact in facts.fns.iter().filter(|f| !f.test) {
            let (Some(at), Some(found)) = (index.module_of(rel, &fact.scope), walk::find(&parsed.items, &fact.scope, fact)) else {
                continue;
            };
            let mut scan = Scan { index: &index, module: &at, file: rel, fact, found: Vec::new() };
            scan.attributes(found.attrs);
            scan.visit_block(found.block);
            out.extend(scan.found.into_iter().map(|mut o| {
                o.package.clone_from(&package);
                o
            }));
        }
    }
    // An entry that names no one function (twins under `#[cfg]`) would not analyze, so it is not offered.
    let mut seen = BTreeSet::new();
    out.retain(|o| {
        ws.function(&o.entry.entry).is_ok() && seen.insert((o.entry.entry.clone(), o.entry.site.clone(), o.entry.actor.clone()))
    });
    out
}

/// What one function registers or spawns, read from its attributes and its body.
struct Scan<'a> {
    index: &'a Index<'a>,
    module: &'a ModKey,
    file: &'a str,
    fact: &'a FnFact,
    found: Vec<Offer>,
}

impl Scan<'_> {
    fn id(&self) -> String {
        format!("{}#{}", self.file, self.fact.local_id())
    }

    /// The outside item `path` names here, in full: `get` after `use axum::routing::get` is `axum::routing::get`.
    fn outside(&self, path: &syn::Path) -> Option<Vec<String>> {
        let segments: Vec<String> = path.segments.iter().map(|s| name_of(&s.ident)).collect();
        self.index.outside(self.module, &segments)
    }

    fn offer(&mut self, title: String, entry: String, actor: &str, site: Option<String>, at: String) {
        let base = flowmap_model::suggestion::slug(&title);
        let entry = Entry { entry, actor: actor.to_owned(), event: None, site, language: None };
        self.found.push(Offer { base, title, entry, at, package: None });
    }

    /// The function is its own route when an actix route attribute names it: `#[get("/users/{id}")]`.
    fn attributes(&mut self, attrs: &[syn::Attribute]) {
        for attr in attrs {
            let Some(path) = self.outside(attr.path()) else { continue };
            let [krate, method] = path.as_slice() else { continue };
            if krate != "actix_web" || !METHODS.contains(&method.as_str()) {
                continue;
            }
            let Ok(route) = attr.parse_args_with(|input: syn::parse::ParseStream<'_>| {
                let route: syn::LitStr = input.parse()?;
                input.parse::<proc_macro2::TokenStream>()?;
                Ok(route.value())
            }) else {
                continue;
            };
            let at = format!("{}:{}", self.file, self.fact.line);
            self.offer(format!("{} {route}", method.to_uppercase()), self.id(), "Client", None, at);
        }
    }

    /// The methods and handlers an axum method router holds: `get(list).post(create)`.
    fn method_router<'e>(&self, e: &'e Expr) -> Option<Vec<(String, &'e Expr)>> {
        match unparen(e) {
            Expr::Call(c) => {
                let Expr::Path(p) = unparen(&c.func) else { return None };
                let path = self.outside(&p.path)?;
                let (Some(handler), [krate, routing, method]) = (only(&c.args), path.as_slice()) else { return None };
                (krate == "axum" && routing == "routing" && METHODS.contains(&method.as_str())).then(|| vec![(method.clone(), handler)])
            }
            Expr::MethodCall(m) if METHODS.contains(&name_of(&m.method).as_str()) => {
                let handler = only(&m.args)?;
                let mut all = self.method_router(&m.receiver)?;
                all.push((name_of(&m.method), handler));
                Some(all)
            }
            _ => None,
        }
    }

    /// A handler or task named by its path is its own entry; one made here is this function's, at its line.
    fn handed(&mut self, title: String, e: &Expr, actor: &str) {
        match unparen(e) {
            Expr::Path(p) => {
                let segments: Vec<String> = p.path.segments.iter().map(|s| name_of(&s.ident)).collect();
                if let Some(f) = self.index.function(self.module, self.fact.owner.as_deref(), &segments) {
                    let at = format!("{}:{}", f.file, f.fact.line);
                    self.offer(title, f.id, actor, None, at);
                }
            }
            made @ (Expr::Closure(_) | Expr::Async(_)) => {
                let site = format!("{}:{}", self.file, line_of(made.span()));
                self.offer(title, self.id(), actor, Some(site.clone()), site);
            }
            _ => {}
        }
    }
}

impl<'e> Visit<'e> for Scan<'_> {
    /// An item a body declares is its own function, read on its own.
    fn visit_item(&mut self, _: &'e Item) {}

    /// `.route("/notes", get(list).post(create))` on an axum `Router`, after the routes its receiver adds, as they
    /// are written.
    fn visit_expr_method_call(&mut self, i: &'e syn::ExprMethodCall) {
        visit::visit_expr_method_call(self, i);
        if name_of(&i.method) == "route"
            && i.args.len() == 2
            && let (Some(Expr::Lit(lit)), Some(router)) = (i.args.first(), i.args.iter().nth(1))
            && let Lit::Str(route) = &lit.lit
            && let Some(handlers) = self.method_router(router)
        {
            for (method, handler) in handlers {
                self.handed(format!("{} {}", method.to_uppercase(), route.value()), handler, "Client");
            }
        }
    }

    /// `tokio::spawn(sweep(3))` is a task of `sweep`; `tokio::spawn(async move { … })` one made here.
    fn visit_expr_call(&mut self, i: &'e syn::ExprCall) {
        if let Expr::Path(p) = unparen(&i.func)
            && let Some(path) = self.outside(&p.path)
            && SPAWNS.iter().any(|s| path.iter().map(String::as_str).eq(s.iter().copied()))
            && let Some(task) = only(&i.args)
        {
            match unparen(task) {
                Expr::Call(call) => {
                    if let Expr::Path(f) = unparen(&call.func) {
                        let name = f.path.segments.last().map(|s| name_of(&s.ident)).unwrap_or_default();
                        self.handed(format!("spawn {name}"), &call.func, "Host");
                    }
                }
                made @ Expr::Async(_) => self.handed(format!("spawn in {}", self.fact.name), made, "Host"),
                _ => {}
            }
        }
        visit::visit_expr_call(self, i);
    }
}

/// The one argument of a call, when it has exactly one.
fn only(args: &Punctuated<Expr, Token![,]>) -> Option<&Expr> {
    if args.len() == 1 { args.first() } else { None }
}

/// `e` without the parentheses around it.
fn unparen(e: &Expr) -> &Expr {
    match e {
        Expr::Paren(p) => unparen(&p.expr),
        Expr::Group(g) => unparen(&g.expr),
        _ => e,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use flowmap_model::lang::{Files, Language as _};
    use flowmap_model::suggestion::Suggestion;

    use crate::{Rust, read, suggestions};

    fn files(list: &[(&str, &str)]) -> Files {
        Files::new(list.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect())
    }

    const MANIFEST: &str = "[package]\nname = \"k\"\n[dependencies]\nactix-web = \"4\"\naxum = \"0.8\"\ntokio = \"1\"\n";

    /// Each suggestion as (id, title, entry, actor, site, at).
    fn rows(s: &[Suggestion]) -> Vec<(String, String, String, String, Option<String>, String)> {
        s.iter()
            .map(|s| (s.id.clone(), s.title.clone(), s.entry.entry.clone(), s.entry.actor.clone(), s.entry.site.clone(), s.at.clone()))
            .collect()
    }

    fn row(
        id: &str,
        title: &str,
        entry: &str,
        actor: &str,
        site: Option<&str>,
        at: &str,
    ) -> (String, String, String, String, Option<String>, String) {
        (id.to_owned(), title.to_owned(), entry.to_owned(), actor.to_owned(), site.map(str::to_owned), at.to_owned())
    }

    /// Every suggestion analyzes as it is offered.
    fn all_analyze(fs: &Files, s: &[Suggestion]) {
        for one in s {
            let settings = crate::tests::settings();
            if let Err(e) = Rust.analyze_files(Path::new("."), fs, &one.entry, &settings) {
                panic!("{}: {e:?}", one.id);
            }
        }
    }

    // An axum route's named handler is its own entry, one per method; a closure handler is the function that
    // registers it, at its line; a spawned task is the host application's.
    #[test]
    fn axum_routes_and_spawned_tasks_are_suggested() {
        let main = "mod notes;\n\
                    use axum::{routing::{get, post}, Router};\n\
                    fn app() -> Router {\n\
                    \x20   Router::new()\n\
                    \x20       .route(\"/notes\", get(notes::list).post(notes::create))\n\
                    \x20       .route(\"/health\", get(|| async { \"ok\" }))\n}\n\
                    #[tokio::main]\n\
                    async fn main() {\n\
                    \x20   let _ = app();\n\
                    \x20   tokio::spawn(notes::sweep(3));\n\
                    \x20   tokio::spawn(async move { notes::sweep(1).await });\n}\n";
        let notes = "pub async fn list() -> String { String::new() }\n\
                     pub async fn create(body: String) {}\n\
                     pub async fn sweep(every: u32) {}\n";
        let fs = files(&[("Cargo.toml", MANIFEST), ("src/main.rs", main), ("src/notes.rs", notes)]);
        let s = suggestions(&read(&fs), &fs);
        assert_eq!(
            rows(&s),
            [
                row("k", "k", "src/main.rs#main", "User", None, "src/main.rs:9"),
                row("get-notes", "GET /notes", "src/notes.rs#list", "Client", None, "src/notes.rs:1"),
                row("post-notes", "POST /notes", "src/notes.rs#create", "Client", None, "src/notes.rs:2"),
                row("get-health", "GET /health", "src/main.rs#app", "Client", Some("src/main.rs:6"), "src/main.rs:6"),
                row("spawn-sweep", "spawn sweep", "src/notes.rs#sweep", "Host", None, "src/notes.rs:3"),
                row("spawn-in-main", "spawn in main", "src/main.rs#main", "Host", Some("src/main.rs:12"), "src/main.rs:12"),
            ]
        );
        all_analyze(&fs, &s);
    }

    // One function both routed and spawned is two use cases: the Client's and the host application's.
    #[test]
    fn a_function_routed_and_spawned_is_offered_for_each_actor() {
        let lib = "use axum::{routing::get, Router};\n\
                   pub async fn work() {}\n\
                   pub fn app() -> Router { tokio::spawn(work()); Router::new().route(\"/w\", get(work)) }\n";
        let fs = files(&[("Cargo.toml", MANIFEST), ("src/lib.rs", lib)]);
        let s = suggestions(&read(&fs), &fs);
        assert_eq!(
            rows(&s),
            [
                row("spawn-work", "spawn work", "src/lib.rs#work", "Host", None, "src/lib.rs:2"),
                row("get-w", "GET /w", "src/lib.rs#work", "Client", None, "src/lib.rs:2"),
            ]
        );
    }

    // A handler written twice under `#[cfg]` is no one function: it is not offered, since it would not analyze.
    #[test]
    fn a_handler_defined_twice_is_not_offered() {
        let lib = "use axum::{routing::get, Router};\n\
                   #[cfg(unix)]\n\
                   async fn h() -> u32 { 1 }\n\
                   #[cfg(windows)]\n\
                   async fn h() -> u32 { 2 }\n\
                   pub async fn one() -> u32 { 3 }\n\
                   pub fn app() -> Router { Router::new().route(\"/h\", get(h)).route(\"/one\", get(one)) }\n";
        let fs = files(&[("Cargo.toml", MANIFEST), ("src/lib.rs", lib)]);
        let s = suggestions(&read(&fs), &fs);
        assert_eq!(rows(&s), [row("get-one", "GET /one", "src/lib.rs#one", "Client", None, "src/lib.rs:6")]);
        all_analyze(&fs, &s);
    }

    // An actix route attribute makes its function the Client's use case; an attribute of that name from
    // elsewhere does not, nor does a `route` call that is not axum's, nor a test.
    #[test]
    fn actix_attributes_are_routes_and_lookalikes_are_not() {
        let lib = "mod other;\n\
                   use actix_web::{get, web, HttpResponse};\n\
                   #[get(\"/users/{id}\")]\n\
                   async fn user(path: web::Path<u32>) -> HttpResponse { HttpResponse::Ok().finish() }\n\
                   #[actix_web::post(\"/users\")]\n\
                   async fn add(body: String) -> HttpResponse { HttpResponse::Ok().finish() }\n\
                   #[cfg(test)]\n\
                   mod tests { #[actix_web::get(\"/t\")] async fn t() {} }\n";
        let other = "use crate::other::mine::get;\n\
                     pub mod mine { pub fn get(f: fn()) {} pub struct R; impl R { pub fn route(&self, p: &str, x: ()) {} } }\n\
                     #[get(\"/x\")]\n\
                     fn x() {}\n\
                     fn h() {}\n\
                     pub fn wire(r: mine::R) { r.route(\"/y\", get(h)); }\n";
        let fs = files(&[("Cargo.toml", MANIFEST), ("src/lib.rs", lib), ("src/other.rs", other)]);
        let s = suggestions(&read(&fs), &fs);
        assert_eq!(
            rows(&s),
            [
                row("get-users-id", "GET /users/{id}", "src/lib.rs#user", "Client", None, "src/lib.rs:4"),
                row("post-users", "POST /users", "src/lib.rs#add", "Client", None, "src/lib.rs:6"),
            ]
        );
        all_analyze(&fs, &s);
    }
}
