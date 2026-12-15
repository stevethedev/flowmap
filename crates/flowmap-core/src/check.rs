//! Upkeep (design: Teaching Flowmap): whether each use case still finds its code.
//!
//! A lookup in the indexed folder, not a walk, and where a broken one may have gone, only from
//! names the code gives: the same function in another file, the one method left of its class,
//! the same key in another file, or the functions made in its entry.

use crate::catalog::Catalog;
use crate::flow::call_key_in;
use crate::suggest::def_span;
use crate::workspace::{File, Workspace};
use crate::{AnalyzeError, Entry, workspace};
use oxc_ast::ast::{
    ArrowFunctionExpression, BindingPattern, CallExpression, Expression, JSXAttribute, JSXAttributeValue, JSXExpression,
    ObjectPropertyKind, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// One use case's health.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Health {
    pub id: String,
    /// What the use case says now.
    pub entry: String,
    pub site: Option<String>,
    /// Why its entry or site finds nothing; none when it is fine.
    pub problem: Option<String>,
    /// Where a broken one may have gone, each from a name in the code.
    pub candidates: Vec<Candidate>,
    /// For a line site whose function a keyed call is handed: the key site, which survives
    /// edits above it.
    pub key_site: Option<String>,
}

/// An entry and site a broken use case may be pointed at, and why.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Candidate {
    pub entry: String,
    pub site: Option<String>,
    pub why: String,
}

/// Checks each of `cases`, all with their entries in `src`.
///
/// # Errors
///
/// `AnalyzeError::Io` when `src` cannot be read.
pub fn check(src: &Path, cases: &[(String, Entry)], catalog: &Catalog) -> Result<Vec<Health>, AnalyzeError> {
    Ok(check_sources(&workspace::Sources::load(src)?, cases, catalog))
}

pub(crate) fn check_sources(sources: &workspace::Sources, cases: &[(String, Entry)], catalog: &Catalog) -> Vec<Health> {
    let allocs: Vec<oxc_allocator::Allocator> = sources.texts.iter().map(|_| oxc_allocator::Allocator::default()).collect();
    let mut broken = Vec::new();
    let programs = workspace::parse(sources, &allocs, &mut broken);
    let ws = Workspace::index(sources, &programs, catalog);
    let made: Vec<BTreeSet<String>> = ws.files.iter().zip(&programs).map(|(f, p)| crate::suggest::made_fns(f, p)).collect();
    // The names any file makes a function under: `handlers.done` is a function some file made.
    let all: BTreeSet<&str> = made.iter().flatten().map(String::as_str).collect();
    let places: Vec<Places> = ws
        .files
        .iter()
        .zip(&programs)
        .zip(&made)
        .enumerate()
        .map(|(i, ((f, p), m))| Places::of(&Names { ws: &ws, file: i, made: m, all: &all, results: &results_of(p) }, f, p))
        .collect();
    let lookup = Lookup { ws: &ws, places: &places };
    cases.iter().map(|(id, e)| lookup.health(id, e)).collect()
}

/// Where functions are made and handed in one file.
#[derive(Default)]
struct Places {
    /// By line: the function made there, the indexed function it is made in, and the key of
    /// the call it is handed to.
    made: BTreeMap<usize, (Option<String>, Option<String>)>,
    /// By key: the indexed functions a call with that key is made in.
    keys: BTreeMap<String, BTreeSet<String>>,
    /// Names and members a JSX attribute is given (`onClick={exportDrawing}`), each with the
    /// indexed function the attribute is in (empty at the top level).
    jsx: BTreeSet<(String, String)>,
}

/// The names a file's calls may hand a function by, for a lookup without a walk.
struct Names<'n, 'a> {
    ws: &'n Workspace<'a>,
    file: usize,
    /// The names the file makes functions under (`suggest::made_fns`).
    made: &'n BTreeSet<String>,
    /// The names any file makes functions under.
    all: &'n BTreeSet<&'n str>,
    /// The names the file binds to what a call returns, which may be a function: `const h = make()`.
    results: &'n BTreeSet<String>,
}

