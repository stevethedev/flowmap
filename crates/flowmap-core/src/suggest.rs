//! Use cases a project probably has, found by reading the code (spec: Rule 6.13).
//!
//! Nothing is run, and nothing is analyzed yet: a suggestion is an entry the person can add to
//! `.flowmap/use-cases.toml` and then open.
//!
//! - A route registration, `x.route({ url, handler })` or `x.get("/path", …, handler)`, is a
//!   Client use case whose entry is the function that registers it and whose site is the
//!   route's key, which does not move when lines change (Rule 6.10).
//! - A queue stage, a `handle` or `process` method whose first parameter is a job, is a
//!   Queue use case.
//! - A stage event handler, `worker.on("filter:completed", handler)`, is a Queue use case
//!   whose site is the event's name: what runs when that stage's job ends.
//! - A repeatable job, `queue.add(name, job, { repeat })`, is a Scheduler use case whose site
//!   is `<queue>:schedule`: the setup that adds it, which the Scheduler starts.

use crate::catalog::{Catalog, EntryPoint};
use crate::workspace::{FnDef, Workspace};
use crate::{AnalyzeError, Entry, workspace};
use oxc_ast::ast::{
    ArrowFunctionBody, BindingPattern, CallExpression, Expression, JSXAttributeItem, JSXAttributeName, JSXAttributeValue, JSXElementName,
    JSXOpeningElement, ObjectProperty, ObjectPropertyKind, Statement, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// A key for `use-cases.toml`: letters, digits and `-`.
    pub id: String,
    pub title: String,
    pub entry: Entry,
    /// `file:line` of what was found, for sorting and for the person to look at.
    pub at: String,
    /// The workspace package the entry is in, for grouping (Rule 1.14); none outside one.
    pub package: Option<String>,
}

impl Suggestion {
    /// The suggestion as a `use-cases.toml` table, its source folder `source` relative to
    /// the project.
    ///
    /// # Errors
    ///
    /// `fmt::Error` from writing the text, which writing to a `String` never gives.
    pub fn to_toml(&self, source: &str) -> Result<String, std::fmt::Error> {
        let q = |s: &str| toml::Value::String(s.to_owned()).to_string();
        let mut out = format!(
            "[{}]\ntitle = {}\nsource = {}\nentry = {}\nactor = {}\n",
            q(&self.id),
            q(&self.title),
            q(source),
            q(&self.entry.entry),
            q(&self.entry.actor)
        );
        if let Some(event) = &self.entry.event {
            writeln!(out, "event = {}", q(event))?;
        }
        if let Some(site) = &self.entry.site {
            writeln!(out, "site = {}", q(site))?;
        }
        Ok(out)
    }
}

const ROUTE_METHODS: &[&str] = &["get", "post", "put", "patch", "delete", "head", "options", "all"];

/// The use cases found under `src`, in file and line order.
///
/// # Errors
///
/// `AnalyzeError::Io` when `src` cannot be read.
pub fn suggest(src: &Path) -> Result<Vec<Suggestion>, AnalyzeError> {
    suggest_with(src, &Catalog::builtin())
}

/// As `suggest`, with `catalog`'s entry points (Rule 6.15): the built-in ones and a
/// project's own.
///
/// # Errors
///
/// `AnalyzeError::Io` when `src` cannot be read.
pub fn suggest_with(src: &Path, catalog: &Catalog) -> Result<Vec<Suggestion>, AnalyzeError> {
    let sources = workspace::Sources::load(src)?;
    let allocs: Vec<oxc_allocator::Allocator> = sources.texts.iter().map(|_| oxc_allocator::Allocator::default()).collect();
    let mut broken = Vec::new();
    let programs = workspace::parse(&sources, &allocs, &mut broken);
    let ws = Workspace::index(&sources, &programs, catalog);
    Ok(find(&ws, &programs))
}