/// The names `program` binds to a call's result (`const h = make()`, `await` too).
fn results_of(program: &oxc_ast::ast::Program<'_>) -> BTreeSet<String> {
    struct Results(BTreeSet<String>);
    impl<'a> Visit<'a> for Results {
        fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
            let call = it.init.as_ref().map(|e| match e.without_parentheses() {
                Expression::AwaitExpression(a) => a.argument.without_parentheses(),
                e => e,
            });
            if let (BindingPattern::BindingIdentifier(id), Some(Expression::CallExpression(_))) = (&it.id, call) {
                self.0.insert(id.name.to_string());
            }
            walk::walk_variable_declarator(self, it);
        }
    }
    let mut r = Results(BTreeSet::new());
    r.visit_program(program);
    r.0
}

impl Names<'_, '_> {
    /// Whether `e`, given to a call, is a function the walk can find without running anything:
    /// one made there (in an object too, `route({ url, handler })`), a name the file makes or a
    /// workspace function it imports, a local a call returned (`const h = make()`), a method of
    /// the file's own (`this.handle`, `.bind` too), or a member some file makes a function under,
    /// at any depth (`routes.jobs.handler`).
    fn hands_fn(&self, e: &Expression<'_>) -> bool {
        match e.without_parentheses() {
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => true,
            Expression::Identifier(id) => {
                let n = id.name.as_str();
                self.made.contains(n)
                    || self.results.contains(n)
                    || self.ws.resolve(self.file, n).is_some_and(|(f, name)| self.ws.files.at(f).fns.contains_key(&name))
            }
            Expression::StaticMemberExpression(m) => {
                let name = m.property.name.as_str();
                match m.object.without_parentheses() {
                    Expression::ThisExpression(_) => self.made.contains(name),
                    Expression::Identifier(_) | Expression::StaticMemberExpression(_) => self.all.contains(name),
                    _ => false,
                }
            }
            // `this.handle.bind(this)`: the function bound.
            Expression::CallExpression(c) => match c.callee.without_parentheses() {
                Expression::StaticMemberExpression(m) if m.property.name == "bind" => self.hands_fn(&m.object),
                _ => false,
            },
            Expression::ObjectExpression(o) => o.properties.iter().any(|p| match p {
                ObjectPropertyKind::ObjectProperty(p) => self.hands_fn(&p.value),
                ObjectPropertyKind::SpreadProperty(_) => false,
            }),
            _ => false,
        }
    }
}

impl Places {
    /// Whether key `k` finds the function made at `line`: its calls are made in one function, and
    /// of the functions made for a call with that key this is the first, since the walk finds a
    /// key site at the first and a later one keeps its line (Rule 6.16).
    fn key_names(&self, line: usize, k: &str) -> bool {
        self.keys.get(k).is_some_and(|ins| ins.len() == 1)
            && self.made.iter().find(|(_, (_, key))| key.as_deref() == Some(k)).is_some_and(|(first, _)| *first == line)
    }

    /// Whether a JSX attribute in function `inside` is given a function named `name`.
    fn jsx_in(&self, inside: &str, name: &str) -> bool {
        self.jsx.contains(&(inside.to_owned(), name.to_owned()))
    }

    fn of(names: &Names<'_, '_>, f: &File<'_>, program: &oxc_ast::ast::Program<'_>) -> Self {
        let mut spans: Vec<(u32, u32, &str)> = f
            .fns
            .iter()
            .map(|(n, d)| {
                let (a, b) = def_span(d);
                (a, b, n.as_str())
            })
            .collect();
        // Innermost first: the smallest span that holds a place is its function.
        spans.sort_by_key(|(a, b, _)| b - a);
        let mut v = Visitor { text: f.text, spans, names, out: Self::default() };
        v.visit_program(program);
        // A DOM event is named by a function its component makes, or the file's top level does,
        // not by a prop it was handed nor by what another component makes (`suggest::made_near`).
        let top = crate::suggest::made_at_top(f, program);
        let mut near: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        v.out.jsx.retain(|(inside, n)| {
            let made = near
                .entry(inside.clone())
                .or_insert_with(|| f.fns.get(inside.as_str()).map_or_else(|| top.clone(), |def| crate::suggest::made_near(f, def, &top)));
            made.contains(n)
        });
        // A repeatable job is found by `<queue>:schedule` in the function that adds it.
        for (start, queue) in crate::suggest::Schedules::of(names.ws, names.file, program) {
            let inside = v.inside(start).unwrap_or_default();
            v.out.keys.entry(format!("{queue}:schedule")).or_default().insert(inside);
        }
        v.out
    }
}

struct Visitor<'t, 'n, 'a> {
    text: &'t str,
    spans: Vec<(u32, u32, &'t str)>,
    names: &'t Names<'n, 'a>,
    out: Places,
}

impl Visitor<'_, '_, '_> {
    fn inside(&self, at: u32) -> Option<String> {
        self.spans.iter().find(|(a, b, _)| *a <= at && at < *b).map(|(_, _, n)| (*n).to_owned())
    }

    fn line(&self, at: u32) -> usize {
        self.text.get(..at as usize).map_or(1, |t| t.matches('\n').count() + 1)
    }

    /// A function made at `at`, when no call it is handed to has said so first. It is made in
    /// the function around it, not in itself: `export const main = () => {…}` starts `main`'s span.
    fn made(&mut self, at: u32, key: Option<String>) {
        let inside = self.spans.iter().find(|(a, b, _)| *a < at && at < *b).map(|(_, _, n)| (*n).to_owned());
        self.out.made.entry(self.line(at)).or_insert((inside, key));
    }
}

const fn is_fn(e: &Expression<'_>) -> bool {
    matches!(e, Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_))
}

impl<'a> Visit<'a> for Visitor<'_, '_, '_> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let key = call_key_in(self.text, it);
        // A keyed call handed a function: the walk finds a site by key in any function made in
        // the call, `route({ url, handler })` included, and one a call is handed by name. A call
        // handed none, `console.log("digest")`, gives the walk nothing to run.
        let handed = it.arguments.iter().filter_map(|a| a.as_expression()).filter(|e| self.names.hands_fn(e)).count();
        // A key belongs to the first call with it that is handed a function, made there or not
        // (`queue.consume("mail", cb)`): a later call's function keeps its line (Rule 6.16).
        let first = key.as_ref().is_some_and(|k| !self.out.keys.contains_key(k));
        if let Some(k) = key.as_ref().filter(|_| handed > 0) {
            let inside = self.inside(it.span.start).unwrap_or_default();
            self.out.keys.entry(k.clone()).or_default().insert(inside);
        }
        // The key names a function made here only when the call is handed no other: the walk
        // runs every function `queue.retry("audit", a, b)` is handed, so its key is neither's,
        // and a later `queue.process("audit", …)` does not get it either.
        let own = key.filter(|_| handed == 1 && first);
        for a in &it.arguments {
            if let Some(e) = a.as_expression().filter(|e| is_fn(e)) {
                self.made(e.span().start, own.clone());
            }
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.made(it.span.start, None);
        walk::walk_arrow_function_expression(self, it);
    }

    fn visit_expression(&mut self, it: &Expression<'a>) {
        if let Expression::FunctionExpression(f) = it {
            self.made(f.span.start, None);
        }
        walk::walk_expression(self, it);
    }

    fn visit_jsx_attribute(&mut self, it: &JSXAttribute<'a>) {
        if let Some(JSXAttributeValue::ExpressionContainer(c)) = &it.value {
            match &c.expression {
                JSXExpression::Identifier(id) => {
                    let inside = self.inside(it.span.start).unwrap_or_default();
                    self.out.jsx.insert((inside, id.name.to_string()));
                }
                // `handlers.remove` is named `remove`, as the walk names it.
                JSXExpression::StaticMemberExpression(m) => {
                    let inside = self.inside(it.span.start).unwrap_or_default();
                    self.out.jsx.insert((inside, m.property.name.to_string()));
                }
                // A DOM event's inline handler is found by the line of its attribute.
                JSXExpression::ArrowFunctionExpression(_) | JSXExpression::FunctionExpression(_) => self.made(it.span.start, None),
                _ => {}
            }
        }
        walk::walk_jsx_attribute(self, it);
    }
}

struct Lookup<'l, 'a> {
    ws: &'l Workspace<'a>,
    places: &'l [Places],
}

impl Lookup<'_, '_> {
    fn file(&self, rel: &str) -> Option<usize> {
        self.ws.files.iter().position(|f| f.rel == rel)
    }