fn find(ws: &Workspace<'_>, programs: &[oxc_ast::ast::Program<'_>]) -> Vec<Suggestion> {
    // By site: the innermost function that registers a route is its entry.
    let mut found: BTreeMap<(String, u32), (u32, Suggestion)> = BTreeMap::new();
    let points = &ws.catalog.entry_point;
    for (i, (f, program)) in ws.files.iter().zip(programs).enumerate().filter(|(_, (f, _))| !is_test(&f.rel)) {
        // A repeatable job is the Scheduler's use case, entered at the innermost function
        // that adds it (Rule 6.18).
        for (start, queue) in Schedules::of(ws, i, program) {
            let inner = f
                .fns
                .iter()
                .filter(|(_, d)| def_span(d).0 <= start && start < def_span(d).1)
                .min_by_key(|(_, d)| def_span(d).1 - def_span(d).0);
            if let Some((name, _)) = inner {
                let s = Suggestion {
                    id: slug(&format!("{queue} schedule")),
                    title: format!("{queue} schedule"),
                    entry: Entry {
                        entry: format!("{}#{name}", f.rel),
                        actor: "Scheduler".into(),
                        event: None,
                        site: Some(format!("{}:{queue}:schedule", f.rel)),
                    },
                    at: format!("{}:{}", f.rel, line(f.text, start)),
                    package: None,
                };
                found.insert((f.rel.clone(), start), (0, s));
            }
        }
        // At the top level, and files that are entry points by where they are and what they
        // export: no function holds them, so the first found stays.
        for (start, s) in top_level(f, program, points).into_iter().chain(files(f, points)) {
            found.entry((f.rel.clone(), start)).or_insert_with(|| (u32::MAX, s));
        }
        let made = made_fns(f, program);
        for (name, def) in &f.fns {
            let span = def_span(def);
            let size = span.1 - span.0;
            let mut entries = Entries { file: f, points, inside: Some(name.as_str()), made: &made, prop: None, out: Vec::new() };
            match def {
                FnDef::Func(func) => {
                    if let Some(b) = &func.body {
                        entries.visit_function_body(b);
                    }
                }
                FnDef::Arrow(a) => entries.visit_arrow_function_expression(a),
            }
            for (start, s) in entries.out {
                let keep = found.get(&(f.rel.clone(), start)).is_none_or(|(s, _)| size < *s);
                if keep {
                    found.insert((f.rel.clone(), start), (size, s));
                }
            }
            if let Some(s) = stage(f, name, def) {
                found.insert((f.rel.clone(), span.0), (span.1 - span.0, s));
            }
            let mut routes = Routes { file: f, out: Vec::new() };
            match def {
                FnDef::Func(func) => {
                    if let Some(b) = &func.body {
                        routes.visit_function_body(b);
                    }
                }
                FnDef::Arrow(a) => match &a.body {
                    ArrowFunctionBody::FunctionBody(b) => routes.visit_function_body(b),
                    other => {
                        if let Some(e) = other.as_expression() {
                            routes.visit_expression(e);
                        }
                    }
                },
            }
            for (start, title, key, actor) in routes.out {
                let size = span.1 - span.0;
                let keep = found.get(&(f.rel.clone(), start)).is_none_or(|(s, _)| size < *s);
                if keep {
                    let s = Suggestion {
                        id: slug(&key),
                        title,
                        entry: Entry {
                            entry: format!("{}#{name}", f.rel),
                            actor: actor.into(),
                            event: None,
                            site: Some(format!("{}:{key}", f.rel)),
                        },
                        at: format!("{}:{}", f.rel, line(f.text, start)),
                        package: None,
                    };
                    found.insert((f.rel.clone(), start), (size, s));
                }
            }
        }
    }
    let mut out: Vec<Suggestion> = found.into_values().map(|(_, s)| s).collect();
    // Ids are unique: a second `get-users` is `get-users-2`.
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for s in &mut out {
        let rel = s.entry.entry.split_once('#').map_or(s.entry.entry.as_str(), |(f, _)| f);
        s.package = ws.package_at(rel);
        let n = seen.entry(s.id.clone()).or_default();
        *n += 1;
        if *n > 1 {
            s.id = format!("{}-{n}", s.id);
        }
    }
    out
}

/// Tests register routes and stages of their own: `*.test.ts`, `*.spec.ts`, and anything
/// under `test/`, `tests/`, `__tests__/` or `e2e/`.
fn is_test(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.contains(".test.")
        || name.contains(".spec.")
        || rel.split('/').any(|d| matches!(d, "test" | "tests" | "__tests__" | "e2e" | "testing"))
}