    fn health(&self, id: &str, e: &Entry) -> Health {
        let mut h = Health {
            id: id.to_owned(),
            entry: e.entry.clone(),
            site: e.site.clone(),
            problem: None,
            candidates: Vec::new(),
            key_site: None,
        };
        let Some((rel, name)) = e.entry.split_once('#') else {
            h.problem = Some(format!("{} names no function: write file#function", e.entry));
            return h;
        };
        let Some(file) = self.file(rel) else {
            h.problem = Some(format!("{rel} is not in the folder"));
            h.candidates = self.same_name(rel, name, e.site.as_deref());
            return h;
        };
        if self.ws.find(&e.entry).is_none() {
            h.problem = Some(format!("{rel} has no function {name}"));
            let mut c = self.same_name(rel, name, e.site.as_deref());
            c.extend(self.renamed_method(file, name));
            h.candidates = c;
            return h;
        }
        let Some(site) = &e.site else { return h };
        let Some((srel, at)) = site.split_once(':') else {
            h.problem = Some(format!("{site} names no place: write file:line or file:KEY"));
            return h;
        };
        let Some(sf) = self.file(srel) else {
            h.problem = Some(format!("{srel} is not in the folder"));
            return h;
        };
        let p = self.places.get(sf);
        if let Ok(line) = at.parse::<usize>() {
            match p.and_then(|p| p.made.get(&line)) {
                Some((_, Some(k))) if p.is_some_and(|p| p.key_names(line, k)) => {
                    h.key_site = Some(format!("{srel}:{k}"));
                }
                Some(_) => {}
                None => {
                    h.problem = Some(format!("no function is made at {site}"));
                    h.candidates = self.made_in(sf, srel, name, &e.entry);
                }
            }
            return h;
        }
        let found = p.is_some_and(|p| p.keys.contains_key(at) || p.jsx_in(name, at)) || self.ws.files.at(sf).fns.contains_key(at);
        if !found {
            h.problem = Some(format!("nothing in {srel} is handed by {at}"));
            h.candidates = self.same_key(sf, at);
        }
        h
    }

    /// The same function in another file; a key site goes with it when that file has the key.
    fn same_name(&self, rel: &str, name: &str, site: Option<&str>) -> Vec<Candidate> {
        let key = site.and_then(|s| s.split_once(':')).map(|(_, k)| k).filter(|k| k.parse::<usize>().is_err());
        let mut out: Vec<Candidate> = self
            .ws
            .files
            .iter()
            .zip(self.places)
            .filter(|(f, _)| f.rel != rel && f.fns.contains_key(name))
            .map(|(f, p)| Candidate {
                entry: format!("{}#{name}", f.rel),
                site: key.filter(|k| p.keys.contains_key(*k) || p.jsx_in(name, k)).map(|k| format!("{}:{k}", f.rel)),
                why: format!("{name} is in {}", f.rel),
            })
            .collect();
        out.sort();
        out
    }

    /// `Class.m` gone from a class that has one method left besides its constructor.
    fn renamed_method(&self, file: usize, name: &str) -> Option<Candidate> {
        let (class, _) = name.split_once('.')?;
        let f = self.ws.files.at(file);
        let prefix = format!("{class}.");
        let mut left = f.fns.keys().filter(|k| k.starts_with(&prefix) && k.as_str() != format!("{class}.constructor"));
        let only = left.next()?;
        left.next().is_none().then(|| Candidate {
            entry: format!("{}#{only}", f.rel),
            site: None,
            why: format!("{only} is the one method {class} has now"),
        })
    }

    /// The functions made in the entry's function, each by its key where it has one.
    fn made_in(&self, file: usize, rel: &str, name: &str, entry: &str) -> Vec<Candidate> {
        let Some(p) = self.places.get(file) else { return Vec::new() };
        let sites: BTreeSet<String> = p
            .made
            .iter()
            .filter(|(_, (inside, _))| inside.as_deref() == Some(name))
            .map(|(line, (_, key))| match key {
                Some(k) if p.key_names(*line, k) => format!("{rel}:{k}"),
                _ => format!("{rel}:{line}"),
            })
            .collect();
        sites.into_iter().map(|s| Candidate { entry: entry.to_owned(), site: Some(s), why: format!("made in {name}") }).collect()
    }