pub(crate) const fn def_span(def: &FnDef<'_>) -> (u32, u32) {
    match def {
        FnDef::Func(f) => (f.span.start, f.span.end),
        FnDef::Arrow(a) => (a.span.start, a.span.end),
    }
}

fn line(text: &str, start: u32) -> usize {
    text.get(..start as usize).map_or(1, |t| t.matches('\n').count() + 1)
}

/// `Stage.handle(job)`: a method named handle or process whose first parameter is called
/// job or has a type whose name ends in Job.
fn stage(f: &workspace::File<'_>, name: &str, def: &FnDef<'_>) -> Option<Suggestion> {
    let (class, method) = name.rsplit_once('.')?;
    if !matches!(method, "handle" | "process") || class.contains('.') {
        return None;
    }
    let p = def.params().items.first()?;
    let named_job = matches!(&p.pattern, BindingPattern::BindingIdentifier(id) if id.name == "job");
    let typed_job = p.type_annotation.as_ref().is_some_and(|t| {
        let s = t.span;
        f.text.get(s.start as usize..s.end as usize).is_some_and(|t| t.split('<').next().unwrap_or(t).trim_end().ends_with("Job"))
    });
    if !named_job && !typed_job {
        return None;
    }
    let start = def_span(def).0;
    Some(Suggestion {
        id: slug(class),
        title: class.to_owned(),
        entry: Entry { entry: format!("{}#{name}", f.rel), actor: "Queue".into(), event: None, site: None },
        at: format!("{}:{}", f.rel, line(f.text, start)),
        package: None,
    })
}

/// `create-enrichment-review` from `CreateEnrichmentReview`, `SUBMIT_ROUTE` or `/users/:id`.
#[must_use]
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            if c.is_ascii_uppercase() && prev_lower {
                out.push('-');
            }
            prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
            out.push(c.to_ascii_lowercase());
        } else {
            prev_lower = false;
            if !out.ends_with('-') && !out.is_empty() {
                out.push('-');
            }
        }
    }
    let out = out.trim_matches('-').to_owned();
    if out.is_empty() { "use-case".into() } else { out }
}

struct Routes<'f, 'a> {
    file: &'f workspace::File<'a>,
    /// Where the handler starts, a title, the route's key and the actor that calls it.
    out: Vec<(u32, String, String, &'static str)>,
}

impl Routes<'_, '_> {
    fn text(&self, e: &Expression<'_>) -> Option<String> {
        match e.without_parentheses() {
            Expression::StringLiteral(s) => s.value.as_str().map(str::to_owned),
            Expression::Identifier(id) => Some(id.name.to_string()),
            Expression::StaticMemberExpression(m) => self.file.text.get(m.span.start as usize..m.span.end as usize).map(str::to_owned),
            _ => None,
        }
    }
}

fn function_start(e: &Expression<'_>) -> Option<u32> {
    match e.without_parentheses() {
        Expression::ArrowFunctionExpression(a) => Some(a.span.start),
        Expression::FunctionExpression(f) => Some(f.span.start),
        _ => None,
    }
}

impl<'a> Visit<'a> for Routes<'_, 'a> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(m) = &it.callee {
            let method = m.property.name.as_str();
            let args: Vec<&Expression<'_>> = it.arguments.iter().filter_map(|a| a.as_expression()).collect();
            if method == "route"
                && let Some(Expression::ObjectExpression(o)) = args.first().map(|a| a.without_parentheses())
            {
                let prop = |k: &str| {
                    o.properties.iter().find_map(|p| match p {
                        ObjectPropertyKind::ObjectProperty(p) if crate::flow::key_text(&p.key).as_deref() == Some(k) => Some(&p.value),
                        _ => None,
                    })
                };
                let key = prop("url").or_else(|| prop("path")).and_then(|v| self.text(v));
                let handler = prop("handler").and_then(function_start);
                if let (Some(key), Some(start)) = (key, handler) {
                    let verb = prop("method").and_then(|v| self.text(v)).filter(|v| !v.contains('.')).unwrap_or_else(|| "route".into());
                    self.out.push((start, format!("{verb} {key}"), key, "Client"));
                }
            } else if ROUTE_METHODS.contains(&method)
                && let [path, .., handler] = args.as_slice()
                && let Some(key) = self.text(path)
                // A string key must look like a path: `cache.get("x", () => …)` is not a route.
                && (!matches!(path.without_parentheses(), Expression::StringLiteral(_)) || key.starts_with('/'))
                && let Some(start) = function_start(handler)
            {
                self.out.push((start, format!("{} {key}", method.to_uppercase()), key, "Client"));
            } else if method == "on"
                && let [event, handler] = args.as_slice()
                && let Expression::StringLiteral(ev) = event.without_parentheses()
                && let Some(key) = ev.value.as_str()
                && let Some((stage, what)) = key.rsplit_once(':')
                && matches!(what, "completed" | "failed")
                && !stage.is_empty()
            {
                // The handler may be made here or elsewhere: `handlers.filterCompleted`.
                let start = function_start(handler).unwrap_or_else(|| handler.span().start);
                self.out.push((start, format!("{stage} {what}"), key.to_owned(), "Queue"));
            }
        }
        walk::walk_call_expression(self, it);
    }
}