    /// The key in another file, in the function its call is made in.
    fn same_key(&self, file: usize, key: &str) -> Vec<Candidate> {
        let mut out = Vec::new();
        for (i, (f, p)) in self.ws.files.iter().zip(self.places).enumerate() {
            if i == file {
                continue;
            }
            for inside in p.keys.get(key).into_iter().flatten().filter(|n| !n.is_empty()) {
                out.push(Candidate {
                    entry: format!("{}#{inside}", f.rel),
                    site: Some(format!("{}:{key}", f.rel)),
                    why: format!("{key} is handed in {}", f.rel),
                });
            }
        }
        out.sort();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn health(files: &[(&str, &str)], entry: &str, site: &str) -> Health {
        let sources =
            workspace::Sources::from_files(Path::new("/src"), files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
        let e = Entry { entry: entry.into(), actor: "Queue".into(), event: None, site: Some(site.into()) };
        check_sources(&sources, &[("case".to_owned(), e)], &Catalog::builtin()).remove(0)
    }

    /// `export const main = () => {…}` is made at the top level, not inside itself: a lost line
    /// site is offered what `main` makes, never `main`.
    #[test]
    fn a_function_is_not_made_inside_itself() {
        let text = "import * as queue from \"bullish\";\nexport const main = () => {\n  queue.later(async (at: string) => at);\n};\n";
        let h = health(&[("jobs/main.ts", text)], "jobs/main.ts#main", "jobs/main.ts:40");
        let sites: Vec<Option<&str>> = h.candidates.iter().map(|c| c.site.as_deref()).collect();
        assert_eq!(sites, [Some("jobs/main.ts:3")], "{h:?}");
    }

    /// A key names the function its call is handed: a call with the key and no function finds
    /// nothing for the walk to run.
    #[test]
    fn a_keyed_call_handed_no_function_is_broken() {
        let site = "jobs/digest.ts:digest";
        let given = |args: &str| {
            let text = format!(
                "import * as queue from \"bullish\";\nimport {{ fromThere }} from \"./there\";\nimport {{ make }} from \"./make\";\n\
                 const config = {{ n: 1 }};\nfunction named(job: string) {{ return job; }}\nexport function main(): void {{\n  \
                 const h = make();\n  queue.process({args});\n}}\n"
            );
            let there = "export function fromThere(job: string) { return job; }\n";
            let make = "export function make() { return { run: (job: string) => job }; }\n";
            health(&[("jobs/digest.ts", &text), ("jobs/there.ts", there), ("jobs/make.ts", make)], "jobs/digest.ts#main", site).problem
        };
        assert_eq!(given("\"digest\""), Some("nothing in jobs/digest.ts is handed by digest".into()));
        assert_eq!(given("\"digest\", config"), Some("nothing in jobs/digest.ts is handed by digest".into()));
        assert_eq!(given("\"digest\", (job: string) => job"), None);
        assert_eq!(given("\"digest\", named"), None);
        assert_eq!(given("\"digest\", fromThere"), None);
        assert_eq!(given("\"digest\", h.run"), None);
        assert_eq!(given("{ path: \"digest\", handler: named }"), None);
    }

    /// The walk also finds a method handed through `this`, a member of a member, and a local a
    /// call made: a working site handed one of these is not broken.
    #[test]
    fn a_keyed_call_handed_a_method_a_member_path_or_a_made_local_is_kept() {
        let site = "jobs/digest.ts:digest";
        let given = |args: &str| {
            let text = format!(
                "import * as queue from \"bullish\";\nimport {{ make }} from \"./make\";\n\
                 const routes = {{ jobs: {{ handler: (job: string) => job }} }};\nexport class Stage {{\n  \
                 handle(job: string) {{ return job; }}\n  main(): void {{\n    const h = make();\n    queue.process({args});\n  }}\n}}\n"
            );
            let make = "export function make() { return (job: string) => job; }\n";
            health(&[("jobs/digest.ts", &text), ("jobs/make.ts", make)], "jobs/digest.ts#Stage.main", site).problem
        };
        assert_eq!(given("\"digest\", this.handle"), None);
        assert_eq!(given("\"digest\", this.handle.bind(this)"), None);
        assert_eq!(given("\"digest\", routes.jobs.handler"), None);
        assert_eq!(given("\"digest\", h"), None);
        assert_eq!(given("\"digest\", this.missing"), Some("nothing in jobs/digest.ts is handed by digest".into()));
    }
}