/// Repeatable jobs in a file (Rule 6.18): a call to a sink with `repeat_arg` whose options
/// argument has a `repeat` key, written there or in what a workspace function returns, on a
/// client made for a queue's name (`provider.createQueue(QueueName.Digest)`, or a local
/// `const reports = new Queue("reports")`). Each is where the add starts and the queue's name.
pub(crate) struct Schedules<'w, 'a> {
    ws: &'w Workspace<'a>,
    file: usize,
    /// The sinks' method names and the argument that holds their options.
    methods: Vec<(String, usize)>,
    /// Locals made for a queue, by name.
    clients: BTreeMap<String, String>,
    pub(crate) out: Vec<(u32, String)>,
}

impl<'w, 'a> Schedules<'w, 'a> {
    pub(crate) fn of(ws: &'w Workspace<'a>, file: usize, program: &oxc_ast::ast::Program<'_>) -> Vec<(u32, String)> {
        let methods: Vec<(String, usize)> =
            ws.catalog.sink.iter().filter_map(|s| Some((s.function.rsplit('.').next()?.to_owned(), s.repeat_arg?))).collect();
        if methods.is_empty() {
            return Vec::new();
        }
        let mut v = Self { ws, file, methods, clients: BTreeMap::new(), out: Vec::new() };
        v.visit_program(program);
        v.out
    }

    /// The queue a client is made for: its first argument, a name or an enum member.
    fn made_for(&self, e: &Expression<'_>) -> Option<String> {
        let args = match e.without_parentheses() {
            Expression::AwaitExpression(a) => return self.made_for(&a.argument),
            Expression::NewExpression(n) => &n.arguments,
            Expression::CallExpression(c) => &c.arguments,
            _ => return None,
        };
        let text = self.ws.files.at(self.file).text;
        match args.first()?.as_expression()?.without_parentheses() {
            Expression::StringLiteral(sl) => sl.value.as_str().filter(|v| !v.is_empty()).map(crate::flow::kebab_name),
            Expression::StaticMemberExpression(m) if matches!(m.object, Expression::Identifier(_)) => {
                text.get(m.span.start as usize..m.span.end as usize).map(|p| crate::flow::queue_name(self.ws, p))
            }
            _ => None,
        }
    }

    /// Whether options repeat: `{ repeat: … }`, or a call to a workspace function that writes
    /// a `repeat` key.
    fn repeats(&self, e: &Expression<'_>) -> bool {
        match e.without_parentheses() {
            Expression::ObjectExpression(o) => o
                .properties
                .iter()
                .any(|p| matches!(p, ObjectPropertyKind::ObjectProperty(p) if crate::flow::key_text(&p.key).as_deref() == Some("repeat"))),
            Expression::CallExpression(c) => {
                let Expression::Identifier(id) = c.callee.without_parentheses() else {
                    return false;
                };
                let Some((f, name)) = self.ws.resolve(self.file, id.name.as_str()) else {
                    return false;
                };
                let Some(def) = self.ws.files.at(f).fns.get(&name) else {
                    return false;
                };
                let mut has = HasRepeat(false);
                match def {
                    FnDef::Func(func) => {
                        if let Some(b) = &func.body {
                            has.visit_function_body(b);
                        }
                    }
                    FnDef::Arrow(a) => has.visit_arrow_function_expression(a),
                }
                has.0
            }
            _ => false,
        }
    }
}

struct HasRepeat(bool);

impl<'a> Visit<'a> for HasRepeat {
    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        self.0 |= crate::flow::key_text(&it.key).as_deref() == Some("repeat");
        walk::walk_object_property(self, it);
    }
}

impl<'a> Visit<'a> for Schedules<'_, 'a> {
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let BindingPattern::BindingIdentifier(id) = &it.id
            && let Some(q) = it.init.as_ref().and_then(|e| self.made_for(e))
        {
            self.clients.insert(id.name.to_string(), q);
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(m) = &it.callee
            && let Some((_, arg)) = self.methods.iter().find(|(n, _)| n == m.property.name.as_str())
            && it.arguments.get(*arg).and_then(|a| a.as_expression()).is_some_and(|e| self.repeats(e))
        {
            let queue = match m.object.without_parentheses() {
                Expression::Identifier(id) => self.clients.get(id.name.as_str()).cloned(),
                o => self.made_for(o),
            };
            if let Some(q) = queue {
                self.out.push((it.span.start, q));
            }
        }
        walk::walk_call_expression(self, it);
    }
}

/// The names a file makes functions under, by which a DOM event's handler is named (Rule 6.15):
/// its indexed functions (a method by its own name), and any `const x = () => …`,
/// `const x = useCallback(() => …)`, `function x() {}` or `{ x: () => … }` in it.
pub(crate) fn made_fns(f: &workspace::File<'_>, program: &oxc_ast::ast::Program<'_>) -> BTreeSet<String> {
    struct Made(BTreeSet<String>);
    fn is_fn(e: &Expression<'_>) -> bool {
        match e.without_parentheses() {
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => true,
            Expression::CallExpression(c) => {
                matches!(&c.callee, Expression::Identifier(id) if id.name == "useCallback")
                    && c.arguments.first().and_then(|a| a.as_expression()).is_some_and(is_fn)
            }
            _ => false,
        }
    }
    impl<'a> Visit<'a> for Made {
        fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
            if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&it.id, &it.init)
                && is_fn(init)
            {
                self.0.insert(id.name.to_string());
            }
            walk::walk_variable_declarator(self, it);
        }

        fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
            if is_fn(&it.value)
                && let Some(k) = crate::flow::key_text(&it.key)
            {
                self.0.insert(k);
            }
            walk::walk_object_property(self, it);
        }

        fn visit_statement(&mut self, it: &Statement<'a>) {
            if let Statement::FunctionDeclaration(func) = it
                && let Some(id) = &func.id
            {
                self.0.insert(id.name.to_string());
            }
            walk::walk_statement(self, it);
        }
    }
    let mut made = Made(f.fns.keys().map(|k| k.rsplit('.').next().unwrap_or(k).to_owned()).collect());
    made.visit_program(program);
    made.0
}

/// Registrations at the top level (Rule 6.15): only a named handler, its own entry.
fn top_level(f: &workspace::File<'_>, program: &oxc_ast::ast::Program<'_>, points: &[EntryPoint]) -> Vec<(u32, Suggestion)> {
    let made = BTreeSet::new();
    let mut top = Entries { file: f, points, inside: None, made: &made, prop: None, out: Vec::new() };
    for st in &program.body {
        if let Statement::ExpressionStatement(x) = st
            && let Expression::CallExpression(c) = x.expression.without_parentheses()
        {
            top.call(c);
        }
    }
    top.out
}

/// A file entry point (Rule 6.15): each export it names that the file makes, titled by the
/// folders the pattern's last `**` stood for: `GET /users/[id]`.
fn files(f: &workspace::File<'_>, points: &[EntryPoint]) -> Vec<(u32, Suggestion)> {
    let mut out = Vec::new();
    for p in points {
        let EntryPoint::File { files, exports, actor } = p else { continue };
        let Some(route) = crate::catalog::glob(files, &f.rel) else { continue };
        for e in exports {
            let Some(def) = f.fns.get(e) else { continue };
            let start = def_span(def).0;
            out.push((
                start,
                Suggestion {
                    id: slug(&format!("{e} {route}")),
                    title: format!("{e} /{route}"),
                    entry: Entry { entry: format!("{}#{e}", f.rel), actor: actor.clone(), event: None, site: None },
                    at: format!("{}:{}", f.rel, line(f.text, start)),
                    package: None,
                },
            ));
        }
    }
    out
}

/// Registrations and DOM events the catalog's entry points name (Rule 6.15), inside a function
/// (its name), or at the top level, where only a named handler makes a suggestion.
struct Entries<'f, 'a> {
    file: &'f workspace::File<'a>,
    points: &'f [EntryPoint],
    inside: Option<&'f str>,
    /// The names functions are made under in the file (`made_fns`).
    made: &'f BTreeSet<String>,
    /// Where the value of the object property being visited starts, and its key.
    prop: Option<(u32, String)>,
    /// Where each starts, and the suggestion, its id not yet made unique.
    out: Vec<(u32, Suggestion)>,
}

/// A callee's root name and the dotted names after it, calls in a chain skipped.
fn callee_path(e: &Expression<'_>) -> Option<(String, Vec<String>)> {
    match e.without_parentheses() {
        Expression::Identifier(id) => Some((id.name.to_string(), Vec::new())),
        Expression::ThisExpression(_) => Some(("this".to_owned(), Vec::new())),
        Expression::StaticMemberExpression(m) => {
            let (root, mut rest) = callee_path(&m.object)?;
            rest.push(m.property.name.to_string());
            Some((root, rest))
        }
        Expression::CallExpression(c) => callee_path(&c.callee),
        _ => None,
    }
}

impl Entries<'_, '_> {
    fn text(&self, e: &Expression<'_>) -> Option<String> {
        match e.without_parentheses() {
            Expression::StringLiteral(s) => s.value.as_str().map(str::to_owned),
            Expression::Identifier(id) => Some(id.name.to_string()),
            Expression::StaticMemberExpression(m) => Some(self.file.source(m.span).to_owned()),
            _ => None,
        }
    }

    fn push(&mut self, start: u32, title: String, entry: Entry) {
        let at = format!("{}:{}", self.file.rel, line(self.file.text, start));
        self.out.push((start, Suggestion { id: slug(&title), title, entry, at, package: None }));
    }

    fn call(&mut self, it: &CallExpression<'_>) {
        let Some((root, rest)) = callee_path(&it.callee) else { return };
        let (module, names): (Option<&str>, Vec<String>) = match self.file.imports.get(&root) {
            Some(imp) if imp.name == "*" || imp.name == "default" => (Some(&imp.module), rest),
            Some(imp) => (Some(&imp.module), std::iter::once(imp.name.clone()).chain(rest).collect()),
            None => (None, std::iter::once(root).chain(rest).collect()),
        };
        let path: Vec<&str> = names.iter().map(String::as_str).collect();
        let Some(EntryPoint::Call { handler, title, actor, .. }) = self.points.iter().find(|p| p.calls(module, &path)) else {
            return;
        };
        let args: Vec<&Expression<'_>> = it.arguments.iter().filter_map(|a| a.as_expression()).collect();
        let Some(h) = args.get(*handler).map(|h| h.without_parentheses()) else { return };
        let last = path.last().copied().unwrap_or_default();
        let by_arg = title.and_then(|i| args.get(i)).and_then(|a| self.text(a));
        let by_key = self.prop.as_ref().filter(|(at, _)| *at == it.span.start).map(|(_, k)| k.clone());
        let title = by_arg.or(by_key).map_or_else(|| last.to_owned(), |t| format!("{last} {t}"));
        let inline = function_start(h);
        let own = |name: &str| -> Option<String> { self.file.fns.contains_key(name).then(|| format!("{}#{name}", self.file.rel)) };
        let named_fn = match h {
            Expression::Identifier(id) => own(id.name.as_str()),
            _ => None,
        };
        let entry = |entry: String, site: Option<String>| Entry { entry, actor: actor.clone(), event: None, site };
        let rel = &self.file.rel;
        match self.inside {
            Some(f) => {
                // The key the walk names a site by: the first argument's text, when it is not the
                // handler and holds no space (`registerJob("rebuild-index", fn)`).
                let key = (*handler != 0)
                    .then(|| args.first().and_then(|a| self.text(a)))
                    .flatten()
                    .filter(|k| !k.is_empty() && !k.contains(char::is_whitespace));
                if let Some(k) = key.filter(|_| inline.is_some() || named_fn.is_some()) {
                    self.push(inline.unwrap_or(it.span.start), title, entry(format!("{rel}#{f}"), Some(format!("{rel}:{k}"))));
                } else if let Some(start) = inline {
                    let site = format!("{rel}:{}", line(self.file.text, start));
                    self.push(start, title, entry(format!("{rel}#{f}"), Some(site)));
                } else if let Some(e) = named_fn {
                    self.push(it.span.start, title, entry(e, None));
                }
            }
            None => {
                if let Some(e) = named_fn {
                    self.push(it.span.start, title, entry(e, None));
                }
            }
        }
    }

    fn dom(&mut self, it: &JSXOpeningElement<'_>) {
        let (Some(component), JSXElementName::Identifier(tag)) = (self.inside, &it.name) else { return };
        for item in &it.attributes {
            let JSXAttributeItem::Attribute(attr) = item else { continue };
            let JSXAttributeName::Identifier(name) = &attr.name else { continue };
            let prop = name.name.as_str();
            let Some(actor) = self.points.iter().find_map(|p| match p {
                EntryPoint::Jsx { props, actor } if crate::catalog::prop_matches(props, prop) => Some(actor.clone()),
                _ => None,
            }) else {
                continue;
            };
            let Some(JSXAttributeValue::ExpressionContainer(value)) = &attr.value else { continue };
            let Some(e) = value.expression.as_expression() else { continue };
            let event = prop.strip_prefix("on").unwrap_or(prop).to_owned();
            let rel = &self.file.rel;
            // A name the file makes no function under is a prop or a value the component was
            // handed: whoever renders it makes the function, so the walk has nothing to run.
            let named = |n: &str| self.made.contains(n).then(|| (format!("{rel}:{n}"), n.to_owned()));
            let (site, what) = match e.without_parentheses() {
                Expression::Identifier(id) => {
                    let Some(n) = named(id.name.as_str()) else { continue };
                    n
                }
                Expression::StaticMemberExpression(m) => {
                    let Some(n) = named(m.property.name.as_str()) else { continue };
                    n
                }
                Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => {
                    (format!("{rel}:{}", line(self.file.text, attr.span.start)), tag.name.to_string())
                }
                _ => continue,
            };
            let title = format!("{component} {what} {event}");
            let entry = Entry { entry: format!("{rel}#{component}"), actor, event: Some(event), site: Some(site) };
            self.push(attr.span.start, title, entry);
        }
    }
}

impl<'a> Visit<'a> for Entries<'_, 'a> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        self.call(it);
        walk::walk_call_expression(self, it);
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        let was = self.prop.take();
        self.prop = crate::flow::key_text(&it.key).map(|k| (it.value.span().start, k));
        walk::walk_object_property(self, it);
        self.prop = was;
    }

    fn visit_jsx_opening_element(&mut self, it: &JSXOpeningElement<'a>) {
        self.dom(it);
        walk::walk_jsx_opening_element(self, it);
    }
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn test_files_are_skipped() {
        assert!(super::is_test("src/routes/a.test.ts"));
        assert!(super::is_test("e2e/flows/login.ts"));
        assert!(super::is_test("packages/x/src/__tests__/y.ts"));
        assert!(!super::is_test("src/routes/testimonials.ts"));
    }

    #[test]
    fn slugs_are_kebab_case() {
        assert_eq!(slug("EnrichmentHubspotDeliveryStage"), "enrichment-hubspot-delivery-stage");
        assert_eq!(slug("SUBMIT_ENRICHMENT_DECISION_ROUTE"), "submit-enrichment-decision-route");
        assert_eq!(slug("/users/:id"), "users-id");
        assert_eq!(slug("$$"), "use-case");
    }
}
