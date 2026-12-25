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
use crate::workspace::{FnDef, WRAPPERS, Workspace};
use crate::{AnalyzeError, Entry, workspace};
use oxc_ast::ast::{
    Argument, ArrayExpression, ArrowFunctionBody, ArrowFunctionExpression, AssignmentExpression, AssignmentOperator, AssignmentPattern,
    AssignmentTarget, AssignmentTargetMaybeDefault, AssignmentTargetProperty, AssignmentTargetPropertyIdentifier, BinaryOperator,
    BindingIdentifier, BindingPattern, BlockStatement, CallExpression, CatchClause, CatchParameter, ClassBody, ClassElement,
    ConditionalExpression, Declaration, ExportDefaultDeclarationKind, Expression, ForInStatement, ForOfStatement, ForStatement,
    ForStatementInit, ForStatementLeft, FormalParameters, FunctionBody, IfStatement, JSXAttributeItem, JSXAttributeName, JSXAttributeValue,
    JSXElementName, JSXOpeningElement, LogicalExpression, LogicalOperator, MethodDefinition, ObjectExpression, ObjectProperty,
    ObjectPropertyKind, Program, ReturnStatement, SimpleAssignmentTarget, Statement, SwitchStatement, TSInterfaceDeclaration, TSType,
    TSTypeAliasDeclaration, UnaryExpression, UnaryOperator, VariableDeclaration, VariableDeclarationKind, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use std::collections::{BTreeMap, BTreeSet, HashMap};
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

/// A repeatable job is the Scheduler's use case, entered at the innermost function that adds it
/// (Rule 6.18).
fn schedules(
    ws: &Workspace<'_>,
    (i, f): (usize, &workspace::File<'_>),
    program: &Program<'_>,
    found: &mut BTreeMap<(String, u32), (u32, u32, Suggestion)>,
) {
    for (start, queue) in Schedules::of(ws, i, program) {
        if let Some((name, _)) = innermost_fn(f, start) {
            let entry = format!("{}#{name}", f.rel);
            let site = format!("{}:{queue}:schedule", f.rel);
            // Adds to one queue in one function are one use case: the first add's.
            if found.values().any(|(.., s)| s.entry.entry == entry && s.entry.site.as_deref() == Some(site.as_str())) {
                continue;
            }
            let s = Suggestion {
                id: slug(&format!("{queue} schedule")),
                title: format!("{queue} schedule"),
                entry: Entry { entry, actor: "Scheduler".into(), event: None, site: Some(site) },
                at: format!("{}:{}", f.rel, line(f.text, start)),
                package: None,
            };
            found.insert((f.rel.clone(), start), (0, start, s));
        }
    }
}

fn find(ws: &Workspace<'_>, programs: &[Program<'_>]) -> Vec<Suggestion> {
    // By site: the innermost function that registers a route is its entry. Beside each, the
    // order the walk collects it in (`Entries::out`).
    let mut found: BTreeMap<(String, u32), (u32, u32, Suggestion)> = BTreeMap::new();
    let points = &ws.catalog.entry_point;
    for (index, (f, program)) in ws.files.iter().zip(programs).enumerate().filter(|(_, (f, _))| !is_test(&f.rel)) {
        schedules(ws, (index, f), program, &mut found);
        // At the top level, and files that are entry points by where they are and what they
        // export: no function holds them, so the first found stays.
        let top = made_at_top(ws, index, program);
        let (top_found, mut deferred) = top_level(ws, index, f, program, &top);
        for (start, order, s) in top_found.into_iter().chain(files(f, program, points).into_iter().map(|(start, s)| (start, start, s))) {
            found.entry((f.rel.clone(), start)).or_insert_with(|| (u32::MAX, order, s));
        }
        // Routes and stage events, held until every registration's deferred handler is known.
        let mut later = Vec::new();
        for (name, def) in &f.fns {
            let span = def_span(def);
            let size = span.1 - span.0;
            let params = match def {
                FnDef::Func(func) => &*func.params,
                FnDef::Arrow(a) => &*a.params,
            };
            let scopes = Scopes::with_locals(ws, index, def, bound_in(def, params));
            let made = MadeFns::of(&scopes, &top);
            let shadowed = params_of(params);
            let called = through_kept(called_in(def), &scopes.kept, &given_twice(def));
            let kept = scopes.kept.clone();
            let hidden: BTreeSet<String> = scopes.locals.iter().chain(&shadowed).cloned().collect();
            let held = held_in(ws, index, &hidden, def);
            let mut entries = Entries {
                ws,
                index,
                file: f,
                inside: Some(name.as_str()),
                made: &made,
                scopes,
                called: &called,
                order_at: None,
                hook_run: None,
                hook_order: None,
                held: &held,
                holder: None,
                own: shadowed.len(),
                shadowed,
                prop: None,
                out: Vec::new(),
                deferred: Vec::new(),
                covered: BTreeSet::new(),
                handed: BTreeSet::new(),
            };
            entries.visit_def(def);
            deferred.append(&mut entries.deferred);
            let handed = handed_later(&entries.handed, &kept, &called);
            for (start, order, s) in entries.out {
                let at = (f.rel.clone(), start);
                if found.get(&at).is_none_or(|(s, ..)| size < *s) {
                    found.insert(at, (size, order, s));
                }
            }
            if let Some(s) = stage(f, name, def) {
                found.insert((f.rel.clone(), span.0), (span.1 - span.0, span.0, s));
            }
            let mut routes = Routes { file: f, handed: &handed, holder: None, out: Vec::new() };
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
            later.extend(routes.out.into_iter().map(|r| (name, span, r)));
        }
        // One inside a registration's inline handler runs only when that handler does, later, so
        // setup never meets it (Rule 6.15). File-wide: the handler is deferred in every walk.
        later.retain(|(_, _, (start, ..))| !deferred.iter().any(|&(a, b)| (a..b).contains(start)));
        for (name, span, (start, title, key, actor)) in later {
            let size = span.1 - span.0;
            let at = (f.rel.clone(), start);
            if found.get(&at).is_none_or(|(s, ..)| size < *s) {
                found.insert(at, (size, start, route_suggestion(f, name, start, title, &key, actor)));
            }
        }
    }
    let mut out = first_per_entry(found);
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

/// The suggestions `find` found, in file and start order, each the first the walk collects
/// of those with its entry.
fn first_per_entry(found: BTreeMap<(String, u32), (u32, u32, Suggestion)>) -> Vec<Suggestion> {
    // Two suggestions with one entry are one use case, and the walk collects only the first
    // function a site names: two inline handlers on one line, two registrations under one key
    // (`cron.schedule(DAILY, …)` twice, or one inside the argument of the other that runs first),
    // or one named handler registered twice. A later one would run the first, so it is not
    // offered. A site without an event is collected whatever its actor (`registerJob('daily', …)`
    // and `scheduleJob('daily', …)`); a DOM event's prop and a named handler's own entry are run
    // per actor. First is the walk's order: by file, then where the registration call starts, then
    // where the handler does (two inline handlers in one call), which no two suggestions share.
    let key = |s: &Suggestion| {
        let e = &s.entry;
        let actor = (e.event.is_some() || e.site.is_none()).then(|| e.actor.clone());
        (e.entry.clone(), actor, e.event.clone(), e.site.clone())
    };
    let mut first: BTreeMap<_, (&str, u32, u32)> = BTreeMap::new();
    for ((file, start), (_, order, s)) in &found {
        let at = (file.as_str(), *order, *start);
        first.entry(key(s)).and_modify(|f| *f = (*f).min(at)).or_insert(at);
    }
    let keep: Vec<bool> =
        found.iter().map(|((file, start), (_, order, s))| first.get(&key(s)) == Some(&(file.as_str(), *order, *start))).collect();
    found.into_values().zip(keep).filter_map(|((.., s), k)| k.then_some(s)).collect()
}

/// A route or stage event `Routes` found in `name`, its handler starting at `start`.
fn route_suggestion(f: &workspace::File<'_>, name: &str, start: u32, title: String, key: &str, actor: &str) -> Suggestion {
    Suggestion {
        id: slug(key),
        title,
        entry: Entry { entry: format!("{}#{name}", f.rel), actor: actor.into(), event: None, site: Some(format!("{}:{key}", f.rel)) },
        at: format!("{}:{}", f.rel, line(f.text, start)),
        package: None,
    }
}

/// Tests register routes and stages of their own: `*.test.ts`, `*.spec.ts`, and anything
/// under `test/`, `tests/`, `__tests__/` or `e2e/`.
fn is_test(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.contains(".test.")
        || name.contains(".spec.")
        || rel.split('/').any(|d| matches!(d, "test" | "tests" | "__tests__" | "e2e" | "testing"))
}

/// The innermost indexed function of `f` holding `start`, with its name.
fn innermost_fn<'f, 'a>(f: &'f workspace::File<'a>, start: u32) -> Option<(&'f String, &'f FnDef<'a>)> {
    f.fns.iter().filter(|(_, d)| def_span(d).0 <= start && start < def_span(d).1).min_by_key(|(_, d)| def_span(d).1 - def_span(d).0)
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
    /// The names of functions the registering function makes and only hands to an entry point's
    /// registration (`Entries::handed`, less what it calls): their bodies are not read.
    handed: &'f BTreeSet<String>,
    /// The dotted path of the object literal being visited, when a name holds it (`handlers`, `handlers.jobs`).
    holder: Option<String>,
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

/// Where a function an argument makes starts, behind a type-only wrapper too (`(() => …) as F`), as the walk reads it.
fn argument_fn_start(a: &Argument<'_>) -> Option<u32> {
    a.as_expression().map(Expression::get_inner_expression).and_then(function_start)
}

pub(crate) fn function_start(e: &Expression<'_>) -> Option<u32> {
    match e.without_parentheses() {
        Expression::ArrowFunctionExpression(a) => Some(a.span.start),
        Expression::FunctionExpression(f) => Some(f.span.start),
        _ => None,
    }
}

impl<'a> Routes<'_, 'a> {
    /// A handed function's value: a hook call that keeps it (`useCallback(() => …, [app.get(…)])`) runs its other
    /// arguments here, but not the function.
    fn visit_kept(&mut self, e: &Expression<'a>) {
        if let Expression::CallExpression(c) = e.get_inner_expression() {
            self.visit_expression(&c.callee);
            for a in c.arguments.iter().filter(|a| argument_fn_start(a).is_none()) {
                self.visit_argument(a);
            }
        }
    }
}

impl<'a> Visit<'a> for Routes<'_, 'a> {
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        let none = |_: &str| false;
        if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&it.id, &it.init)
            && self.handed.contains(id.name.as_str())
            && is_fn(&self.file.imports, &none, init)
        {
            self.visit_kept(init);
            return;
        }
        let name = match (&it.id, &it.init) {
            (BindingPattern::BindingIdentifier(id), Some(init))
                if matches!(init.get_inner_expression(), Expression::ObjectExpression(_)) =>
            {
                Some(id.name.to_string())
            }
            _ => None,
        };
        let was = std::mem::replace(&mut self.holder, name);
        walk::walk_variable_declarator(self, it);
        self.holder = was;
    }

    // A function an object holds under a handed path (`handlers.save`) is one too: only what keeps it is read.
    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        let none = |_: &str| false;
        let path = self.holder.as_ref().zip(crate::flow::key_text(&it.key)).map(|(h, k)| format!("{h}.{k}"));
        if path.as_ref().is_some_and(|p| self.handed.contains(p)) && is_fn(&self.file.imports, &none, &it.value) {
            self.visit_kept(&it.value);
            return;
        }
        let object = matches!(it.value.get_inner_expression(), Expression::ObjectExpression(_));
        let was = std::mem::replace(&mut self.holder, path.filter(|_| object));
        walk::walk_object_property(self, it);
        self.holder = was;
    }

    // A plain `=` gives a handed name its function as a declarator does (`later = () => …`): only the target is read.
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        let none = |_: &str| false;
        if let (AssignmentTarget::AssignmentTargetIdentifier(id), AssignmentOperator::Assign) = (&it.left, it.operator)
            && self.handed.contains(id.name.as_str())
            && is_fn(&self.file.imports, &none, &it.right)
        {
            self.visit_assignment_target(&it.left);
            self.visit_kept(&it.right);
            return;
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_statement(&mut self, it: &Statement<'a>) {
        if let Statement::FunctionDeclaration(func) = it
            && func.id.as_ref().is_some_and(|id| self.handed.contains(id.name.as_str()))
        {
            return;
        }
        walk::walk_statement(self, it);
    }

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
/// argument has a `repeat` key, written there or in the object a workspace function returns, on
/// a client made for a queue's name (`provider.createQueue(QueueName.Digest)`, or a local
/// `const reports = new Queue("reports")` of the sink's module). Each is where the add starts
/// and the queue's name.
pub(crate) struct Schedules<'w, 'a> {
    ws: &'w Workspace<'a>,
    file: usize,
    /// The catalog's sinks in its order: the first that fits a call decides, as the walk's lookup does.
    sinks: Vec<ScheduleSink<'w>>,
    /// Locals made for a queue, by name, in the function being read: the queue, and the module
    /// and class of a client made by `new`.
    clients: BTreeMap<String, Client>,
    /// The named functions being read, innermost last: `function later() {}` and
    /// `const later = () => …`, each by its name and span.
    named: Vec<(String, (u32, u32))>,
    /// How many function bodies are being read: a client made at the top level is a store the
    /// walk changes (`Run::store_chain`), not a sink it calls, so only clients a function makes count.
    depth: usize,
    /// The parameters last read, for the function body that follows them, each with its written
    /// type: they hide a client of their name made around it.
    params: Vec<(String, Option<String>)>,
    /// The names the functions being read bind, parameters and locals, innermost last, each with
    /// its written type when it is a parameter or a block's (`jobs: Jobs`): they hide an import of
    /// their name (`main(Queue: Other)`), are values a `module = "*"` sink may be called on, and
    /// type a call entry point's receiver (`registered`).
    bound: Vec<(String, Option<String>)>,
    /// The `const` locals of the functions being read whose options repeat as written there
    /// (`const opts = { repeat }`): `q.add(…, opts)` repeats, as the walk reads the value.
    repeat_locals: BTreeSet<String>,
    /// The local functions of the functions being read that return repeating options
    /// (`function options() { return { repeat } }`): `q.add(…, options())` repeats, as the walk runs
    /// local helpers. Scoped as `repeat_locals` is.
    repeat_fns: BTreeSet<String>,
    /// Whether the declarators being read are a `const` declaration's.
    in_const: bool,
    /// How many functions being read the walk does not run in setup: one a DOM element's attribute
    /// holds, or one handed to a `useCallback` bound to no name. Adds in them are no schedules.
    deferred: usize,
    /// Where each `useCallback` call bound to a name starts: `named` holds its function, which
    /// runs when called by that name.
    named_callbacks: BTreeSet<u32>,
    /// Objects bound to no name (`Setup::loose`).
    loose: BTreeSet<u32>,
    /// The dotted name of the object literal being read, when a name holds it (`Held`).
    holder: Option<String>,
    /// Where the file's indexed functions start (`Setup::indexed`).
    indexed: BTreeSet<u32>,
    pub(crate) out: Vec<(u32, String)>,
    /// Where repeatable adds start whose queue the lookup cannot name: one on a client a function
    /// was handed (`every(q: Queue)`), which the walk names by its callers (Rule 6.18).
    unnamed: Vec<u32>,
}

/// What a call to a sink's function by an import schedules (`Schedules::imported_schedule`).
enum Imported {
    /// The queue its target argument names.
    Queue(String),
    /// A queue the lookup cannot name.
    Unnamed,
}

struct ScheduleSink<'w> {
    module: &'w str,
    /// The class, `Queue` of `Queue.add`, and the method.
    class: &'w str,
    method: &'w str,
    /// The options argument, whose `repeat` makes an add a schedule.
    repeat_arg: Option<usize>,
    /// Whether it names its own actor: the walk keeps a schedule only then (`flow::Run::sink_call`).
    actor: bool,
    /// The argument that names the queue, when the sink names one (`target_arg`); else the
    /// queue is the one its client was made for.
    target_arg: Option<usize>,
}

#[derive(Clone)]
struct Client {
    /// None for a client made by `new` with no name a queue is read from: a sink naming its
    /// queue by an argument may still be called on it.
    queue: Option<String>,
    /// The module and exported name of the class it was made by with `new`; none for a client a
    /// call made (`provider.createQueue(…)`), whose type a lookup cannot know.
    made_by: Option<(String, String)>,
    /// The workspace class it was made by, by file and name: its interfaces may be the sink's
    /// class (`MemoryQueueClient implements QueueClient`), as the walk finds them.
    class: Option<(usize, String)>,
}

impl<'w, 'a> Schedules<'w, 'a> {
    /// Reads a function's body with the parameters last read hiding the clients of their names
    /// around it, which are back afterwards.
    fn in_params_scope(&mut self, read: impl FnOnce(&mut Self)) {
        let around = self.clients.clone();
        let repeat_locals = self.repeat_locals.clone();
        let repeat_fns = self.repeat_fns.clone();
        let was = self.bound.len();
        for p in std::mem::take(&mut self.params) {
            self.clients.remove(&p.0);
            self.repeat_locals.remove(&p.0);
            self.repeat_fns.remove(&p.0);
            self.bound.push(p);
        }
        read(self);
        self.bound.truncate(was);
        self.clients = around;
        self.repeat_locals = repeat_locals;
        self.repeat_fns = repeat_fns;
    }

    /// Reads what a block, loop, `switch` or `catch` holds with the names it binds (`declared`) hiding
    /// the options, helpers and clients of their names around it, which are back afterwards; the
    /// functions `hoisted` declares are read first (`declare_repeat_fns`). Only those names: an
    /// assignment inside holds after it.
    fn scoped(&mut self, declared: Vec<Scoped>, hoisted: &[Statement<'_>], visit: impl FnOnce(&mut Self)) {
        let was = self.bound.len();
        let around: Vec<(String, bool, bool, Option<Client>)> = declared
            .iter()
            .map(|(n, ..)| (n.clone(), self.repeat_locals.contains(n), self.repeat_fns.contains(n), self.clients.get(n).cloned()))
            .collect();
        self.bound.extend(declared.into_iter().map(|(name, ty, _)| (name, ty)));
        for (n, ..) in &around {
            self.reassigned(n);
        }
        if self.depth > 0 {
            self.declare_repeat_fns(hoisted);
        }
        visit(self);
        self.bound.truncate(was);
        for (n, repeats, repeat_fn, client) in around {
            held_if(&mut self.repeat_locals, &n, repeats);
            held_if(&mut self.repeat_fns, &n, repeat_fn);
            match client {
                Some(c) => self.clients.insert(n, c),
                None => self.clients.remove(&n),
            };
        }
    }

    /// A local assigned again names no client and no repeating options (`visit_simple_assignment_target`).
    fn reassigned(&mut self, name: &str) {
        self.clients.remove(name);
        self.repeat_locals.remove(name);
        self.repeat_fns.remove(name);
    }

    /// Notes the functions `stmts` declare that return repeating options (`repeat_fns`): hoisted, so
    /// before anything in them is read. One returning another's call sees only those declared before it,
    /// as the walk's closure does.
    fn declare_repeat_fns(&mut self, stmts: &[Statement<'_>]) {
        for st in stmts {
            if let Statement::FunctionDeclaration(func) = st
                && let Some(id) = &func.id
                && self.local_repeats(&FnDef::Func(func))
            {
                self.repeat_fns.insert(id.name.to_string());
            }
        }
    }

    /// Whether a local function returns repeating options: as written (`returns_repeat`), or by returning a helper's
    /// call (`return defaults()`), a local of that name by `repeat_fns` and else the workspace's (`helper_repeats`).
    fn local_repeats(&self, def: &FnDef<'_>) -> bool {
        returns_repeat(def) || returned_callees(def).iter().any(|n| self.helper_repeats(n, HELPER_DEPTH.saturating_sub(1)))
    }

    /// Whether a call to `name` where the visit is returns repeating options: a parameter or local of the name hides
    /// the file's helper, the walk calling that, a local function returning repeating options too (`repeat_fns`).
    fn helper_repeats(&self, name: &str, depth: usize) -> bool {
        if self.is_bound(name) {
            return self.repeat_fns.contains(name);
        }
        self.ws
            .resolve(self.file, name)
            .and_then(|(file, name)| self.ws.files.at(file).fns.get(&name).map(|def| (file, def)))
            .is_some_and(|(file, def)| repeats_through(self.ws, file, def, depth))
    }

    fn is_bound(&self, name: &str) -> bool {
        self.bound.iter().any(|(b, _)| b == name)
    }

    /// What call `it` hands that the walk does not run in setup, with `named_callbacks` the
    /// `useCallback` calls bound to a name where the visit is (`named_callback`).
    fn later_with(&self, it: &CallExpression<'_>, named_callbacks: &BTreeSet<u32>) -> Option<Later> {
        // `useCallback(() => …)` bound to no name: the walk never calls its function in setup, but its
        // dependencies run while rendering (`useCallback(() => {}, [q.add(…)])`).
        if self.is_use_callback(&it.callee) && !named_callbacks.contains(&it.span.start) {
            return Some(Later::Fns);
        }
        // A React hook's functions run when React calls them, which the walk does not (it makes
        // them only), except `useMemo`'s, which runs while rendering, and those `useCallback`,
        // `memo` and `forwardRef` hand back for the code to call (read above and by `registered`).
        let hook = workspace::react_hook(&self.ws.files.at(self.file).imports, &|n| self.is_bound(n), &it.callee);
        if hook.is_some_and(|h| h != "useMemo" && h != "useCallback" && !WRAPPERS.contains(&h.as_str())) {
            return Some(Later::Fns);
        }
        // A sink takes the functions it is handed and runs none (`flow::Run::catalog_sink`).
        if self.is_sink_call(it) || self.is_handler_call(it) {
            return Some(Later::Fns);
        }
        self.registered(it).map(Later::Arg)
    }

    /// The client a sink call's receiver is: a local naming one, one an expression makes, or a
    /// name bound with a written type (`q: Queue`), as the walk looks up its type's sink first
    /// (`flow::Run::sink`): the innermost binding decides, and an untyped one names no client.
    fn client_of(&self, receiver: &Expression<'_>) -> Option<Client> {
        match receiver.without_parentheses() {
            Expression::Identifier(id) => self.clients.get(id.name.as_str()).cloned().or_else(|| {
                let ty = self.bound.iter().rev().find(|(b, _)| b == id.name.as_str())?.1.as_deref()?;
                let made_by = self.class_named(ty);
                let class = self.ws.resolve_class(self.file, ty);
                (made_by.is_some() || class.is_some()).then_some(Client { queue: None, made_by, class })
            }),
            o => self.made_for(o),
        }
    }

    /// Whether the walk reads `it` as a sink call: a method some sink names, on a client it fits,
    /// or on a value the function was handed or binds when a `module = "*"` sink names the method
    /// (also a client no sink fits, as the walk falls back to that one), or a sink named by an import (`imported_sink`).
    fn is_sink_call(&self, it: &CallExpression<'_>) -> bool {
        if self.imported_sink(&it.callee) {
            return true;
        }
        let Expression::StaticMemberExpression(m) = &it.callee else {
            return false;
        };
        let method = m.property.name.as_str();
        let of_method = || self.sinks.iter().filter(|s| names(s.method, method));
        if let Some(c) = self.client_of(&m.object)
            && of_method().any(|s| self.client_fits(&c, s))
        {
            return true;
        }
        let mut root = &m.object;
        while let Expression::StaticMemberExpression(inner) = root {
            root = &inner.object;
        }
        matches!(root.without_parentheses(), Expression::Identifier(id) if self.is_bound(id.name.as_str()))
            && of_method().any(|s| s.module == "*" && s.class.is_empty())
    }

    /// Whether a catalog `[[handler]]` entry takes the call's functions (`app.post(url, handler)`, `app: FastifyInstance`):
    /// the framework calls them later, and the walk, naming the receiver by its type, only learns their parameters' types
    /// (`Run::typed_call`). A receiver by a written type or `new`; one a call made (`fastify()`) has no type here.
    fn is_handler_call(&self, it: &CallExpression<'_>) -> bool {
        let Expression::StaticMemberExpression(m) = &it.callee else {
            return false;
        };
        let Some((module, class)) = self.client_of(&m.object).and_then(|c| c.made_by) else {
            return false;
        };
        self.ws.catalog.handler(&module, &format!("{class}.{}", m.property.name)).is_some_and(|h| h.option.is_none())
    }

    /// Whether `callee` is a sink the catalog names by an outside import, called directly or on its module object
    /// (`writeFile(…)`, `fs.writeFile(…)`), as the walk's `boundary_name` reads it; a binding of the name hides the import.
    fn imported_sink(&self, callee: &Expression<'_>) -> bool {
        let file = self.ws.files.at(self.file);
        let Some(CatalogName { module: Some(module), names, root }) =
            catalog_name(self.ws, file, None, |n| self.is_bound(n), |_| None, callee)
        else {
            return false;
        };
        // A workspace module's member is the code's own, not a package's (`boundary_name`); its function called directly is named.
        let direct = matches!(callee.without_parentheses(), Expression::Identifier(_));
        let outside = file.imports.get(&root).is_some_and(|imp| imp.file.is_none() || direct);
        outside && self.ws.catalog.sink(&module, &names.join(".")).is_some()
    }

    /// `const save = useCallback(() => …)`: the function runs when `save()` is called, as the
    /// walk's hook returns it (`hook_name`). The call's start and the function.
    fn named_callback<'x, 'b>(&self, init: &'x Expression<'b>) -> Option<(u32, &'x Expression<'b>)> {
        let Expression::CallExpression(c) = init.without_parentheses() else {
            return None;
        };
        if !self.is_use_callback(&c.callee) {
            return None;
        }
        let f = c.arguments.first()?.as_expression()?.without_parentheses();
        function_start(f).map(|_| (c.span.start, f))
    }

    /// The argument of a call an entry point names that it registers: the first of its handler
    /// arguments that is a function made in the call. The call is named as the walk names it
    /// (`Run::entry_point_handler`), and as upkeep does: `this.jobs` by the field's written type in
    /// the class around, a bound root by the innermost binding's type (an untyped one hides an outer).
    fn registered(&self, it: &CallExpression<'_>) -> Option<usize> {
        let file = self.ws.files.at(self.file);
        let class = innermost_fn(file, it.span.start).and_then(|(name, _)| name.rsplit_once('.')).map(|(c, _)| c);
        let type_of = |root: &str| self.bound.iter().rev().find(|(b, _)| b == root).and_then(|(_, t)| t.clone());
        let (point, _) = entry_point_of(self.ws, file, class, |n| self.is_bound(n), type_of, &it.callee)?;
        let EntryPoint::Call { handler, .. } = point else {
            return None;
        };
        handler.indexes().iter().copied().find(|&i| handler_arg(&it.arguments, i).and_then(function_start).is_some())
    }

    /// Whether `callee` is React's `useCallback`, as the walk reads it (`is_use_callback`).
    fn is_use_callback(&self, callee: &Expression<'_>) -> bool {
        is_use_callback(&self.ws.files.at(self.file).imports, &|n| self.is_bound(n), callee)
    }

    pub(crate) fn of(ws: &'w Workspace<'a>, file: usize, program: &Program<'_>) -> Vec<(u32, String)> {
        Self::read(ws, file, program).0
    }

    /// `of`, and where the repeatable adds start whose queue the lookup cannot name (`unnamed`).
    pub(crate) fn read(ws: &'w Workspace<'a>, file: usize, program: &Program<'_>) -> (Vec<(u32, String)>, Vec<u32>) {
        let sinks: Vec<ScheduleSink<'w>> = ws
            .catalog
            .sink
            .iter()
            .map(|s| {
                let (class, method) = s.function.rsplit_once('.').unwrap_or(("", s.function.as_str()));
                ScheduleSink {
                    module: &s.module,
                    class,
                    method,
                    repeat_arg: s.repeat_arg,
                    actor: s.actor.is_some(),
                    target_arg: s.target_arg,
                }
            })
            .collect();
        if !sinks.iter().any(|s| s.actor && s.repeat_arg.is_some()) {
            return (Vec::new(), Vec::new());
        }
        let mut v = Self {
            ws,
            file,
            sinks,
            clients: BTreeMap::new(),
            named: Vec::new(),
            depth: 0,
            params: Vec::new(),
            bound: Vec::new(),
            repeat_locals: BTreeSet::new(),
            repeat_fns: BTreeSet::new(),
            in_const: false,
            deferred: 0,
            named_callbacks: BTreeSet::new(),
            loose: BTreeSet::new(),
            holder: None,
            indexed: ws.files.at(file).fns.values().map(|d| def_span(d).0).collect(),
            out: Vec::new(),
            unnamed: Vec::new(),
        };
        v.visit_program(program);
        (v.out, v.unnamed)
    }

    /// The client `e` makes: for its first argument, a name or an enum member. A type-only wrapper is what it wraps
    /// (`new Queue("mail") as Queue`), as the walk reads it.
    fn made_for(&self, e: &Expression<'_>) -> Option<Client> {
        let (args, made_by, class) = match e.get_inner_expression() {
            Expression::AwaitExpression(a) => return self.made_for(&a.argument),
            // `new X(…)` of a class the file neither imports nor declares is no queue client; a
            // workspace class the file declares or imports is one by its interfaces.
            Expression::NewExpression(n) => {
                let class = match n.callee.without_parentheses() {
                    Expression::Identifier(id) if !self.is_bound(id.name.as_str()) => self.ws.resolve_class(self.file, id.name.as_str()),
                    _ => None,
                };
                // The walk types a `new` value by its class only for an outside one (`Run::outside_class`).
                let made_by = if class.is_none() { self.class_of(&n.callee) } else { None };
                if made_by.is_none() && class.is_none() {
                    return None;
                }
                (&n.arguments, made_by, class)
            }
            Expression::CallExpression(c) => (&c.arguments, None, None),
            _ => return None,
        };
        let queue = args.first().and_then(|a| a.as_expression()).and_then(|e| self.queue_of(e));
        // A client a call made is known only by the name it was made for.
        if queue.is_none() && made_by.is_none() && class.is_none() {
            return None;
        }
        Some(Client { queue, made_by, class })
    }

    /// The queue an argument names: a string whole, or an enum member read as its value, as the walk
    /// names them (`flow::kebab_name`, `flow::queue_name`).
    fn queue_of(&self, e: &Expression<'_>) -> Option<String> {
        let text = self.ws.files.at(self.file).text;
        match e.without_parentheses() {
            Expression::StringLiteral(sl) => sl.value.as_str().filter(|v| !v.is_empty()).map(crate::flow::kebab_name),
            Expression::StaticMemberExpression(m) if matches!(m.object, Expression::Identifier(_)) => {
                text.get(m.span.start as usize..m.span.end as usize).map(|p| crate::flow::queue_name(self.ws, p))
            }
            _ => None,
        }
    }

    /// The module and exported name of an imported class: `Queue` from `bullmq`, or `bull.Queue`.
    /// A parameter or local of the import's name hides it.
    fn class_of(&self, callee: &Expression<'_>) -> Option<(String, String)> {
        let imports = &self.ws.files.at(self.file).imports;
        match callee.without_parentheses() {
            Expression::Identifier(id) if self.is_bound(id.name.as_str()) => None,
            Expression::Identifier(id) => self.class_named(id.name.as_str()),
            Expression::StaticMemberExpression(m) => match &m.object {
                Expression::Identifier(o) if self.is_bound(o.name.as_str()) => None,
                Expression::Identifier(o) => imports
                    .get(o.name.as_str())
                    .filter(|i| i.name == "*" || i.name == "default")
                    .map(|i| (i.module.clone(), m.property.name.to_string())),
                _ => None,
            },
            _ => None,
        }
    }

    /// The module and exported name of an imported class or type the file names `name`: a whole
    /// module's import by its local name, as the walk names it (`Run::outside_class`).
    fn class_named(&self, name: &str) -> Option<(String, String)> {
        self.ws.files.at(self.file).imports.get(name).map(|i| {
            let class = if i.name == "default" || i.name == "*" { name.to_owned() } else { i.name.clone() };
            (i.module.clone(), class)
        })
    }

    /// Whether a client may be the receiver of `s`: made by the sink's class of its module, or by
    /// a workspace class that implements it, or by a call, whose type a lookup cannot know.
    fn client_fits(&self, c: &Client, s: &ScheduleSink<'_>) -> bool {
        if c.made_by.is_none() && c.class.is_none() {
            return true;
        }
        c.made_by.as_ref().is_some_and(|(module, class)| crate::catalog::module_is(s.module, module) && names(s.class, class))
            || c.class.as_ref().is_some_and(|(cf, cls)| {
                self.ws.implemented(*cf, cls).iter().any(|(m, t)| names(s.class, t) && crate::catalog::module_is(s.module, m))
            })
    }

    /// Whether an add at `start` runs when the indexed function holding it runs: each named
    /// function between them is called by name in it, under a name it gives a value once (`called_in`: the walk
    /// calls the replacement of `let run = …; run = …`). An inline callback runs where it is handed (Rule 1.17).
    fn runs(&self, start: u32) -> bool {
        let f = self.ws.files.at(self.file);
        let Some((_, def)) = innermost_fn(f, start) else {
            return true;
        };
        let (a, b) = def_span(def);
        let inner: Vec<&str> =
            self.named.iter().filter(|(_, span)| a <= span.0 && span.1 <= b && *span != (a, b)).map(|(n, _)| n.as_str()).collect();
        if inner.is_empty() {
            return true;
        }
        let mut callees = Callees {
            rules: self,
            calls: BTreeMap::new(),
            named: Vec::new(),
            deferred: 0,
            named_callbacks: BTreeSet::new(),
            loose: BTreeSet::new(),
            holder: None,
        };
        match def {
            FnDef::Func(func) => {
                if let Some(body) = &func.body {
                    callees.visit_function_body(body);
                }
            }
            FnDef::Arrow(arrow) => callees.visit_arrow_function_expression(arrow),
        }
        let twice = given_twice(def);
        let before = called_only_before(def);
        let kept = Scopes::with_locals(self.ws, self.file, def, bound_in(def, def_params(def))).kept;
        let reached = callees.reached(&kept, |n| twice.contains(n) || before.contains(n));
        // A path runs the definition its root holds (`jobs.run` after `jobs = …` twice is unknown).
        inner.iter().all(|n| reached.contains(*n) && !twice.contains(path_root(n)) && !before.contains(*n))
    }

    /// Reads with `named`, when there is one, as the innermost named function.
    fn within(&mut self, named: Option<(String, (u32, u32))>, read: impl FnOnce(&mut Self)) {
        let pushed = named.is_some();
        self.named.extend(named);
        read(self);
        if pushed {
            self.named.pop();
        }
    }

    /// `context.dispatch("digest", job, { repeat })` on a value the function was handed or
    /// binds, `receiver`: a sink the catalog names by its method alone names its queue by an
    /// argument, as the walk finds it when no sink fits a client (`flow::Run::sink`, Rule 6.14).
    fn on_handed(&self, receiver: &Expression<'_>, it: &CallExpression<'_>, method: &str) -> Option<String> {
        let mut root = receiver;
        while let Expression::StaticMemberExpression(inner) = root {
            root = &inner.object;
        }
        let Expression::Identifier(id) = root.without_parentheses() else {
            return None;
        };
        if !self.is_bound(id.name.as_str()) {
            return None;
        }
        let s = self.sinks.iter().find(|s| s.module == "*" && s.class.is_empty() && names(s.method, method))?;
        s.target_arg.and_then(|_| self.scheduled(s, it, None))
    }

    /// The queue a call scheduled by sink `s` adds to, when its options repeat and the sink has an
    /// actor: the one the sink names by an argument, else `made_for`, the client's.
    fn scheduled(&self, s: &ScheduleSink<'_>, it: &CallExpression<'_>, made_for: Option<&String>) -> Option<String> {
        let arg = |i: usize| it.arguments.get(i).and_then(|a| a.as_expression());
        if !s.actor || !s.repeat_arg.and_then(arg).is_some_and(|e| self.repeats(e)) {
            return None;
        }
        s.target_arg.map_or_else(|| made_for.cloned(), |t| arg(t).and_then(|e| self.queue_of(e)))
    }

    /// What `it` schedules when it calls a function a sink names (no class) by an import, directly or on its module object
    /// (`add(…)` of `@acme/jobs`, `jobs.add(…)` through `import * as jobs`), with repeating options: the queue its target
    /// argument names, as the walk finds it (`flow::Run::sink_call`), else one unnamed, as it has no client.
    fn imported_schedule(&self, it: &CallExpression<'_>) -> Option<Imported> {
        let file = self.ws.files.at(self.file);
        let hidden = |n: &str| self.is_bound(n) || self.params.iter().any(|(p, _)| p == n);
        let CatalogName { module: Some(module), names: called, .. } = catalog_name(self.ws, file, None, hidden, |_| None, &it.callee)?
        else {
            return None;
        };
        let arg = |i: usize| it.arguments.get(i).and_then(|a| a.as_expression());
        // The first sink of the name decides, as the walk takes it (`Catalog::sink`): one that does not repeat is no schedule.
        let s = self.ws.catalog.sink(&module, &called.join("."))?;
        if s.actor.is_none() || !s.repeat_arg.and_then(arg).is_some_and(|e| self.repeats(e)) {
            return None;
        }
        Some(s.target_arg.and_then(|t| arg(t).and_then(|e| self.queue_of(e))).map_or(Imported::Unnamed, Imported::Queue))
    }

    /// Whether `it` is an add some sink of `method` with an actor would schedule, its options repeating,
    /// whatever its client: what `unnamed` holds when the queue is not known.
    fn repeatable(&self, it: &CallExpression<'_>, method: &str) -> bool {
        let arg = |i: usize| it.arguments.get(i).and_then(|a| a.as_expression());
        self.sinks.iter().any(|s| names(s.method, method) && s.actor && s.repeat_arg.and_then(arg).is_some_and(|e| self.repeats(e)))
    }

    /// Whether options repeat: `{ repeat: … }`, a `const` local holding one (`repeat_locals`), or
    /// a call to a workspace function whose returned object has a `repeat` key of its own, awaited or not.
    /// An object spreading such options repeats too (`{ ...opts }`), as the walk flattens the spread. A type-only
    /// wrapper (`as const`, `satisfies`, `!`) is read through, as the walk evaluates it.
    fn repeats(&self, options: &Expression<'_>) -> bool {
        match options.get_inner_expression() {
            Expression::ObjectExpression(o) => {
                has_repeat(o)
                    || o.properties.iter().any(|p| matches!(p, ObjectPropertyKind::SpreadProperty(s) if self.repeats(&s.argument)))
            }
            Expression::Identifier(id) => self.repeat_locals.contains(id.name.as_str()),
            // `await options()`, as the walk reads it: what is awaited.
            Expression::AwaitExpression(a) => self.repeats(&a.argument),
            Expression::CallExpression(call) => {
                let Expression::Identifier(id) = call.callee.without_parentheses() else {
                    return false;
                };
                self.helper_repeats(id.name.as_str(), HELPER_DEPTH)
            }
            _ => false,
        }
    }
}

/// How many helpers deep a helper's returned call is followed (`return defaults()`): a cycle stops there.
const HELPER_DEPTH: usize = 4;

/// Whether workspace function `def` of `file` returns repeating options (`returns_repeat`), or returns a call to a
/// workspace function that does, `depth` helpers deep, as the walk calls through them.
fn repeats_through(ws: &Workspace<'_>, file: usize, def: &FnDef<'_>, depth: usize) -> bool {
    returns_repeat(def)
        || depth > 0
            && returned_callees(def).iter().any(|n| {
                ws.resolve(file, n)
                    .and_then(|(f, name)| ws.files.at(f).fns.get(&name).map(|d| (f, d)))
                    .is_some_and(|(f, d)| repeats_through(ws, f, d, depth - 1))
            })
}

/// The names a function's returns call (`return defaults()`, awaited too), not those of the functions it makes, nor
/// a parameter, local or name it assigns, which holds what the walk calls (`function options(defaults) { return defaults() }`).
fn returned_callees(def: &FnDef<'_>) -> Vec<String> {
    fn callee(e: &Expression<'_>) -> Option<String> {
        let e = match e.get_inner_expression() {
            Expression::AwaitExpression(a) => a.argument.get_inner_expression(),
            e => e,
        };
        match e {
            Expression::CallExpression(c) => match c.callee.get_inner_expression() {
                Expression::Identifier(id) => Some(id.name.to_string()),
                _ => None,
            },
            _ => None,
        }
    }
    struct Returns {
        calls: Vec<String>,
        bound: BTreeSet<String>,
        entered: bool,
        /// Whether a statement before ended the function (`ends`): a return after it is never reached.
        ended: bool,
    }
    impl<'a> Visit<'a> for Returns {
        fn visit_return_statement(&mut self, it: &ReturnStatement<'a>) {
            if !self.ended {
                self.calls.extend(it.argument.as_ref().and_then(callee));
            }
        }
        // Every statement is read for the names it binds, but returns only until one ends the list.
        fn visit_statements(&mut self, it: &oxc_allocator::Vec<'a, Statement<'a>>) {
            let was = self.ended;
            for st in it {
                self.visit_statement(st);
                self.ended |= ends(st);
            }
            self.ended = was;
        }
        fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
            self.bound.extend(it.id.get_binding_identifiers().into_iter().map(|id| id.name.to_string()));
            walk::walk_variable_declarator(self, it);
        }
        fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
            if !self.entered {
                self.entered = true;
                walk::walk_function_body(self, it);
            }
        }
        fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
            visit_live_branch(self, it);
        }
        // A function or class it declares binds its name here (a function's body is its own, and `entered` skips it).
        fn visit_statement(&mut self, it: &Statement<'a>) {
            match it {
                Statement::FunctionDeclaration(f) => self.bound.extend(f.id.as_ref().map(|id| id.name.to_string())),
                Statement::ClassDeclaration(c) => self.bound.extend(c.id.as_ref().map(|id| id.name.to_string())),
                _ => {}
            }
            walk::walk_statement(self, it);
        }
        fn visit_catch_parameter(&mut self, it: &CatchParameter<'a>) {
            self.bound.extend(it.pattern.get_binding_identifiers().into_iter().map(|id| id.name.to_string()));
        }
        // A name it gives another value (`defaults = …`, `({ defaults } = …)`) holds that, which the walk calls.
        fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
            rebind(&mut self.bound, it);
            walk::walk_simple_assignment_target(self, it);
        }
        fn visit_assignment_target_property_identifier(&mut self, it: &AssignmentTargetPropertyIdentifier<'a>) {
            self.bound.insert(it.binding.name.to_string());
            walk::walk_assignment_target_property_identifier(self, it);
        }
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    }
    let params = match def {
        FnDef::Func(func) => &func.params,
        FnDef::Arrow(a) => &a.params,
    };
    let mut c = Returns { calls: Vec::new(), bound: params_of(params).into_iter().collect(), entered: false, ended: false };
    match def {
        FnDef::Func(func) => func.body.iter().for_each(|b| c.visit_function_body(b)),
        FnDef::Arrow(a) => match &a.body {
            ArrowFunctionBody::FunctionBody(b) => c.visit_function_body(b),
            other => c.calls.extend(other.as_expression().and_then(callee)),
        },
    }
    let Returns { calls, bound, .. } = c;
    calls.into_iter().filter(|n| !bound.contains(n)).collect()
}

/// Whether a sink's class or method names `name`, `*` any, as the catalog matches them (`Catalog::sink`).
fn names(pattern: &str, name: &str) -> bool {
    pattern == "*" || pattern == name
}

/// Whether an object has a `repeat` key of its own.
fn has_repeat(o: &ObjectExpression<'_>) -> bool {
    o.properties
        .iter()
        .any(|p| matches!(p, ObjectPropertyKind::ObjectProperty(p) if crate::flow::key_text(&p.key).as_deref() == Some("repeat")))
}

/// Whether an object literal has a `repeat` key, of its own or spread from a nested literal (`{ ...{ repeat } }`),
/// as the walk flattens it; the names it spreads go to `spread` (`{ ...base }`), for the caller to resolve.
fn literal_repeats(o: &ObjectExpression<'_>, spread: &mut Vec<String>) -> bool {
    let mut found = has_repeat(o);
    for p in &o.properties {
        if let ObjectPropertyKind::SpreadProperty(s) = p {
            match s.argument.get_inner_expression() {
                Expression::ObjectExpression(inner) => found |= literal_repeats(inner, spread),
                Expression::Identifier(id) => spread.push(id.name.to_string()),
                _ => {}
            }
        }
    }
    found
}

/// Reads an `if` as the walk runs it (`flow::Run::decide`): a test decided by literals alone (`if (false)`, `!true`,
/// `1 === 2`, `&&` and `||` of them) reads only the branch it keeps; any other reads both.
fn visit_live_branch<'a, V: Visit<'a>>(v: &mut V, it: &IfStatement<'a>) {
    match literal_test(&it.test) {
        Some(true) => v.visit_statement(&it.consequent),
        Some(false) => {
            if let Some(alternate) = &it.alternate {
                v.visit_statement(alternate);
            }
        }
        None => walk::walk_if_statement(v, it),
    }
}

/// Whether running `st` always leaves the function, as the walk decides it: a `return` or `throw` outside any branch
/// whose test literals do not decide (`frame.done`), so `if (x) return a; else return b;` does not.
fn ends(st: &Statement<'_>) -> bool {
    match st {
        Statement::ReturnStatement(_) | Statement::ThrowStatement(_) => true,
        Statement::BlockStatement(b) => b.body.iter().any(ends),
        Statement::IfStatement(i) => match literal_test(&i.test) {
            Some(true) => ends(&i.consequent),
            Some(false) => i.alternate.as_ref().is_some_and(ends),
            None => false,
        },
        _ => false,
    }
}

/// Visits a statement list as the walk runs it: up to the first statement that always ends the function (`ends`), that
/// one included, then only the functions declared after it, which are hoisted (`install(); return; function install() {}`).
fn visit_live_statements<'a, V: Visit<'a>>(v: &mut V, it: &oxc_allocator::Vec<'a, Statement<'a>>) {
    let mut ended = false;
    for st in it {
        if !ended || matches!(st, Statement::FunctionDeclaration(_)) {
            v.visit_statement(st);
        }
        ended |= ends(st);
    }
}

/// A test's value when literals alone decide it, as the walk's `decide` does without its locals.
fn literal_test(e: &Expression<'_>) -> Option<bool> {
    fn constant(e: &Expression<'_>) -> Option<String> {
        match e.without_parentheses() {
            Expression::StringLiteral(s) => s.value.as_str().map(str::to_owned),
            Expression::NumericLiteral(n) => Some(n.value.to_string()),
            Expression::BooleanLiteral(b) => Some(b.value.to_string()),
            Expression::NullLiteral(_) => Some("null".into()),
            _ => None,
        }
    }
    match e.without_parentheses() {
        Expression::BooleanLiteral(b) => Some(b.value),
        Expression::UnaryExpression(u) if u.operator == UnaryOperator::LogicalNot => literal_test(&u.argument).map(|b| !b),
        Expression::BinaryExpression(b) => {
            let eq = match b.operator {
                BinaryOperator::StrictEquality | BinaryOperator::Equality => true,
                BinaryOperator::StrictInequality | BinaryOperator::Inequality => false,
                _ => return None,
            };
            Some((constant(&b.left)? == constant(&b.right)?) == eq)
        }
        Expression::LogicalExpression(l) => {
            let (a, b) = (literal_test(&l.left), literal_test(&l.right));
            match l.operator {
                LogicalOperator::Or => match (a, b) {
                    (Some(true), _) | (_, Some(true)) => Some(true),
                    (Some(false), Some(false)) => Some(false),
                    _ => None,
                },
                LogicalOperator::And => match (a, b) {
                    (Some(false), _) | (_, Some(false)) => Some(false),
                    (Some(true), Some(true)) => Some(true),
                    _ => None,
                },
                LogicalOperator::Coalesce => None,
            }
        }
        _ => None,
    }
}

/// Whether a function returns an object with a `repeat` key, of its own or spread (`literal_repeats`).
fn returns_repeat(def: &FnDef<'_>) -> bool {
    match def {
        FnDef::Func(func) => func.body.as_ref().is_some_and(|b| body_returns_repeat(b)),
        FnDef::Arrow(a) => match &a.body {
            ArrowFunctionBody::FunctionBody(b) => body_returns_repeat(b),
            other => {
                matches!(other.as_expression().map(Expression::get_inner_expression), Some(Expression::ObjectExpression(o)) if literal_repeats(o, &mut Vec::new()))
            }
        },
    }
}

/// Whether a function body returns an object with a `repeat` key, whole or through a `const` of the body's own
/// statements that holds one and no other binding shadows, returned or spread into what is returned (`const opts =
/// { repeat }; return opts`, `return { ...opts, jobId }`); functions made in it return their own.
fn body_returns_repeat(body: &FunctionBody<'_>) -> bool {
    struct Returns {
        found: bool,
        entered: bool,
        /// Whether a statement before ended the function (`ends`): a return after it is never reached.
        ended: bool,
        bindings: BTreeMap<String, usize>,
        returned: Vec<String>,
    }
    impl<'a> Visit<'a> for Returns {
        fn visit_return_statement(&mut self, it: &ReturnStatement<'a>) {
            if self.ended {
                return;
            }
            match it.argument.as_ref().map(Expression::get_inner_expression) {
                Some(Expression::ObjectExpression(o)) => self.found |= literal_repeats(o, &mut self.returned),
                Some(Expression::Identifier(id)) => self.returned.push(id.name.to_string()),
                _ => {}
            }
        }
        fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
            *self.bindings.entry(it.name.to_string()).or_default() += 1;
        }
        // Only the body asked about: a function made in it returns its own.
        fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
            if !self.entered {
                self.entered = true;
                walk::walk_function_body(self, it);
            }
        }
        fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
            visit_live_branch(self, it);
        }
        // Every statement is read for the names it binds, but returns only until one ends the list.
        fn visit_statements(&mut self, it: &oxc_allocator::Vec<'a, Statement<'a>>) {
            let was = self.ended;
            for st in it {
                self.visit_statement(st);
                self.ended |= ends(st);
            }
            self.ended = was;
        }
    }
    let held: BTreeSet<&str> = body
        .statements
        .iter()
        .filter_map(|st| match st {
            Statement::VariableDeclaration(d) if d.kind == VariableDeclarationKind::Const => Some(&d.declarations),
            _ => None,
        })
        .flatten()
        .filter_map(|d| match (&d.id, d.init.as_ref().map(Expression::get_inner_expression)) {
            (BindingPattern::BindingIdentifier(id), Some(Expression::ObjectExpression(o))) if has_repeat(o) => Some(id.name.as_str()),
            _ => None,
        })
        .collect();
    let mut r = Returns { found: false, entered: false, ended: false, bindings: BTreeMap::new(), returned: Vec::new() };
    r.visit_function_body(body);
    r.found || r.returned.iter().any(|n| held.contains(n.as_str()) && r.bindings.get(n) == Some(&1))
}

/// The names a function calls by name, `later()`, by the named function made in it that makes
/// each call (none for its own body; an inline callback's calls are its holder's, Rule 1.17).
/// Calls in what the walk does not run in setup are not made (`Setup`, by `rules`).
struct Callees<'s, 'w, 'a> {
    rules: &'s Schedules<'w, 'a>,
    calls: BTreeMap<Option<String>, BTreeSet<String>>,
    /// The named functions being read, innermost last: `const save = useCallback(fn)` too.
    named: Vec<String>,
    /// How many functions being read the walk does not run in setup.
    deferred: usize,
    /// Where each `useCallback` call bound to a name starts.
    named_callbacks: BTreeSet<u32>,
    /// Objects bound to no name (`Setup::loose`).
    loose: BTreeSet<u32>,
    /// The dotted name of the object literal being read, when a name holds it (`Held`).
    holder: Option<String>,
}

impl Callees<'_, '_, '_> {
    /// The names called when the function runs: its own calls, and those of each named function
    /// they reach. A name a kept hook holds runs what it keeps (`stable = useCallback(install, []); stable()` runs
    /// `install`, `kept_chain`), as `through_kept` reads it, unless `stops` the name: then which one is not read.
    fn reached(&self, kept: &BTreeMap<String, String>, stops: impl Fn(&str) -> bool) -> BTreeSet<String> {
        let mut reached = BTreeSet::new();
        let mut next: Vec<&String> = self.calls.get(&None).into_iter().flatten().collect();
        while let Some(n) = next.pop() {
            if reached.insert(n.clone()) {
                next.extend(self.calls.get(&Some(n.clone())).into_iter().flatten());
                if !stops(n) {
                    next.extend(kept_chain(kept, n).into_iter().skip(1).take_while(|k| !stops(k)));
                }
            }
        }
        reached
    }

    fn within(&mut self, named: Option<String>, read: impl FnOnce(&mut Self)) {
        let pushed = named.is_some();
        self.named.extend(named);
        read(self);
        if pushed {
            self.named.pop();
        }
    }
}

impl<'a> Visit<'a> for Callees<'_, '_, '_> {
    // What the setup only makes (returns, an arrow's body, a loose object's property) makes no call in it.
    fn visit_return_statement(&mut self, it: &ReturnStatement<'a>) {
        self.made_there(it.argument.as_ref(), |v| walk::walk_return_statement(v, it));
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.made_there(it.get_expression(), |v| walk::walk_arrow_function_expression(v, it));
    }

    fn visit_object_expression(&mut self, it: &ObjectExpression<'a>) {
        self.visit_setup_object(it);
    }

    fn visit_array_expression(&mut self, it: &ArrayExpression<'a>) {
        self.visit_setup_array(it);
    }

    fn visit_conditional_expression(&mut self, it: &ConditionalExpression<'a>) {
        self.visit_setup_choice(it);
    }

    fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
        visit_live_branch(self, it);
    }

    // Nor what follows a statement that always ends the function (`return; q.add(…)`).
    fn visit_statements(&mut self, it: &oxc_allocator::Vec<'a, Statement<'a>>) {
        visit_live_statements(self, it);
    }

    // A function `void` only evaluates is only made (`void (() => q.add(…))`).
    fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
        if self.only_made(&it.argument) {
            self.deferring(|v| walk::walk_unary_expression(v, it));
        } else {
            walk::walk_unary_expression(self, it);
        }
    }

    fn visit_logical_expression(&mut self, it: &LogicalExpression<'a>) {
        self.visit_setup_operand(&it.left);
        self.visit_setup_operand(&it.right);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if self.deferred == 0
            && let Some(callee) = dotted(&it.callee)
        {
            self.calls.entry(self.named.last().cloned()).or_default().insert(callee);
        }
        self.visit_setup_call(it);
    }

    fn visit_jsx_opening_element(&mut self, it: &JSXOpeningElement<'a>) {
        self.visit_setup_jsx(it);
    }

    // A class made in the function is not indexed: the walk never runs its methods.
    fn visit_class_body(&mut self, it: &ClassBody<'a>) {
        self.deferring(|v| walk::walk_class_body(v, it));
    }

    // Nor parameter or destructuring defaults, which it never evaluates (`function main(x = install())`,
    // `const { a = install() } = o`).
    fn visit_formal_parameters(&mut self, _: &FormalParameters<'a>) {}

    fn visit_assignment_pattern(&mut self, it: &AssignmentPattern<'a>) {
        self.visit_binding_pattern(&it.left);
    }

    fn visit_statement(&mut self, it: &Statement<'a>) {
        let named = match it {
            Statement::FunctionDeclaration(func) => func.id.as_ref().map(|id| id.name.to_string()),
            _ => None,
        };
        self.within(named, |v| walk::walk_statement(v, it));
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        let named = match (&it.id, it.init.as_ref().map(Expression::get_inner_expression)) {
            (BindingPattern::BindingIdentifier(id), Some(Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_))) => {
                Some(id.name.to_string())
            }
            (BindingPattern::BindingIdentifier(id), Some(init)) => self.rules.named_callback(init).map(|(call, _)| {
                self.named_callbacks.insert(call);
                id.name.to_string()
            }),
            _ => None,
        };
        let was = std::mem::replace(&mut self.holder, Held::declared(it));
        self.within(named, |v| walk::walk_variable_declarator(v, it));
        self.holder = was;
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        let held = Held::of(self.holder.as_deref(), it);
        let was = std::mem::replace(&mut self.holder, held.holder);
        self.within(held.name, |v| walk::walk_object_property(v, it));
        self.holder = was;
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        match self.assigned_fn(it) {
            Assigned::NoFn => walk::walk_assignment_expression(self, it),
            Assigned::Never => self.deferring(|v| walk::walk_assignment_expression(v, it)),
            Assigned::Named(name, _) => self.within(Some(name), |v| walk::walk_assignment_expression(v, it)),
        }
    }
}

impl Setup<'_> for Callees<'_, '_, '_> {
    fn later(&self, it: &CallExpression<'_>) -> Option<Later> {
        self.rules.later_with(it, &self.named_callbacks)
    }

    fn deferred(&mut self) -> &mut usize {
        &mut self.deferred
    }

    fn indexed(&self) -> &BTreeSet<u32> {
        &self.rules.indexed
    }

    fn loose(&mut self) -> &mut BTreeSet<u32> {
        &mut self.loose
    }
}

impl<'a> Visit<'a> for Schedules<'_, 'a> {
    // A class made in a function is not indexed: the walk never runs its methods. A top-level
    // class's methods are entries of their own.
    fn visit_class_body(&mut self, it: &ClassBody<'a>) {
        if self.depth > 0 {
            self.deferring(|v| walk::walk_class_body(v, it));
        } else {
            walk::walk_class_body(self, it);
        }
    }

    // An add in what the setup only makes (returns, an arrow's body, a loose object's property) is no schedule.
    fn visit_return_statement(&mut self, it: &ReturnStatement<'a>) {
        self.made_there(it.argument.as_ref(), |v| walk::walk_return_statement(v, it));
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.made_there(it.get_expression(), |v| walk::walk_arrow_function_expression(v, it));
    }

    fn visit_object_expression(&mut self, it: &ObjectExpression<'a>) {
        self.visit_setup_object(it);
    }

    fn visit_array_expression(&mut self, it: &ArrayExpression<'a>) {
        self.visit_setup_array(it);
    }

    fn visit_conditional_expression(&mut self, it: &ConditionalExpression<'a>) {
        self.visit_setup_choice(it);
    }

    fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
        visit_live_branch(self, it);
    }

    // Nor what follows a statement that always ends the function (`return; q.add(…)`).
    fn visit_statements(&mut self, it: &oxc_allocator::Vec<'a, Statement<'a>>) {
        visit_live_statements(self, it);
    }

    // A function `void` only evaluates is only made (`void (() => q.add(…))`).
    fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
        if self.only_made(&it.argument) {
            self.deferring(|v| walk::walk_unary_expression(v, it));
        } else {
            walk::walk_unary_expression(self, it);
        }
    }

    fn visit_logical_expression(&mut self, it: &LogicalExpression<'a>) {
        self.visit_setup_operand(&it.left);
        self.visit_setup_operand(&it.right);
    }

    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
        let was = std::mem::replace(&mut self.in_const, it.kind == VariableDeclarationKind::Const);
        walk::walk_variable_declaration(self, it);
        self.in_const = was;
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let BindingPattern::BindingIdentifier(id) = &it.id
            && self.depth > 0
            && let Some(c) = it.init.as_ref().and_then(|e| self.made_for(e))
        {
            self.clients.insert(id.name.to_string(), c);
        }
        // A local is bound until its function's body is read (`in_params_scope`); one of a name
        // hides options of that name around it unless it is a `const` whose own options repeat.
        if self.depth > 0 {
            for id in it.id.get_binding_identifiers() {
                self.repeat_locals.remove(id.name.as_str());
                self.repeat_fns.remove(id.name.as_str());
            }
            if let BindingPattern::BindingIdentifier(id) = &it.id
                && self.in_const
                && it.init.as_ref().is_some_and(|e| self.repeats(e))
            {
                self.repeat_locals.insert(id.name.to_string());
            }
            // `const options = () => ({ repeat })`.
            let helper = match it.init.as_ref().map(Expression::without_parentheses) {
                Some(Expression::ArrowFunctionExpression(a)) => Some(FnDef::Arrow(a)),
                Some(Expression::FunctionExpression(func)) => Some(FnDef::Func(func)),
                _ => None,
            };
            if let BindingPattern::BindingIdentifier(id) = &it.id
                && self.in_const
                && helper.is_some_and(|d| self.local_repeats(&d))
            {
                self.repeat_fns.insert(id.name.to_string());
            }
            let ty = match &it.id {
                BindingPattern::BindingIdentifier(_) => workspace::type_name(it.type_annotation.as_deref()),
                _ => None,
            };
            self.bound.extend(it.id.get_binding_identifiers().iter().map(|id| (id.name.to_string(), ty.clone())));
        }
        // Behind a type-only wrapper (`(() => …) as F`) it is the function it wraps, as the walk reads it.
        let named = match (&it.id, it.init.as_ref().map(Expression::get_inner_expression)) {
            (BindingPattern::BindingIdentifier(id), Some(e)) if function_start(e).is_some() => {
                Some((id.name.to_string(), (e.span().start, e.span().end)))
            }
            (BindingPattern::BindingIdentifier(id), Some(init)) => self.named_callback(init).map(|(call, e)| {
                self.named_callbacks.insert(call);
                (id.name.to_string(), (e.span().start, e.span().end))
            }),
            _ => None,
        };
        let was = std::mem::replace(&mut self.holder, Held::declared(it));
        self.within(named, |v| walk::walk_variable_declarator(v, it));
        self.holder = was;
    }

    // A function an object bound to a name holds runs when called through that name (`jobs.run()`).
    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        let held = Held::of(self.holder.as_deref(), it);
        let was = std::mem::replace(&mut self.holder, held.holder);
        let span = (it.value.span().start, it.value.span().end);
        self.within(held.name.map(|n| (n, span)), |v| walk::walk_object_property(v, it));
        self.holder = was;
    }

    fn visit_statement(&mut self, it: &Statement<'a>) {
        let named = match it {
            Statement::FunctionDeclaration(func) => func.id.as_ref().map(|id| (id.name.to_string(), (func.span.start, func.span.end))),
            _ => None,
        };
        self.within(named, |v| walk::walk_statement(v, it));
    }

    /// The clients a function makes are its own, and its parameters hide those around it of
    /// their names: the ones around it are back once it is read. So do the names its body
    /// declares, hoisted ones before they are written (`function options() {}`).
    fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
        self.in_params_scope(|v| {
            for n in bound_body(it).names {
                v.repeat_locals.remove(&n);
                v.repeat_fns.remove(&n);
                v.bound.push((n, None));
            }
            v.declare_repeat_fns(&it.statements);
            v.depth += 1;
            walk::walk_function_body(v, it);
            v.depth -= 1;
        });
    }

    // A block's own declarations hide too, until it ends: the options and clients of their names
    // around it are back then. Only those names: an assignment in the block holds after it.
    fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
        self.scoped(Opens::Block(it).names(&|_| false, &|_| None), &it.body, |v| walk::walk_block_statement(v, it));
    }

    // So do a loop head's, a `switch` case's and a `catch` parameter's (`Opens`).
    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        self.scoped(Opens::For(it).names(&|_| false, &|_| None), &[], |v| walk::walk_for_statement(v, it));
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        self.scoped(Opens::ForIn(it).names(&|_| false, &|_| None), &[], |v| walk::walk_for_in_statement(v, it));
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.scoped(Opens::ForOf(it).names(&|_| false, &|_| None), &[], |v| walk::walk_for_of_statement(v, it));
    }

    fn visit_switch_statement(&mut self, it: &SwitchStatement<'a>) {
        self.scoped(Opens::Switch(it).names(&|_| false, &|_| None), &[], |v| walk::walk_switch_statement(v, it));
    }

    fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
        self.scoped(Opens::Catch(it).names(&|_| false, &|_| None), &[], |v| walk::walk_catch_clause(v, it));
    }

    // A local assigned again may hold either value, as the lookup does not follow control flow
    // (`if (x) q = new Queue(…)`, `[q] = …`): it names no client and no repeating options after.
    fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = it {
            self.reassigned(&id.name);
        }
        walk::walk_simple_assignment_target(self, it);
    }

    // A function an assignment makes runs when called by the name a plain `=` gives it, else never (`Setup::assigned_fn`).
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        match self.assigned_fn(it) {
            Assigned::NoFn => walk::walk_assignment_expression(self, it),
            Assigned::Never => self.deferring(|v| walk::walk_assignment_expression(v, it)),
            Assigned::Named(name, span) => self.within(Some((name, span)), |v| walk::walk_assignment_expression(v, it)),
        }
    }

    // `({ q } = …)`.
    fn visit_assignment_target_property_identifier(&mut self, it: &AssignmentTargetPropertyIdentifier<'a>) {
        self.reassigned(&it.binding.name);
        walk::walk_assignment_target_property_identifier(self, it);
    }

    fn visit_jsx_opening_element(&mut self, it: &JSXOpeningElement<'a>) {
        self.visit_setup_jsx(it);
    }

    // An arrow's expression body is its body too: `(q: Other) => q.add(…)`.
    fn visit_arrow_function_body(&mut self, it: &ArrowFunctionBody<'a>) {
        if matches!(it, ArrowFunctionBody::FunctionBody(_)) {
            walk::walk_arrow_function_body(self, it);
        } else {
            self.in_params_scope(|v| walk::walk_arrow_function_body(v, it));
        }
    }

    // Nor a destructuring default (`const { a = q.add(…) } = o`): only what it binds.
    fn visit_assignment_pattern(&mut self, it: &AssignmentPattern<'a>) {
        self.visit_binding_pattern(&it.left);
    }

    // Its defaults are not read: the walk never evaluates one (`function main(x = q.add(…))`), and what they would
    // assign leaves the clients around it as they were (`(x = (q = …)) => x` leaves `q`'s). Only its names and types are.
    fn visit_formal_parameters(&mut self, it: &FormalParameters<'a>) {
        let types = param_types(it);
        self.params = params_of(it).into_iter().map(|n| (n.clone(), types.get(&n).cloned())).collect();
    }

    // A type names parameters too, as in a return type read after the function's own: they hide
    // nothing, and leave the function's for its body.
    fn visit_ts_type_annotation(&mut self, it: &oxc_ast::ast::TSTypeAnnotation<'a>) {
        let params = std::mem::take(&mut self.params);
        walk::walk_ts_type_annotation(self, it);
        self.params = params;
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(m) = &it.callee
            && self.sinks.iter().any(|s| names(s.method, m.property.name.as_str()))
        {
            let client = self.client_of(&m.object);
            let method = m.property.name.as_str();
            let fits = |c: &Client, s: &ScheduleSink<'_>| names(s.method, method) && self.client_fits(c, s);
            // The first sink fitting a client of a known type decides; with none fitting, one named
            // by the method alone does (`on_handed`), as the walk falls back to it. A client a call
            // made fits every sink of the method, and the walk finds one by a type the lookup does
            // not know: the first that schedules the add, else one named by the method alone.
            let queue = match &client {
                Some(c) if c.made_by.is_some() || c.class.is_some() => self
                    .sinks
                    .iter()
                    .find(|s| fits(c, s))
                    .map_or_else(|| self.on_handed(&m.object, it, method), |s| self.scheduled(s, it, c.queue.as_ref())),
                Some(c) => self
                    .sinks
                    .iter()
                    .filter(|s| fits(c, s))
                    .find_map(|s| self.scheduled(s, it, c.queue.as_ref()))
                    .or_else(|| self.on_handed(&m.object, it, method)),
                None => match self.imported_schedule(it) {
                    Some(Imported::Queue(q)) => Some(q),
                    Some(Imported::Unnamed) | None => self.on_handed(&m.object, it, method),
                },
            };
            if self.deferred == 0 && self.runs(it.span.start) {
                match queue {
                    Some(q) => self.out.push((it.span.start, q)),
                    None if self.repeatable(it, method) => self.unnamed.push(it.span.start),
                    None => {}
                }
            }
        } else if let Expression::Identifier(_) = it.callee.without_parentheses()
            && self.deferred == 0
            && self.runs(it.span.start)
            && let Some(queue) = self.imported_schedule(it)
        {
            match queue {
                Imported::Queue(q) => self.out.push((it.span.start, q)),
                Imported::Unnamed => self.unnamed.push(it.span.start),
            }
        }
        self.visit_setup_call(it);
    }
}

impl<'a> Setup<'a> for Schedules<'_, 'a> {
    fn later(&self, it: &CallExpression<'_>) -> Option<Later> {
        self.later_with(it, &self.named_callbacks)
    }

    fn deferred(&mut self) -> &mut usize {
        &mut self.deferred
    }

    fn indexed(&self) -> &BTreeSet<u32> {
        &self.indexed
    }

    fn loose(&mut self) -> &mut BTreeSet<u32> {
        &mut self.loose
    }
}

/// What an assignment makes of a function it assigns (`Setup::assigned_fn`).
enum Assigned {
    /// It assigns no function, or an indexed one, which is an entry of its own.
    NoFn,
    /// A plain `=` to a name, with the function's span: it runs when called by that name.
    Named(String, (u32, u32)),
    /// Any other target or operator: the walk never runs it.
    Never,
}

/// What a call hands that the walk does not run in setup.
#[derive(Clone, Copy)]
enum Later {
    /// The argument a call entry point registers (`Schedules::registered`): it runs later, as its
    /// own use case (Rule 6.15, as `flow::Run::note_unknown` finds it).
    Arg(usize),
    /// The functions made in a React hook's arguments (`useEffect(() => …)`): React runs them,
    /// the walk does not. Its other arguments are read (`useEffect(makeEffect(q), [])`).
    Fns,
}

/// An object property read under the dotted name of the object holding it, when a name holds it
/// (`const jobs = { run: () => … }`): its function runs only when called by `jobs.run`, as
/// discovery reads it (`Entries::visit_object_property`), and an object it holds is held by that name.
struct Held {
    /// The name its function runs by.
    name: Option<String>,
    /// The holder to read its value under.
    holder: Option<String>,
}

impl Held {
    fn of(holder: Option<&str>, it: &ObjectProperty<'_>) -> Self {
        let path = holder.zip(crate::flow::key_text(&it.key)).map(|(h, k)| format!("{h}.{k}"));
        // Behind a type-only wrapper too (`run: (() => …) as Job`), as the walk evaluates it.
        let value = it.value.get_inner_expression();
        if function_start(value).is_some() {
            Self { name: path, holder: None }
        } else {
            Self { name: None, holder: path.filter(|_| matches!(value, Expression::ObjectExpression(_))) }
        }
    }

    /// The name a declarator binds an object literal to.
    fn declared(it: &VariableDeclarator<'_>) -> Option<String> {
        match (&it.id, it.init.as_ref().map(Expression::get_inner_expression)) {
            (BindingPattern::BindingIdentifier(id), Some(Expression::ObjectExpression(_))) => Some(id.name.to_string()),
            _ => None,
        }
    }
}

/// A callee's dotted name (`later`, `jobs.run`), as `called_in` reads it.
fn dotted(callee: &Expression<'_>) -> Option<String> {
    callee_path(callee).map(|(root, rest)| std::iter::once(root).chain(rest).collect::<Vec<_>>().join("."))
}

/// The rules a visit of a function's setup defers by, as the walk runs it: what a call hands
/// that runs later (`Later`), and a function a DOM element's attribute holds. `Schedules` reads
/// adds by them, and `Callees` the named functions an add's holder calls, so both skip alike.
trait Setup<'a>: Visit<'a> + Sized {
    fn later(&self, it: &CallExpression<'_>) -> Option<Later>;

    /// How many functions being read the walk does not run in setup.
    fn deferred(&mut self) -> &mut usize;

    /// Where the file's indexed functions start: one of them is an entry of its own, not only made.
    fn indexed(&self) -> &BTreeSet<u32>;

    /// Where the objects start that are made where the visit is and bound to no name: returned,
    /// an arrow's body or a call's argument (`register({ run: () => … })`). Nothing can call a
    /// function of theirs through a name later in setup (`jobs.run()`), so the walk does not.
    fn loose(&mut self) -> &mut BTreeSet<u32>;

    /// Whether `e` is a function made inline that is not itself an indexed function: returned,
    /// an arrow's body or a loose object's property, it is only made, and the walk of the function
    /// holding it does not run it.
    fn only_made(&self, e: &Expression<'_>) -> bool {
        function_start(e.get_inner_expression()).is_some_and(|start| !self.indexed().contains(&start))
    }

    /// Reads `read`, where `made` is returned or an arrow's body: as a function the walk does not
    /// run in setup when it is one only made, and with it `loose` when it is an object.
    fn made_there(&mut self, made: Option<&Expression<'_>>, read: impl FnOnce(&mut Self)) {
        self.note_loose(made);
        if made.is_some_and(|e| self.only_made(e)) {
            self.deferring(read);
        } else {
            read(self);
        }
    }

    /// Marks `e` `loose` when it is an object, behind a type-only wrapper too (`{ … } as const`).
    fn note_loose(&mut self, e: Option<&Expression<'_>>) {
        if let Some(Expression::ObjectExpression(o)) = e.map(Expression::get_inner_expression) {
            self.loose().insert(o.span.start);
        }
    }

    /// An array: its functions are only made (`register([() => q.add(…)])`, `const tasks = [() => q.add(…)]`), as the
    /// walk never runs them in setup; its other elements are evaluated where it is.
    fn visit_setup_array(&mut self, it: &ArrayExpression<'a>) {
        for element in &it.elements {
            self.note_loose(element.as_expression());
            match element.as_expression() {
                Some(e) if self.only_made(e) => self.deferring(|v| v.visit_array_expression_element(element)),
                _ => self.visit_array_expression_element(element),
            }
        }
    }

    /// An object: a loose one's functions are only made, and so are those of an object it holds or spreads
    /// (`{ nested: { run: () => … } }`).
    fn visit_setup_object(&mut self, it: &ObjectExpression<'a>) {
        if !self.loose().remove(&it.span.start) {
            return walk::walk_object_expression(self, it);
        }
        for p in &it.properties {
            match p {
                ObjectPropertyKind::ObjectProperty(prop) if self.only_made(&prop.value) => {
                    self.deferring(|v| v.visit_object_property(prop));
                }
                ObjectPropertyKind::ObjectProperty(prop) => {
                    self.note_loose(Some(&prop.value));
                    self.visit_object_property(prop);
                }
                ObjectPropertyKind::SpreadProperty(spread) => {
                    self.note_loose(Some(&spread.argument));
                    self.visit_spread_element(spread);
                }
            }
        }
    }

    /// What an assignment makes of the function it assigns, when that is not itself an indexed one:
    /// as the walk runs it (`Entries::visit_assignment_expression`), a plain `=` to a name
    /// (`start = () => …`) runs when the function calls `start()`; any other target or operator
    /// (`jobs.run = …`, `run ||= …`) never runs.
    fn assigned_fn(&self, it: &AssignmentExpression<'_>) -> Assigned {
        // Behind a type-only wrapper too (`later = (() => …) as Job`), as the walk evaluates it.
        let right = it.right.get_inner_expression();
        if function_start(right).is_none_or(|start| self.indexed().contains(&start)) {
            return Assigned::NoFn;
        }
        match (&it.left, it.operator) {
            (AssignmentTarget::AssignmentTargetIdentifier(id), AssignmentOperator::Assign) => {
                Assigned::Named(id.name.to_string(), (right.span().start, right.span().end))
            }
            _ => Assigned::Never,
        }
    }

    /// A choice: the branch literals leave it, without its test (`true ? undefined : q.add(…)` is `undefined`), or its
    /// test and both branches when they do not, as the walk decides it.
    fn visit_setup_choice(&mut self, it: &ConditionalExpression<'a>) {
        match literal_test(&it.test) {
            Some(true) => self.visit_setup_operand(&it.consequent),
            Some(false) => self.visit_setup_operand(&it.alternate),
            None => {
                self.visit_expression(&it.test);
                self.visit_setup_operand(&it.consequent);
                self.visit_setup_operand(&it.alternate);
            }
        }
    }

    /// A choice's branch or a logical operand: a function there is only made, as the walk makes the
    /// choice one value and runs neither (`on ? () => … : () => {}`, `on && (() => …)`), and so are an
    /// object's there, which is loose (`on ? { run: () => … } : {}`).
    fn visit_setup_operand(&mut self, e: &Expression<'a>) {
        self.note_loose(Some(e));
        if self.only_made(e) {
            self.deferring(|v| v.visit_expression(e));
        } else {
            self.visit_expression(e);
        }
    }

    /// Reads with one more function around that the walk does not run in setup.
    fn deferring(&mut self, read: impl FnOnce(&mut Self)) {
        *self.deferred() += 1;
        read(self);
        *self.deferred() -= 1;
    }

    fn visit_setup_call(&mut self, it: &CallExpression<'a>) {
        for arg in &it.arguments {
            self.note_loose(arg.as_expression());
        }
        let Some(later) = self.later(it) else { return walk::walk_call_expression(self, it) };
        self.visit_expression(&it.callee);
        if let Some(t) = &it.type_arguments {
            self.visit_ts_type_parameter_instantiation(t);
        }
        for (i, arg) in it.arguments.iter().enumerate() {
            let deferred = match later {
                Later::Arg(registered) => i == registered,
                Later::Fns => arg.as_expression().map(Expression::get_inner_expression).and_then(function_start).is_some(),
            };
            if deferred {
                self.deferring(|v| v.visit_argument(arg));
            } else {
                self.visit_argument(arg);
            }
        }
    }

    // A function a DOM element's attribute holds is not run in setup: an event prop's, or an
    // entry prop's a catalog names (`action`), runs on its own, and any other is data to the walk
    // (`flow::Run::eval_jsx` calls only a component).
    fn visit_setup_jsx(&mut self, it: &JSXOpeningElement<'a>) {
        if !matches!(it.name, JSXElementName::Identifier(_)) {
            return walk::walk_jsx_opening_element(self, it);
        }
        self.visit_jsx_element_name(&it.name);
        if let Some(t) = &it.type_arguments {
            self.visit_ts_type_parameter_instantiation(t);
        }
        for item in &it.attributes {
            let deferred = matches!(item, JSXAttributeItem::Attribute(attr)
                if matches!(&attr.value, Some(JSXAttributeValue::ExpressionContainer(c))
                    if c.expression.as_expression().and_then(function_start).is_some()));
            if deferred {
                self.deferring(|v| v.visit_jsx_attribute_item(item));
            } else {
                self.visit_jsx_attribute_item(item);
            }
        }
    }
}

/// The names a file makes functions under, by which a DOM event's handler is named (Rule 6.15):
/// its indexed functions not under a dotted name (not a method, `Controller.focus`, nor an
/// object's member, whose last name is a key), and any `const x = () => …`,
/// `const x = useCallback(() => …)` (by the name the file imports React's hook under),
/// `function x() {}` in it, and `const { x } = make()` of a workspace function, unless an
/// assignment at the top level binds the name to what is no function. An object's key
/// binds no name a bare handler could be (`{ run: () => … }`), but names the last of a member
/// path (`handlers.run`): `MadeFns::keys`.
pub(crate) fn made_fns(ws: &Workspace<'_>, file: usize, program: &Program<'_>) -> MadeFns {
    let none = BTreeSet::new();
    let mut made = Made::new(ws, file, indexed(ws.files.at(file)), true, &none, true);
    made.visit_program(program);
    made.finish().0
}

/// The names made at a file's top level, not inside a function: its indexed functions too, and the
/// workspace functions it imports, which the walk runs as its own (as `check::Names::hands_fn` reads them).
/// A name an assignment there binds to what is no function is none (`made_fns`).
pub(crate) fn made_at_top(ws: &Workspace<'_>, file: usize, program: &Program<'_>) -> MadeFns {
    let none = BTreeSet::new();
    let mut made = Made::new(ws, file, indexed(ws.files.at(file)), false, &none, true);
    made.visit_program(program);
    let (mut out, _) = made.finish();
    let imported =
        ws.files.at(file).imports.keys().filter(|n| ws.resolve(file, n).is_some_and(|(f, name)| ws.files.at(f).fns.contains_key(&name)));
    out.names.extend(imported.cloned());
    out
}

/// The names a DOM event's handler may have in the component `def`: made in its own body or at the top level.
pub(crate) fn made_near(ws: &Workspace<'_>, file: usize, def: &FnDef<'_>, top: &MadeFns) -> MadeFns {
    let mut made = made_in(ws, file, def, &bound_in(def, def_params(def)).names);
    made.extend(top);
    made
}

fn def_params<'d>(def: &FnDef<'d>) -> &'d FormalParameters<'d> {
    match def {
        FnDef::Func(func) => &func.params,
        FnDef::Arrow(a) => &a.params,
    }
}

/// The functions one function's own body makes under a name, not a nested function's
/// (`function helper() { const job = () => … }`), less the names its body assigns what is no
/// function (`job = null`). `locals` (`bound_in`) and its parameters are the names it binds,
/// which hide React's `useCallback` (`is_fn`).
fn made_in(ws: &Workspace<'_>, file: usize, def: &FnDef<'_>, locals: &BTreeSet<String>) -> MadeFns {
    made_in_reading(ws, file, def, locals, true).0
}

/// As `made_in`, with the names its body assigns what is no function (`Made::rebound`); with
/// `reads`, what a name bound from a workspace call is reads the callee's returns (`returned`),
/// else it is `maybe`: a callee's own calls are not read again.
fn made_in_reading(
    ws: &Workspace<'_>,
    file: usize,
    def: &FnDef<'_>,
    locals: &BTreeSet<String>,
    reads: bool,
) -> (MadeFns, BTreeSet<String>) {
    let hidden: BTreeSet<String> = locals.iter().cloned().chain(params_of(def_params(def))).collect();
    let mut made = Made::new(ws, file, MadeFns::default(), false, &hidden, reads);
    walk_own_body(&mut made, def);
    made.finish()
}

/// A file's indexed functions as a handler may name them: one under no dotted name by its name, a
/// method or an object's member (`Controller.focus`) only as the last name of a member path (`MadeFns::keys`).
fn indexed(f: &workspace::File<'_>) -> MadeFns {
    let (dotted, bare): (Vec<&String>, Vec<&String>) = f.fns.keys().partition(|k| k.contains('.'));
    MadeFns {
        names: bare.into_iter().cloned().collect(),
        keys: dotted.into_iter().filter_map(|k| k.rsplit('.').next()).map(str::to_owned).collect(),
        ..MadeFns::default()
    }
}

/// Whether an argument before argument `i` of a call assigns `name` what is no function (`(cb = null, 'x'), cb`), read
/// as `Made` reads a body, not inside a nested function: the walk then reads no function there either, as discovery does.
pub(crate) fn rebound_before(ws: &Workspace<'_>, file: usize, args: &[Argument<'_>], i: usize, name: &str) -> bool {
    let none = BTreeSet::new();
    let mut made = Made::new(ws, file, MadeFns::default(), false, &none, false);
    for e in args.iter().take(i).filter_map(Argument::as_expression) {
        made.visit_expression(e);
    }
    made.rebound.contains(name)
}

/// The dotted paths of the functions object literals hold that one registering function's own body
/// binds to a name (`const handlers = { save: () => … }` holds `handlers.save`), not a nested function's.
/// None under a name the body also binds to other data, in any block (`{ const handlers = props.actions }`).
/// A name bound to what a workspace call returns holds the keys whose values are functions there
/// (`const actions = useMarker()` holds `actions.mark`, Rule 1.21).
fn held_in(ws: &Workspace<'_>, file: usize, hidden: &BTreeSet<String>, def: &FnDef<'_>) -> BTreeSet<String> {
    let imports = &ws.files.at(file).imports;
    let mut held = HeldPaths { paths: BTreeSet::new(), rebound: BTreeSet::new(), holder: None, imports, hidden, ws, file };
    walk_own_body(&mut held, def);
    let HeldPaths { paths, rebound, .. } = held;
    paths.into_iter().filter(|p| !rebound.contains(p.split_once('.').map_or(p.as_str(), |(root, _)| root))).collect()
}

struct HeldPaths<'f> {
    paths: BTreeSet<String>,
    /// The names the body binds to what is no object literal: a declarator's other value or none (`for (const x of …)`),
    /// a pattern's names, a catch parameter, an assignment (shorthand destructuring too).
    rebound: BTreeSet<String>,
    /// The dotted name of the object literal being visited, when a name holds it.
    holder: Option<String>,
    imports: &'f HashMap<String, workspace::Import>,
    hidden: &'f BTreeSet<String>,
    ws: &'f Workspace<'f>,
    file: usize,
}

impl<'a> Visit<'a> for HeldPaths<'_> {
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        let name = if let (BindingPattern::BindingIdentifier(id), Some(Expression::ObjectExpression(_))) =
            (&it.id, it.init.as_ref().map(Expression::get_inner_expression))
        {
            Some(id.name.to_string())
        } else if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&it.id, &it.init)
            && let Some((f, def)) = called_fn(self.ws, self.file, &|n| self.hidden.contains(n), init)
        {
            let r = returned(self.ws, f, def);
            let keys: BTreeSet<&String> = r.objects.iter().flat_map(|(keys, _)| keys.keys()).collect();
            self.paths.extend(keys.into_iter().filter(|k| r.key(k) == Kind::Fn).map(|k| format!("{}.{k}", id.name)));
            None
        } else {
            self.rebound.extend(it.id.get_binding_identifiers().into_iter().map(|id| id.name.to_string()));
            None
        };
        let was = std::mem::replace(&mut self.holder, name);
        walk::walk_variable_declarator(self, it);
        self.holder = was;
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        let path = self.holder.as_ref().zip(crate::flow::key_text(&it.key)).map(|(h, k)| format!("{h}.{k}"));
        if let Some(p) = &path
            && is_fn(self.imports, &|n| self.hidden.contains(n), &it.value)
        {
            self.paths.insert(p.clone());
        }
        let object = matches!(it.value.without_parentheses(), Expression::ObjectExpression(_));
        let was = std::mem::replace(&mut self.holder, path.filter(|_| object));
        walk::walk_object_property(self, it);
        self.holder = was;
    }

    fn visit_catch_parameter(&mut self, it: &CatchParameter<'a>) {
        self.rebound.extend(it.pattern.get_binding_identifiers().into_iter().map(|id| id.name.to_string()));
        walk::walk_catch_parameter(self, it);
    }

    fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
        rebind(&mut self.rebound, it);
        walk::walk_simple_assignment_target(self, it);
    }

    // A shorthand destructuring assignment binds its name too (`({ handlers } = props)`).
    fn visit_assignment_target_property_identifier(&mut self, it: &AssignmentTargetPropertyIdentifier<'a>) {
        self.rebound.insert(it.binding.name.to_string());
        walk::walk_assignment_target_property_identifier(self, it);
    }

    fn visit_function_body(&mut self, _: &FunctionBody<'a>) {}

    // Nor a nested function's parameter defaults (`function reset(x = (save = null)) {}`), which run when it is called.
    fn visit_formal_parameters(&mut self, _: &FormalParameters<'a>) {}

    // An expression-bodied arrow too (`() => (save = null)`): what it assigns binds nothing until it is called.
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}

    // Nor a class it only declares: its fields run when it is made (`class Reset { field = (save = null) }`).
    fn visit_class_body(&mut self, _: &ClassBody<'a>) {}
}

/// The name an assignment's target binds again, when it is a name (`x = …`, `x++`, `for (x of …)`),
/// read alike by `HeldPaths` and `Made`.
fn rebind(rebound: &mut BTreeSet<String>, it: &SimpleAssignmentTarget<'_>) {
    if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = it {
        rebound.insert(id.name.to_string());
    }
}

/// Walks a function's body (an arrow's expression, if that is its body) without visiting the
/// function itself, so a visitor that skips nested functions still reads this one.
fn walk_own_body<'a>(v: &mut impl Visit<'a>, def: &FnDef<'a>) {
    match def {
        FnDef::Func(func) => {
            if let Some(b) = &func.body {
                walk::walk_function_body(v, b);
            }
        }
        FnDef::Arrow(a) => match &a.body {
            ArrowFunctionBody::FunctionBody(b) => walk::walk_function_body(v, b),
            other => {
                if let Some(e) = other.as_expression() {
                    v.visit_expression(e);
                }
            }
        },
    }
}

/// The names a registering function's own body binds, which hide what the file makes under
/// those names, and the written types of its parameters and of what it declares with one
/// (`jobs: Jobs`, `const jobs: Jobs`).
fn bound_in(def: &FnDef<'_>, params: &FormalParameters<'_>) -> Bound {
    let mut bound = match def {
        FnDef::Func(func) => func.body.as_deref().map(bound_body).unwrap_or_default(),
        FnDef::Arrow(a) => bound_arrow(a),
    };
    for (name, t) in param_types(params) {
        bound.types.entry(name).or_insert(t);
    }
    bound
}

/// The names a function expression or an arrow binds in its own body, for the check
/// (`check::Visitor::visit_expression`): the parameters and data it binds, which hide the file's
/// names inside it, and the functions it makes under a name (`function save() {}`,
/// `const save = () => …`), which the walk runs as the component's; nothing for another expression.
pub(crate) fn bound_by(e: &Expression<'_>) -> (BTreeSet<String>, BTreeSet<String>) {
    let bound = match e {
        Expression::ArrowFunctionExpression(a) => bound_arrow(a),
        Expression::FunctionExpression(func) => func.body.as_deref().map(bound_body).unwrap_or_default(),
        _ => return (BTreeSet::new(), BTreeSet::new()),
    };
    let data = bound.names.difference(&bound.fns).cloned().collect();
    (data, bound.fns)
}

fn bound_body(body: &FunctionBody<'_>) -> Bound {
    let mut bound = Bound::default();
    bound.visit_function_body(body);
    bound
}

fn bound_arrow(a: &ArrowFunctionExpression<'_>) -> Bound {
    match &a.body {
        ArrowFunctionBody::FunctionBody(b) => bound_body(b),
        other => {
            let mut bound = Bound::default();
            if let Some(e) = other.as_expression() {
                bound.visit_expression(e);
            }
            bound
        }
    }
}

/// The names one function's own scope binds: a function inside it binds its own name there,
/// and its parameters and body only inside itself. A block's `let`, `const`, classes and
/// functions, a loop head's and a `catch`'s are the block's (`Entries` reads them there); `var`
/// is the function's wherever it is.
#[derive(Default)]
struct Bound {
    names: BTreeSet<String>,
    /// Those of `names` bound to a function the scope makes: `function f() {}`, `const f = () => …`.
    fns: BTreeSet<String>,
    types: BTreeMap<String, String>,
    /// How many blocks deep the visit is.
    blocks: usize,
    /// Whether the declaration being visited is a `var`.
    var: bool,
}

impl Bound {
    fn in_block(&mut self, visit: impl FnOnce(&mut Self)) {
        self.blocks += 1;
        visit(self);
        self.blocks -= 1;
    }

    const fn own(&self) -> bool {
        self.blocks == 0 || self.var
    }
}

impl<'a> Visit<'a> for Bound {
    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        if self.own() {
            self.names.insert(it.name.to_string());
        }
    }

    // Names in types bind no value: `(cron: string) => string` hides no import, nor does
    // `interface Options { run(cron: string): void }` or `type cron = …`. Enums are values.
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_ts_type_alias_declaration(&mut self, _: &TSTypeAliasDeclaration<'a>) {}

    fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}

    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
        let was = std::mem::replace(&mut self.var, it.kind == VariableDeclarationKind::Var);
        walk::walk_variable_declaration(self, it);
        self.var = was;
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if self.own()
            && let BindingPattern::BindingIdentifier(id) = &it.id
            && let Some(t) = workspace::type_name(it.type_annotation.as_deref())
        {
            self.types.insert(id.name.to_string(), t);
        }
        if self.own()
            && let BindingPattern::BindingIdentifier(id) = &it.id
            && it.init.as_ref().and_then(function_start).is_some()
        {
            self.fns.insert(id.name.to_string());
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_statement(&mut self, it: &Statement<'a>) {
        match it {
            Statement::FunctionDeclaration(func) => {
                if self.blocks == 0
                    && let Some(id) = &func.id
                {
                    self.names.insert(id.name.to_string());
                    self.fns.insert(id.name.to_string());
                }
            }
            _ => walk::walk_statement(self, it),
        }
    }

    fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
        self.in_block(|b| walk::walk_block_statement(b, it));
    }

    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        self.in_block(|b| walk::walk_for_statement(b, it));
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        self.in_block(|b| walk::walk_for_in_statement(b, it));
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.in_block(|b| walk::walk_for_of_statement(b, it));
    }

    fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
        self.in_block(|b| walk::walk_catch_clause(b, it));
    }

    fn visit_switch_statement(&mut self, it: &SwitchStatement<'a>) {
        self.in_block(|b| walk::walk_switch_statement(b, it));
    }

    // A function's or a class's own name, given in an expression, binds inside it only (`const W = class cron {}`).
    fn visit_expression(&mut self, it: &Expression<'a>) {
        if !matches!(it, Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) | Expression::ClassExpression(_)) {
            walk::walk_expression(self, it);
        }
    }

    fn visit_method_definition(&mut self, _: &MethodDefinition<'a>) {}
}

/// The written types of a function's parameters (`jobs: Jobs`).
pub(crate) fn param_types(params: &FormalParameters<'_>) -> BTreeMap<String, String> {
    params
        .items
        .iter()
        .filter_map(|p| match &p.pattern {
            BindingPattern::BindingIdentifier(id) => workspace::type_name(p.type_annotation.as_deref()).map(|t| (id.name.to_string(), t)),
            _ => None,
        })
        .collect()
}

/// A name a block binds, its written type when there is one (`const jobs: Jobs`), and whether
/// it is made a function there (`is_fn`, or what a workspace call it is bound from returns).
pub(crate) type Scoped = (String, Option<String>, Kind);

/// What a registering function binds where a visit is, which hides what the file makes under
/// those names: discovery (`Entries`) and upkeep (`check`) read a handler's name by it alike.
#[derive(Default)]
pub(crate) struct Scopes {
    /// The names its body binds (`bound_in`).
    locals: BTreeSet<String>,
    /// The functions its own body makes under a name (`made_in`), not a nested function's.
    local_fns: BTreeSet<String>,
    /// The object keys its own body makes functions under (`MadeFns::keys`), for member paths.
    local_keys: BTreeSet<String>,
    /// The names it binds from a workspace call that may return a function (`MadeFns::maybe`).
    local_maybe: BTreeSet<String>,
    /// The names its own body assigns what is no function (`job = null`, `Made::rebound`): none of
    /// them is a function, the body's (already left out of `local_fns` and `local_maybe`) nor a block's.
    rebound: BTreeSet<String>,
    /// The names the blocks around bind, with their written types and whether each is made a
    /// function: like `locals`, in that block only (`{ const cron = … }`). Each keeps how many
    /// parameters were around where its block began: a parameter of the same name past those is
    /// deeper, and hides it.
    scoped: Vec<(String, Option<String>, Kind, usize)>,
    /// The written types of its parameters and of what its body declares with one (`bound_in`).
    types: BTreeMap<String, String>,
    /// Where its own body first gives each name its function (`MadeFns::ready`).
    ready: BTreeMap<String, u32>,
    /// The names its own body binds to `useCallback` of a named function, with that name (`MadeFns::kept`).
    kept: BTreeMap<String, String>,
}

impl Scopes {
    /// What function `def` of `file` binds in its body, before any block.
    pub(crate) fn of(ws: &Workspace<'_>, file: usize, def: &FnDef<'_>) -> Self {
        Self::with_locals(ws, file, def, bound_in(def, def_params(def)))
    }

    /// As `of`, with what its body binds (`bound_in`) already read.
    fn with_locals(ws: &Workspace<'_>, file: usize, def: &FnDef<'_>, bound: Bound) -> Self {
        let (MadeFns { names: local_fns, keys: local_keys, maybe: local_maybe, ready, kept, .. }, rebound) =
            made_in_reading(ws, file, def, &bound.names, true);
        Self { locals: bound.names, local_fns, local_keys, local_maybe, rebound, scoped: Vec::new(), types: bound.types, ready, kept }
    }

    /// The written type of `root` where the visit is, as discovery and upkeep read a call on it
    /// (`entry_point_of`): a block's binding unless a parameter deeper than its block hides it,
    /// then the nearest parameter of a function nested in this one, then what this one's
    /// parameters and body declare; a name the body binds without a type has none. `params` are
    /// the parameters around, outermost first, each with its written type where it is known;
    /// those from `own` on are nested in this function.
    pub(crate) fn type_of(&self, root: &str, params: &[(&str, Option<&str>)], own: usize) -> Option<String> {
        let named = |ps: &[(&str, Option<&str>)]| ps.iter().rev().find(|(n, _)| *n == root).map(|(_, t)| t.map(str::to_owned));
        if let Some((_, t, _, depth)) = self.scoped.iter().rev().find(|(n, ..)| n == root)
            && named(params.get(*depth..).unwrap_or_default()).is_none()
        {
            return t.clone();
        }
        if let Some(t) = named(params.get(own..).unwrap_or_default()) {
            return t;
        }
        if let Some(t) = self.types.get(root) {
            return Some(t.clone());
        }
        if self.locals.contains(root) {
            return None;
        }
        named(params.get(..own).unwrap_or_default()).flatten()
    }

    /// Whether `e` makes a function (`is_fn`), React's `useCallback` hidden where the visit binds
    /// the name: here, or as a parameter of a function around (`param`).
    pub(crate) fn makes_fn(&self, imports: &HashMap<String, workspace::Import>, param: &dyn Fn(&str) -> bool, e: &Expression<'_>) -> bool {
        is_fn(imports, &|n| param(n) || self.local(n), e)
    }

    /// Whether `e` names a function where the visit is, as the walk reads an alias of one (`const onClick = save`,
    /// `Made::aliases_fn`): a binding of a block around or of the body made one, else, when no parameter around
    /// binds the name (`param`), the file or the workspace makes one under it.
    pub(crate) fn names_fn(&self, ws: &Workspace<'_>, file: usize, param: &dyn Fn(&str) -> bool, e: &Expression<'_>) -> bool {
        let Expression::Identifier(id) = e.without_parentheses() else { return false };
        let n = id.name.as_str();
        if param(n) {
            return false;
        }
        self.local_fn(n).unwrap_or_else(|| ws.resolve(file, n).is_some_and(|(f, name)| ws.files.at(f).fns.contains_key(&name)))
    }

    /// Whether `name` is bound where the visit is: in the body, or in a block around it.
    pub(crate) fn local(&self, name: &str) -> bool {
        self.locals.contains(name) || self.scoped.iter().any(|(n, ..)| n == name)
    }

    /// For a name bound where the visit is, whether it is made a function: the nearest block's
    /// binding decides (`{ const job = null }`), else the body's. A name the body binds from a
    /// workspace call whose returns do not say (`MadeFns::maybe`) is no function here: discovery
    /// offers it not, nor the file's function it hides. Nor is one the body assigns what is no
    /// function (`rebound`), in a block too.
    pub(crate) fn local_fn(&self, name: &str) -> Option<bool> {
        if let Some((.., kind, _)) = self.scoped.iter().rev().find(|(n, ..)| n == name) {
            return Some(*kind == Kind::Fn && !self.rebound.contains(name));
        }
        self.locals.contains(name).then(|| self.local_fns.contains(name))
    }

    /// Whether a name bound where the visit is is surely data (`local_fn`), not one bound from a
    /// workspace call whose returns do not say, which the check does not report broken. One the
    /// body assigns what is no function (`rebound`) is data, in a block too.
    pub(crate) fn local_data(&self, name: &str) -> bool {
        match self.scoped.iter().rev().find(|(n, ..)| n == name) {
            Some((.., kind, _)) => *kind == Kind::Data || self.rebound.contains(name),
            None => self.locals.contains(name) && !self.local_fns.contains(name) && !self.local_maybe.contains(name),
        }
    }

    /// Starts a block that binds `names`, `depth` parameters deep; `leave` takes what this returns.
    pub(crate) fn enter(&mut self, names: Vec<Scoped>, depth: usize) -> usize {
        let was = self.scoped.len();
        self.scoped.extend(names.into_iter().map(|(n, t, f)| (n, t, f, depth)));
        was
    }

    /// How many of the parameters around (outermost first) a block's binding of `root` hides where the visit is:
    /// those before the nearest one's block began; past them a parameter of that name is a nested function's inside
    /// that block. None when no block binds it (`function App(save) { { const save = … } }` is the block's).
    pub(crate) fn params_hidden(&self, root: &str) -> usize {
        self.scoped.iter().rev().find(|(n, ..)| n == root).map_or(0, |(.., depth)| *depth)
    }

    pub(crate) fn leave(&mut self, was: usize) {
        self.scoped.truncate(was);
    }
}

/// A statement that binds names for what it holds: a block, a loop head, a `catch`, a `switch`.
pub(crate) enum Opens<'x, 'a> {
    Block(&'x BlockStatement<'a>),
    For(&'x ForStatement<'a>),
    ForIn(&'x ForInStatement<'a>),
    ForOf(&'x ForOfStatement<'a>),
    Catch(&'x CatchClause<'a>),
    Switch(&'x SwitchStatement<'a>),
}

impl Opens<'_, '_> {
    /// The names it binds; `is_fn` says whether a value makes a function there (`Scopes::makes_fn`),
    /// `from_call` what each name a declarator binds from a workspace call is (`bound_from_call`).
    pub(crate) fn names(&self, is_fn: &dyn Fn(&Expression<'_>) -> bool, from_call: &FromCall<'_>) -> Vec<Scoped> {
        match self {
            Self::Block(b) => lexical(is_fn, from_call, &b.body),
            Self::For(f) => match &f.init {
                Some(ForStatementInit::VariableDeclaration(d)) => block_declared(is_fn, from_call, d, &[], &|_| false),
                _ => Vec::new(),
            },
            Self::ForIn(ForInStatement { left, .. }) | Self::ForOf(ForOfStatement { left, .. }) => match left {
                ForStatementLeft::VariableDeclaration(d) => block_declared(is_fn, from_call, d, &[], &|_| false),
                _ => Vec::new(),
            },
            Self::Catch(c) => {
                c.param.iter().flat_map(|p| p.pattern.get_binding_identifiers()).map(|id| (id.name.to_string(), None, Kind::Data)).collect()
            }
            Self::Switch(s) => s.cases.iter().flat_map(|c| lexical(is_fn, from_call, &c.consequent)).collect(),
        }
    }
}

/// What each name a declarator binds from a workspace call is, when it is bound from one (`bound_from_call`).
pub(crate) type FromCall<'f> = dyn Fn(&VariableDeclarator<'_>) -> Option<Vec<(String, Kind)>> + 'f;

/// The names a block's own declarations bind (`let`, `const`, classes, functions). A `let` with no value is made a
/// function by a plain `=` of one in a later statement directly in the block (`let job; job = async () => …`); unlike
/// `Made` at a function's level, an assignment nested deeper in the block is not read for it.
fn lexical(is_fn: &dyn Fn(&Expression<'_>) -> bool, from_call: &FromCall<'_>, stmts: &[Statement<'_>]) -> Vec<Scoped> {
    stmts.iter().enumerate().fold(Vec::new(), |mut out, (i, st)| {
        let names: Vec<Scoped> = match st {
            Statement::VariableDeclaration(d) => {
                block_declared(is_fn, from_call, d, &out, &|name| assigns_fn(is_fn, stmts.get(i + 1..).unwrap_or_default(), name))
            }
            Statement::ClassDeclaration(c) => c.id.iter().map(|id| (id.name.to_string(), None, Kind::Data)).collect(),
            Statement::FunctionDeclaration(f) => f.id.iter().map(|id| (id.name.to_string(), None, Kind::Fn)).collect(),
            _ => Vec::new(),
        };
        out.extend(names);
        out
    })
}

/// Whether one of `stmts` is a plain `=` of a function to `name` (`job = () => …`).
fn assigns_fn(is_fn: &dyn Fn(&Expression<'_>) -> bool, stmts: &[Statement<'_>], name: &str) -> bool {
    stmts.iter().any(|st| {
        matches!(st, Statement::ExpressionStatement(e)
            if matches!(&e.expression, Expression::AssignmentExpression(a)
                if a.operator == AssignmentOperator::Assign
                    && matches!(&a.left, AssignmentTarget::AssignmentTargetIdentifier(id) if id.name == name)
                    && is_fn(&a.right)))
    })
}

/// What a `let` or `const` binds, for the block it is in; nothing for a `var`, the function's. A
/// name bound from a workspace call is what the callee returns (`from_call`), as in the body. An
/// alias of a name the block bound before it (`earlier`, then this declaration's) is what that name is. A binding
/// with no value is a function when `assigned` says a later statement assigns it one.
fn block_declared(
    is_fn: &dyn Fn(&Expression<'_>) -> bool,
    from_call: &FromCall<'_>,
    d: &VariableDeclaration<'_>,
    earlier: &[Scoped],
    assigned: &dyn Fn(&str) -> bool,
) -> Vec<Scoped> {
    if d.kind == VariableDeclarationKind::Var {
        return Vec::new();
    }
    let mut out: Vec<Scoped> = Vec::new();
    for v in &d.declarations {
        let t = match &v.id {
            BindingPattern::BindingIdentifier(_) => workspace::type_name(v.type_annotation.as_deref()),
            _ => None,
        };
        let bound = |n: &str| earlier.iter().chain(&out).rev().find(|(b, ..)| b == n).map(|(.., k)| *k);
        let made = |init: &Expression<'_>| match init.without_parentheses() {
            Expression::Identifier(id) => bound(id.name.as_str()).map_or_else(|| is_fn(init), |k| k == Kind::Fn),
            _ => is_fn(init),
        };
        let kinds: Vec<(String, Kind)> = match (&v.id, &v.init) {
            (BindingPattern::BindingIdentifier(id), Some(init)) if made(init) => vec![(id.name.to_string(), Kind::Fn)],
            (BindingPattern::BindingIdentifier(id), None) if assigned(&id.name) => vec![(id.name.to_string(), Kind::Fn)],
            _ => from_call(v)
                .unwrap_or_else(|| v.id.get_binding_identifiers().into_iter().map(|id| (id.name.to_string(), Kind::Data)).collect()),
        };
        out.extend(kinds.into_iter().map(|(n, k)| (n, t.clone(), k)));
    }
    out
}

/// The names functions are made under (`made_fns`), as a handler may name them.
#[derive(Clone, Default)]
pub(crate) struct MadeFns {
    /// Names a bare handler may be (`save`): a binding, a function declaration, an indexed function.
    pub(crate) names: BTreeSet<String>,
    /// Object keys that hold a function (`{ remove: () => … }`): only the last name of a member
    /// path (`handlers.remove`) may be one, since the walk reads a bare `remove` as unbound.
    pub(crate) keys: BTreeSet<String>,
    /// Names bound from a workspace call whose returns do not say whether they are a function
    /// (`return build()`): no handler discovery offers, none the check reports broken.
    pub(crate) maybe: BTreeSet<String>,
    /// Keys of an object a workspace call returns, bound whole (`const actions = useMarker()`), whose
    /// value cannot be read (`{ later: build() }`): `actions.later` is no handler discovery offers, none the check reports broken.
    pub(crate) maybe_keys: BTreeSet<String>,
    /// Where a declarator or an assignment of one body first gives each name its function, at its end: before it the
    /// walk reads the name as what it held (`let job; registerJob("x", job); job = …` hands nothing). A declared
    /// function is hoisted, so it has none. Not `extend`ed: another body's positions say nothing here.
    ready: BTreeMap<String, u32>,
    /// The names one body binds to React's `useCallback` of a function made under a name (`const stable =
    /// useCallback(install, [])`), each with that name: the walk's hook returns it, so calling or handing `stable`
    /// calls or hands `install`. Not `extend`ed either.
    kept: BTreeMap<String, String>,
}

impl MadeFns {
    /// A function's own body's, as `Scopes` read it once (`made_in`), and the file's top level's.
    fn of(scopes: &Scopes, top: &Self) -> Self {
        let mut made =
            Self { names: scopes.local_fns.clone(), keys: scopes.local_keys.clone(), maybe: scopes.local_maybe.clone(), ..Self::default() };
        made.extend(top);
        made
    }

    /// Whether a bare handler `n` names a function made here.
    pub(crate) fn named(&self, n: &str) -> bool {
        self.names.contains(n)
    }

    /// Whether a member path ending in `n` (`handlers.remove`) names a function made here.
    pub(crate) fn member(&self, n: &str) -> bool {
        self.names.contains(n) || self.keys.contains(n)
    }

    /// Whether a bare handler `n` is bound from a workspace call that may return a function.
    pub(crate) fn maybe(&self, n: &str) -> bool {
        self.maybe.contains(n)
    }

    /// Whether a member path ending in `n` may read a function from what a workspace call returned.
    pub(crate) fn maybe_member(&self, n: &str) -> bool {
        self.maybe_keys.contains(n)
    }

    fn extend(&mut self, other: &Self) {
        self.names.extend(other.names.iter().cloned());
        self.keys.extend(other.keys.iter().cloned());
        self.maybe.extend(other.maybe.iter().cloned());
        self.maybe_keys.extend(other.maybe_keys.iter().cloned());
    }
}

/// Names functions are made under; with `top`, outside any function's body only.
struct Made<'w, 'a> {
    ws: &'w Workspace<'a>,
    file: usize,
    out: MadeFns,
    /// Whether functions made in functions count: not for the top level alone, nor for one
    /// function's own body (`made_in`).
    deep: bool,
    /// Names bound where the visit is, which hide an imported `useCallback` (`is_fn`).
    hidden: &'w BTreeSet<String>,
    /// Whether a name bound from a workspace call is read from what the callee returns (`returned`).
    reads: bool,
    /// The names an assignment binds to what is no function (`save = props.onSave`, `job = null`), as `HeldPaths`
    /// reads assignments: the walk reads such a name as that value, so it is no handler, nor `maybe` one.
    /// Only outside the functions a `deep` visit enters, whose assignments bind their own names.
    rebound: BTreeSet<String>,
    /// How many functions deep a `deep` visit is.
    nested: usize,
}

impl<'w, 'a> Made<'w, 'a> {
    const fn new(ws: &'w Workspace<'a>, file: usize, out: MadeFns, deep: bool, hidden: &'w BTreeSet<String>, reads: bool) -> Self {
        Self { ws, file, out, deep, hidden, reads, rebound: BTreeSet::new(), nested: 0 }
    }

    /// What it found, less the names an assignment binds to what is no function, and those names.
    fn finish(self) -> (MadeFns, BTreeSet<String>) {
        let Self { mut out, rebound, .. } = self;
        out.names.retain(|n| !rebound.contains(n));
        out.maybe.retain(|n| !rebound.contains(n));
        (out, rebound)
    }
}

impl Made<'_, '_> {
    /// The function the workspace makes that `e` calls, awaited or not, with its file: what it returns
    /// may hold functions the walk runs (`const { mark } = useMarker()`, Rule 1.21). An outside
    /// package's call may return only data, and so may a name the function binds itself.
    fn callee(&self, e: &Expression<'_>) -> Option<(usize, &FnDef<'_>)> {
        called_fn(self.ws, self.file, &|n| self.hidden.contains(n), e)
    }

    /// Keeps `names` as functions, or as `maybe`, by what each is.
    fn bind(&mut self, names: impl IntoIterator<Item = (String, Kind)>) {
        for (n, kind) in names {
            match kind {
                Kind::Fn => {
                    self.out.names.insert(n);
                }
                Kind::Unknown => {
                    self.out.maybe.insert(n);
                }
                Kind::Data => {}
            }
        }
    }

    /// A function, or React's `useCallback` kept of one: made inline, or a function it is handed by a name that
    /// names one (`useCallback(save, [])`, `aliases_fn`), as the walk returns the hook's first argument.
    fn is_fn(&self, e: &Expression<'_>) -> bool {
        let imports = &self.ws.files.at(self.file).imports;
        let hidden = |n: &str| self.hidden.contains(n);
        is_fn(imports, &hidden, e)
            || matches!(e.get_inner_expression(), Expression::CallExpression(c)
                if is_use_callback(imports, &hidden, &c.callee)
                    && c.arguments.first().and_then(|a| a.as_expression()).is_some_and(|a| self.aliases_fn(a)))
    }

    /// The name `e` keeps when it is React's `useCallback` of a function made under one (`useCallback(install, [])`,
    /// `aliases_fn`).
    fn kept_name(&self, e: &Expression<'_>) -> Option<String> {
        let Expression::CallExpression(c) = e.get_inner_expression() else { return None };
        if !is_use_callback(&self.ws.files.at(self.file).imports, &|n| self.hidden.contains(n), &c.callee) {
            return None;
        }
        let kept = c.arguments.first().and_then(Argument::as_expression).filter(|a| self.aliases_fn(a))?;
        match kept.get_inner_expression() {
            Expression::Identifier(id) => Some(id.name.to_string()),
            _ => None,
        }
    }

    /// Whether `e` names a function: one made under that name earlier in the visit, or one of the
    /// file or the workspace that no name bound where the visit is hides. The walk reads an alias
    /// of it (`const onClick = save`) as that function's closure; an alias of a parameter or of
    /// other data stays data, and so does a name the visit has already seen rebound to data (`save = undefined`),
    /// which the walk reads as that data by then.
    fn aliases_fn(&self, e: &Expression<'_>) -> bool {
        // Behind a type-only wrapper too (`const onSave = save as () => void`), as the walk reads it.
        let Expression::Identifier(id) = e.get_inner_expression() else { return false };
        let n = id.name.as_str();
        if self.rebound.contains(n) {
            return false;
        }
        self.out.names.contains(n)
            || (!self.hidden.contains(n)
                && self.ws.resolve(self.file, n).is_some_and(|(f, name)| self.ws.files.at(f).fns.contains_key(&name)))
    }
}

/// The function the workspace makes that `e` calls, awaited or not, with its file (`Made::callee`):
/// not when a name `hidden` says is bound where it is called hides the import.
fn called_fn<'w, 'a>(
    ws: &'w Workspace<'a>,
    file: usize,
    hidden: &dyn Fn(&str) -> bool,
    e: &Expression<'_>,
) -> Option<(usize, &'w FnDef<'a>)> {
    // Behind type-only wrappers too (`useMarker() as Actions`, `(await useMarker())!`), as the walk evaluates them.
    let call = match e.get_inner_expression() {
        Expression::AwaitExpression(a) => a.argument.get_inner_expression(),
        e => e,
    };
    let Expression::CallExpression(c) = call else { return None };
    let Expression::Identifier(id) = c.callee.without_parentheses() else { return None };
    // A parameter or local of the function's name hides the import: the walk calls that.
    if hidden(id.name.as_str()) {
        return None;
    }
    let (f, name) = ws.resolve(file, id.name.as_str())?;
    ws.files.at(f).fns.get(&name).map(|def| (f, def))
}

/// What each name `pattern` binds from a callee's returns `r` is: the whole for a name, each key for an object pattern.
fn read_returns(pattern: &BindingPattern<'_>, r: &Returned) -> Vec<(String, Kind)> {
    match pattern {
        BindingPattern::BindingIdentifier(id) => vec![(id.name.to_string(), r.whole)],
        BindingPattern::ObjectPattern(o) => destructured(o, r),
        _ => Vec::new(),
    }
}

/// What each name `v` binds from a workspace call is, read from what the callee returns as the body's
/// bindings are (`Made`): a block's `const { mark } = useMarker()` too. None when `v` binds no call
/// of a workspace function (a name `hidden` says is bound where it is hides the import).
pub(crate) fn bound_from_call(
    ws: &Workspace<'_>,
    file: usize,
    hidden: &dyn Fn(&str) -> bool,
    v: &VariableDeclarator<'_>,
) -> Option<Vec<(String, Kind)>> {
    if !matches!(v.id, BindingPattern::BindingIdentifier(_) | BindingPattern::ObjectPattern(_)) {
        return None;
    }
    let (f, def) = called_fn(ws, file, hidden, v.init.as_ref()?)?;
    Some(read_returns(&v.id, &returned(ws, f, def)))
}

/// A function, or React's `useCallback` of one, as the walk reads the hook (`hook_name`): by the
/// name the file imports it under (`useCallback as useCb`), or as a member of an import from React
/// (`React.useCallback`). Another `useCallback` is any call (`hooks.useCallback`), and so is an
/// imported one a name `hidden` says is bound where it is called hides (`const useCallback = …`
/// inside the function). A type-only wrapper (`as`, `satisfies`, `!`) is what it wraps, as the walk reads it.
fn is_fn(imports: &HashMap<String, workspace::Import>, hidden: &dyn Fn(&str) -> bool, e: &Expression<'_>) -> bool {
    match e.get_inner_expression() {
        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => true,
        Expression::CallExpression(c) => {
            is_use_callback(imports, hidden, &c.callee)
                && c.arguments.first().and_then(|a| a.as_expression()).is_some_and(|a| is_fn(imports, hidden, a))
        }
        _ => false,
    }
}

/// React's `useCallback`, read as the walk's `hook_name` reads hooks (`workspace::react_hook`): a local
/// of the name hides the hook called by name only.
fn is_use_callback(imports: &HashMap<String, workspace::Import>, hidden: &dyn Fn(&str) -> bool, callee: &Expression<'_>) -> bool {
    workspace::react_hook(imports, hidden, callee).is_some_and(|h| h == "useCallback")
}

impl<'a> Visit<'a> for Made<'_, '_> {
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&it.id, &it.init)
            && (self.is_fn(init) || self.aliases_fn(init))
        {
            if let Some(k) = self.kept_name(init) {
                self.out.kept.insert(id.name.to_string(), k);
            }
            self.out.names.insert(id.name.to_string());
            self.out.ready.entry(id.name.to_string()).or_insert(it.span.end);
        } else if let Some(init) = &it.init
            && matches!(it.id, BindingPattern::BindingIdentifier(_) | BindingPattern::ObjectPattern(_))
            && let Some((file, def)) = self.callee(init)
        {
            // What the callee returns says which names are functions the walk runs.
            let bound: Vec<(String, Kind)> = if self.reads {
                let r = returned(self.ws, file, def);
                // Bound whole, its object's keys are read through the name (`actions.mark`, Rule 1.21).
                if matches!(it.id, BindingPattern::BindingIdentifier(_)) {
                    let keys: BTreeSet<&String> = r.objects.iter().flat_map(|(keys, _)| keys.keys()).collect();
                    for k in keys {
                        match r.key(k) {
                            Kind::Fn => self.out.keys.insert(k.clone()),
                            Kind::Unknown => self.out.maybe_keys.insert(k.clone()),
                            Kind::Data => false,
                        };
                    }
                }
                read_returns(&it.id, &r)
            } else {
                it.id.get_binding_identifiers().iter().map(|id| (id.name.to_string(), Kind::Unknown)).collect()
            };
            self.bind(bound);
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        if self.is_fn(&it.value)
            && let Some(k) = crate::flow::key_text(&it.key)
        {
            self.out.keys.insert(k);
        }
        walk::walk_object_property(self, it);
    }

    fn visit_statement(&mut self, it: &Statement<'a>) {
        if let Statement::FunctionDeclaration(func) = it
            && let Some(id) = &func.id
        {
            self.out.names.insert(id.name.to_string());
        }
        walk::walk_statement(self, it);
    }

    // An assignment of a function keeps the name one (`save = useCallback(…)`), and a plain `=` makes it one
    // (`let job; job = () => …`); any other binds it to data.
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if self.is_fn(&it.right) {
            if it.operator == AssignmentOperator::Assign
                && let AssignmentTarget::AssignmentTargetIdentifier(id) = &it.left
            {
                if let Some(k) = self.kept_name(&it.right) {
                    self.out.kept.insert(id.name.to_string(), k);
                }
                self.out.names.insert(id.name.to_string());
                self.out.ready.entry(id.name.to_string()).or_insert(it.span.end);
            }
            self.visit_expression(&it.right);
        } else {
            walk::walk_assignment_expression(self, it);
        }
    }

    fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
        if self.nested == 0 {
            rebind(&mut self.rebound, it);
        }
        walk::walk_simple_assignment_target(self, it);
    }

    // A shorthand destructuring assignment binds its name too (`({ save } = props)`).
    fn visit_assignment_target_property_identifier(&mut self, it: &AssignmentTargetPropertyIdentifier<'a>) {
        if self.nested == 0 {
            self.rebound.insert(it.binding.name.to_string());
        }
        walk::walk_assignment_target_property_identifier(self, it);
    }

    fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
        if self.deep {
            self.nested += 1;
            walk::walk_function_body(self, it);
            self.nested -= 1;
        }
    }

    /// So are a nested function's parameter defaults (`function reset(x = (save = null)) {}`), which run when it is called.
    fn visit_formal_parameters(&mut self, it: &FormalParameters<'a>) {
        if self.deep {
            self.nested += 1;
            walk::walk_formal_parameters(self, it);
            self.nested -= 1;
        }
    }

    /// An expression-bodied arrow's body is inside a function too.
    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        if self.deep {
            self.nested += 1;
            walk::walk_arrow_function_expression(self, it);
            self.nested -= 1;
        }
    }

    /// Nor a class it only declares: its fields run when it is made (`class Reset { field = (save = null) }`).
    fn visit_class_body(&mut self, it: &ClassBody<'a>) {
        if self.deep {
            self.nested += 1;
            walk::walk_class_body(self, it);
            self.nested -= 1;
        }
    }
}

/// What a returned value is, as the walk would call it: a function, data, or not known here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Fn,
    Data,
    Unknown,
}

impl Kind {
    /// One of several returns: a function on any path counts, then any not known.
    const fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::Fn, _) | (_, Self::Fn) => Self::Fn,
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            _ => Self::Data,
        }
    }
}

/// What one function's own returns are: as a whole, and the keys of each returned object (with
/// whether a return leaves other keys open: a spread, or no object literal).
struct Returned {
    whole: Kind,
    objects: Vec<(BTreeMap<String, Kind>, bool)>,
}

impl Returned {
    /// What key `k` of the returned value is.
    fn key(&self, k: &str) -> Kind {
        let each = self.objects.iter().map(|(keys, open)| keys.get(k).copied().unwrap_or(if *open { Kind::Unknown } else { Kind::Data }));
        each.reduce(Kind::or).unwrap_or(Kind::Data)
    }
}

/// What workspace function `def` of `file` returns from its own body (not a nested function's):
/// a function made there, one it makes under a name or the file's own, or data; a call's result or
/// a name it binds otherwise is not known here.
fn returned(ws: &Workspace<'_>, file: usize, def: &FnDef<'_>) -> Returned {
    struct Returns<'r> {
        is: &'r dyn Fn(&Expression<'_>) -> Kind,
        out: Returned,
        entered: bool,
    }
    impl Returns<'_> {
        fn add(&mut self, e: Option<&Expression<'_>>) {
            // A type-only wrapper (`{ … } as const`) returns what it wraps, as the walk evaluates it.
            let Some(e) = e.map(Expression::get_inner_expression) else {
                self.out.whole = self.out.whole.or(Kind::Data);
                self.out.objects.push((BTreeMap::new(), false));
                return;
            };
            self.out.whole = self.out.whole.or((self.is)(e));
            let object = if let Expression::ObjectExpression(o) = e {
                let mut keys = BTreeMap::new();
                let mut open = false;
                for p in &o.properties {
                    match p {
                        ObjectPropertyKind::ObjectProperty(p) => match crate::flow::key_text(&p.key) {
                            Some(k) => {
                                keys.insert(k, (self.is)(&p.value));
                            }
                            None => open = true,
                        },
                        ObjectPropertyKind::SpreadProperty(_) => open = true,
                    }
                }
                (keys, open)
            } else {
                (BTreeMap::new(), true)
            };
            self.out.objects.push(object);
        }
    }
    impl<'a> Visit<'a> for Returns<'_> {
        fn visit_return_statement(&mut self, it: &ReturnStatement<'a>) {
            self.add(it.argument.as_ref());
        }
        // Only the body asked about: a function made in it returns its own.
        fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
            if !self.entered {
                self.entered = true;
                walk::walk_function_body(self, it);
            }
        }
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    }
    let f = ws.files.at(file);
    let bound = bound_in(def, def_params(def));
    let hidden: BTreeSet<String> = bound.names.iter().cloned().chain(params_of(def_params(def))).collect();
    // The callee's own names are read without reading its callees again.
    let (made, _) = made_in_reading(ws, file, def, &bound.names, false);
    let own = indexed(f).names;
    let params: BTreeSet<String> = params_of(def_params(def)).into_iter().collect();
    let is = |e: &Expression<'_>| -> Kind { kind_of(&f.imports, &hidden, &params, &made, &own, e) };
    let mut r = Returns { is: &is, out: Returned { whole: Kind::Data, objects: Vec::new() }, entered: false };
    match def {
        FnDef::Func(func) => {
            if let Some(b) = &func.body {
                r.visit_function_body(b);
            }
        }
        FnDef::Arrow(a) => match &a.body {
            ArrowFunctionBody::FunctionBody(b) => r.visit_function_body(b),
            other => r.add(other.as_expression()),
        },
    }
    r.out
}

/// What expression `e`, returned by a function whose body binds `hidden`, whose parameters are
/// `params`, that makes `made` and whose file indexes `own`, is. A member of a parameter is data
/// (`props.onSave` forwarded); one whose key the function makes a function (`handlers.save`) is a
/// function; any other member is not known here.
fn kind_of(
    imports: &HashMap<String, workspace::Import>,
    hidden: &BTreeSet<String>,
    params: &BTreeSet<String>,
    made: &MadeFns,
    own: &BTreeSet<String>,
    e: &Expression<'_>,
) -> Kind {
    if is_fn(imports, &|n| hidden.contains(n), e) {
        return Kind::Fn;
    }
    match e.without_parentheses() {
        Expression::Identifier(id) => {
            let n = id.name.as_str();
            if made.named(n) || (!hidden.contains(n) && own.contains(n)) { Kind::Fn } else { Kind::Unknown }
        }
        Expression::ConditionalExpression(c) => {
            kind_of(imports, hidden, params, made, own, &c.consequent).or(kind_of(imports, hidden, params, made, own, &c.alternate))
        }
        member @ (Expression::StaticMemberExpression(_)
        | Expression::ComputedMemberExpression(_)
        | Expression::PrivateFieldExpression(_)) => {
            let mut root = member;
            while let Some(object) = match root {
                Expression::StaticMemberExpression(m) => Some(&m.object),
                Expression::ComputedMemberExpression(m) => Some(&m.object),
                Expression::PrivateFieldExpression(p) => Some(&p.object),
                _ => None,
            } {
                root = object.without_parentheses();
            }
            match (root, member) {
                (Expression::Identifier(id), _) if params.contains(id.name.as_str()) => Kind::Data,
                (_, Expression::StaticMemberExpression(m)) if made.member(m.property.name.as_str()) => Kind::Fn,
                _ => Kind::Unknown,
            }
        }
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::TemplateLiteral(_)
        | Expression::ObjectExpression(_)
        | Expression::ArrayExpression(_) => Kind::Data,
        _ => Kind::Unknown,
    }
}

/// What each name an object pattern binds from a returned value `r` is: `{ a, b: c }` binds `a`
/// from key `a` and `c` from key `b`. A nested pattern, a computed key or a rest is not known here.
fn destructured(o: &oxc_ast::ast::ObjectPattern<'_>, r: &Returned) -> Vec<(String, Kind)> {
    let mut out = Vec::new();
    for p in &o.properties {
        let key = crate::flow::key_text(&p.key);
        let (target, default) = match &p.value {
            BindingPattern::AssignmentPattern(a) => (&a.left, true),
            other => (other, false),
        };
        match (target, key) {
            (BindingPattern::BindingIdentifier(id), Some(k)) => {
                let kind = r.key(&k);
                // A default applies when the key is missing: not known here unless the key is a function.
                out.push((id.name.to_string(), if default && kind != Kind::Fn { Kind::Unknown } else { kind }));
            }
            (other, _) => out.extend(other.get_binding_identifiers().iter().map(|id| (id.name.to_string(), Kind::Unknown))),
        }
    }
    if let Some(rest) = &o.rest {
        out.extend(rest.argument.get_binding_identifiers().iter().map(|id| (id.name.to_string(), Kind::Unknown)));
    }
    out
}

/// Puts `n` in `set` when `held`, else takes it out: a name's state as it was around a block.
fn held_if(set: &mut BTreeSet<String>, n: &str, held: bool) {
    if held {
        set.insert(n.to_owned());
    } else {
        set.remove(n);
    }
}

/// The names a function's parameters bind: `(a, { b }, ...c)` binds a, b and c.
pub(crate) fn params_of(params: &FormalParameters<'_>) -> Vec<String> {
    let rest = params.rest.iter().map(|r| &r.rest.argument);
    params.items.iter().map(|p| &p.pattern).chain(rest).flat_map(|p| p.get_binding_identifiers()).map(|id| id.name.to_string()).collect()
}

/// Where something starts and ends in its file's text.
type Span = (u32, u32);

/// Registrations at the top level (Rule 6.15): only a named handler, its own entry, wherever the
/// call is (`export const task = cron.schedule(…, poll)`). Function bodies are each function's own.
/// Also the spans of the inline handlers they defer. `made` are the names the file makes functions under (`made_at_top`).
fn top_level(
    ws: &Workspace<'_>,
    index: usize,
    f: &workspace::File<'_>,
    program: &Program<'_>,
    made: &MadeFns,
) -> (Vec<(u32, u32, Suggestion)>, Vec<Span>) {
    let no_names = BTreeSet::new();
    let no_calls = BTreeMap::new();
    let mut top = Entries {
        ws,
        index,
        file: f,
        inside: None,
        made,
        scopes: Scopes::default(),
        called: &no_calls,
        order_at: None,
        hook_run: None,
        hook_order: None,
        held: &no_names,
        holder: None,
        own: 0,
        shadowed: Vec::new(),
        prop: None,
        out: Vec::new(),
        deferred: Vec::new(),
        covered: BTreeSet::new(),
        handed: BTreeSet::new(),
    };
    top.visit_program(program);
    (top.out, top.deferred)
}

/// The names a file exports declarations under: `export function f`, `export const f = …`, and
/// `default` for an anonymous `export default function () {}`, which is indexed as `default`.
fn declared_exports(program: &Program<'_>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for st in &program.body {
        match st {
            Statement::ExportDeclaration(e) => match &e.declaration {
                Declaration::FunctionDeclaration(func) => out.extend(func.id.as_ref().map(|id| id.name.to_string())),
                Declaration::VariableDeclaration(v) => out.extend(v.declarations.iter().filter_map(|d| match &d.id {
                    BindingPattern::BindingIdentifier(id) => Some(id.name.to_string()),
                    _ => None,
                })),
                _ => {}
            },
            Statement::ExportDefaultDeclaration(e) if matches!(&e.declaration, ExportDefaultDeclarationKind::FunctionDeclaration(func) if func.id.is_none()) =>
            {
                out.insert("default".to_owned());
            }
            _ => {}
        }
    }
    out
}

/// A file entry point (Rule 6.15): each function the file makes that is exported under names it
/// lists, titled by those names and the folders the pattern's last `**` stood for: `GET /users/[id]`,
/// or `GET, POST /teams` for `export { handle as GET, handle as POST }`, one use case since the
/// function is one. Only exports count, through `export { handler as GET }` to the function.
fn files(f: &workspace::File<'_>, program: &Program<'_>, points: &[EntryPoint]) -> Vec<(u32, Suggestion)> {
    let declared = declared_exports(program);
    let mut out = Vec::new();
    for p in points {
        let EntryPoint::File { files, exports, actor } = p else { continue };
        let Some(route) = crate::catalog::glob(files, &f.rel) else { continue };
        // Each local function, with the names it is exported under, in the entry point's order.
        let mut by_fn: Vec<(&String, u32, Vec<&str>)> = Vec::new();
        // A type-only export (`export type { handle as PUT }`) is no handler.
        for e in exports.iter().filter(|e| !f.type_exports.contains(*e)) {
            let local = f.exports.get(e).or_else(|| declared.get(e));
            let Some((name, def)) = local.and_then(|n| f.fns.get_key_value(n)) else { continue };
            match by_fn.iter_mut().find(|(n, ..)| *n == name) {
                Some((.., names)) => names.push(e),
                None => by_fn.push((name, def_span(def).0, vec![e])),
            }
        }
        for (name, start, names) in by_fn {
            let names = names.join(", ");
            out.push((
                start,
                Suggestion {
                    id: slug(&format!("{names} {route}")),
                    title: format!("{names} /{route}"),
                    entry: Entry { entry: format!("{}#{name}", f.rel), actor: actor.clone(), event: None, site: None },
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
    ws: &'f Workspace<'a>,
    /// `file`'s index in the workspace, which `Workspace::resolve` names it by.
    index: usize,
    file: &'f workspace::File<'a>,
    inside: Option<&'f str>,
    /// The names the registering function can name a handler by: made in it or at the file's top level (`made_near`).
    made: &'f MadeFns,
    /// What the registering function binds where the visit is, which hides the file's own, and
    /// the written types of its parameters and locals (`jobs: Jobs`).
    scopes: Scopes,
    /// The dotted callees its body calls outside the functions it makes (`called_in`), each where it is
    /// first called: a function it makes under one of them runs there (`run()`, `jobs.run()`).
    called: &'f BTreeMap<String, u32>,
    /// Where the function being visited is first called, when it is one the registering function makes
    /// and calls: what it registers is collected in that order (`push`), not where it is written.
    order_at: Option<u32>,
    /// `order_at` where the hook call `hook_run` names is written: its other arguments run there.
    hook_order: Option<u32>,
    /// Where the React hook call starts whose result the registering function calls (`const install =
    /// useCallback(…); install()`): the walk runs the function it keeps there, so it is read, not deferred.
    hook_run: Option<u32>,
    /// The dotted paths of functions its body's object literals hold (`held_in`: `handlers.save`).
    held: &'f BTreeSet<String>,
    /// The dotted name of the object literal being visited, when a name holds it (`const jobs = { … }`).
    holder: Option<String>,
    /// How many of `shadowed` are the registering function's own parameters.
    own: usize,
    /// Parameter names of the functions around the call, and the names those inside the
    /// registering function bind, which hide a function or an import of that name.
    shadowed: Vec<String>,
    /// Where the value of the object property being visited starts, and its key.
    prop: Option<(u32, String)>,
    /// Where each starts, the order the walk collects it in (where its registration call starts,
    /// a call encloses what its arguments register), and the suggestion, its id not yet made unique.
    out: Vec<(u32, u32, Suggestion)>,
    /// The spans of the inline handlers registrations defer (`cron.schedule(x, () => …)`), and of
    /// those React hooks and DOM elements' event props hold.
    deferred: Vec<Span>,
    /// The line and prop of each inline handler a component is handed for an entry-point prop
    /// (`<Widget onClick={() => …} />`): its line site runs that one, so an element's later on the line is not offered.
    covered: BTreeSet<(usize, String)>,
    /// The names of functions it makes that registrations were handed (`cron.schedule(x, later)`):
    /// the walk runs each later, as that registration's use case (`Routes` skips them).
    handed: BTreeSet<String>,
}

/// The dotted callees a function's body calls only before their root is given its value (`let run; run?.(); run = …`):
/// those calls run nothing (`Called::given`).
fn called_only_before(def: &FnDef<'_>) -> BTreeSet<String> {
    let mut c = Called::default();
    walk_own_body(&mut c, def);
    let Called { calls, given, .. } = c;
    calls
        .into_iter()
        .filter(|(path, at)| given.get(path_root(path)).is_some_and(|g| at.iter().all(|a| a <= g)))
        .map(|(path, _)| path)
        .collect()
}

/// The name a dotted path starts with (`jobs` of `jobs.run`).
fn path_root(path: &str) -> &str {
    path.split_once('.').map_or(path, |(root, _)| root)
}

/// The dotted callees a function's body calls (`run`, `jobs.run`), outside the functions it makes,
/// which may never run, each with where it is first called. A name the body gives a value twice
/// (`let run = …; run = …`) is none of them, nor is a path from it (`jobs.run` after `jobs = …` twice):
/// which definition a call runs is not read without a walk. A name a declarator or an assignment gives its value is
/// called only by a call after it (`let run; run?.(); run = …` calls nothing); a declared function is hoisted.
fn called_in(def: &FnDef<'_>) -> BTreeMap<String, u32> {
    let mut c = Called::default();
    walk_own_body(&mut c, def);
    let Called { calls, defined, declared, given } = c;
    calls
        .into_iter()
        .filter_map(|(path, at)| {
            let root = path_root(&path);
            let once = defined.get(root).is_none_or(|n| *n < 2) && declared.get(root).is_none_or(|n| *n < 2);
            let after = given.get(root).copied();
            let first = at.into_iter().find(|a| after.is_none_or(|g| *a > g))?;
            once.then_some((path, first))
        })
        .collect()
}

/// The functions a registering function makes under a name and hands a registration: each runs later, as that one's
/// use case, unless it also calls it (`run()`), so what it registers is not this entry's. Those a kept hook holds are
/// handed with it, through hooks of hooks (`cron.schedule(x, z)`, `z = useCallback(a, [])`, `a = useCallback(later, [])`).
fn handed_later(handed: &BTreeSet<String>, kept: &BTreeMap<String, String>, called: &BTreeMap<String, u32>) -> BTreeSet<String> {
    handed.iter().flat_map(|n| kept_chain(kept, n)).filter(|n| !called.contains_key(*n)).cloned().collect()
}

/// `calls` with, for each name a kept hook holds (`stable = useCallback(install, [])`), the functions it keeps, through
/// hooks of hooks: calling `stable()` runs `install` there, as the walk's hook returns it. Not past a name the body gives
/// a value twice (`given_twice`): which function the hook kept is not read without a walk.
fn through_kept(mut calls: BTreeMap<String, u32>, kept: &BTreeMap<String, String>, twice: &BTreeSet<String>) -> BTreeMap<String, u32> {
    let holders: Vec<(String, u32)> = kept.keys().filter_map(|h| calls.get(h).map(|at| (h.clone(), *at))).collect();
    for (holder, at) in holders {
        for inner in kept_chain(kept, &holder).into_iter().skip(1).take_while(|n| !twice.contains(*n)) {
            let first = calls.entry(inner.clone()).or_insert(at);
            *first = (*first).min(at);
        }
    }
    calls
}

/// `name`, then the function each kept hook in turn keeps (`z`, `a`, `install` for `z = useCallback(a)`,
/// `a = useCallback(install)`), until a name comes again.
fn kept_chain<'k>(kept: &'k BTreeMap<String, String>, name: &'k String) -> Vec<&'k String> {
    let mut chain = vec![name];
    while let Some(next) = chain.last().and_then(|n| kept.get(*n)).filter(|n| !chain.contains(n)) {
        chain.push(next);
    }
    chain
}

/// The names a function's body gives a value, or declares, twice or more, outside the functions it makes
/// (`Called::defined`, `Called::declared`): `called_in` follows none of them, and a block's `let run` is another binding
/// than the body's `const run`.
fn given_twice(def: &FnDef<'_>) -> BTreeSet<String> {
    let mut c = Called::default();
    walk_own_body(&mut c, def);
    c.defined.into_iter().chain(c.declared).filter(|(_, n)| *n > 1).map(|(name, _)| name).collect()
}

#[derive(Default)]
struct Called {
    /// Where each dotted callee is called, in the order the body is read.
    calls: BTreeMap<String, Vec<u32>>,
    /// Where a declarator or an assignment gives each name its value, at its end: its own value is read first
    /// (`run = useCallback(…, [run?.()])`). The first, if more than one.
    given: BTreeMap<String, u32>,
    /// How many times the body gives each name a value: a declarator's initializer, a function it declares, or an assignment.
    defined: BTreeMap<String, usize>,
    /// How many times the body declares each name, given a value there or not (`{ let run; run?.() }`): two bindings of
    /// one name are not told apart by spelling, while `let run; run = …` is still one.
    declared: BTreeMap<String, usize>,
}

impl<'a> Visit<'a> for Called {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Some((root, rest)) = callee_path(&it.callee) {
            self.calls.entry(std::iter::once(root).chain(rest).collect::<Vec<_>>().join(".")).or_default().push(it.span.start);
        }
        walk::walk_call_expression(self, it);
    }

    // Every name it binds, destructuring included (`const { run } = callbacks`).
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        for id in it.id.get_binding_identifiers() {
            *self.declared.entry(id.name.to_string()).or_default() += 1;
            if it.init.is_some() {
                self.give(&id.name, it.span.end);
            }
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        self.bind_target(&it.left, it.span.end);
        walk::walk_assignment_expression(self, it);
    }

    // A declared function gives its name a value too (`function run() {…}`, then `run = …`).
    fn visit_declaration(&mut self, it: &Declaration<'a>) {
        if let Declaration::FunctionDeclaration(f) = it
            && let Some(id) = &f.id
        {
            *self.defined.entry(id.name.to_string()).or_default() += 1;
        }
        walk::walk_declaration(self, it);
    }

    // A loop's or a catch's own binding is a value of its own too (`for (const run of callbacks) run()`).
    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.bind_head(&it.left, it.right.span().end);
        walk::walk_for_of_statement(self, it);
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        self.bind_head(&it.left, it.right.span().end);
        walk::walk_for_in_statement(self, it);
    }

    fn visit_catch_parameter(&mut self, it: &CatchParameter<'a>) {
        for id in it.pattern.get_binding_identifiers() {
            *self.defined.entry(id.name.to_string()).or_default() += 1;
        }
        walk::walk_catch_parameter(self, it);
    }

    fn visit_function_body(&mut self, _: &FunctionBody<'a>) {}

    // Nor its parameters' defaults (`function unused(x = install()) {}`), which run when it is called.
    fn visit_formal_parameters(&mut self, _: &FormalParameters<'a>) {}

    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}

    // A class's fields and methods run only when it is made or called, which a lookup does not follow (`task = install()`).
    fn visit_class_body(&mut self, _: &ClassBody<'a>) {}
}

impl Called {
    /// The names a loop head declares or assigns (`for (const run of …)`, `for (run of …)`, `for ([run] of …)`), each given a value
    /// of its own at `at`, after the value iterated (`for (run of [run?.()])` calls nothing).
    fn bind_head(&mut self, left: &ForStatementLeft<'_>, at: u32) {
        if let ForStatementLeft::VariableDeclaration(d) = left {
            for id in d.declarations.iter().flat_map(|v| v.id.get_binding_identifiers()) {
                *self.defined.entry(id.name.to_string()).or_default() += 1;
            }
        } else if let Some(target) = left.as_assignment_target() {
            self.bind_target(target, at);
        }
    }

    /// The names an assignment gives a value, destructuring included (`run = …`, `[run] = …`, `({ run } = …)`); a member is not a name.
    fn bind_target(&mut self, target: &AssignmentTarget<'_>, at: u32) {
        match target {
            AssignmentTarget::AssignmentTargetIdentifier(id) => self.give(&id.name, at),
            AssignmentTarget::ArrayAssignmentTarget(a) => {
                for element in a.elements.iter().flatten() {
                    self.bind_maybe_default(element, at);
                }
                if let Some(rest) = &a.rest {
                    self.bind_target(&rest.target, at);
                }
            }
            AssignmentTarget::ObjectAssignmentTarget(o) => {
                for property in &o.properties {
                    match property {
                        AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(p) => self.give(&p.binding.name, at),
                        AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => self.bind_maybe_default(&p.binding, at),
                    }
                }
                if let Some(rest) = &o.rest {
                    self.bind_target(&rest.target, at);
                }
            }
            _ => {}
        }
    }

    /// `name` is given a value at `at`, by a declarator or an assignment.
    fn give(&mut self, name: &str, at: u32) {
        *self.defined.entry(name.to_owned()).or_default() += 1;
        self.given.entry(name.to_owned()).or_insert(at);
    }

    fn bind_maybe_default(&mut self, element: &AssignmentTargetMaybeDefault<'_>, at: u32) {
        if let AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(d) = element {
            self.bind_target(&d.binding, at);
        } else if let Some(target) = element.as_assignment_target() {
            self.bind_target(target, at);
        }
    }
}

/// A callee's root name and the dotted names after it, calls in a chain skipped.
fn callee_path(e: &Expression<'_>) -> Option<(String, Vec<String>)> {
    match e.without_parentheses() {
        Expression::Identifier(id) => Some((id.name.to_string(), Vec::new())),
        Expression::ThisExpression(_) => Some(("this".to_owned(), Vec::new())),
        Expression::PrivateFieldExpression(m) => {
            let (root, mut rest) = callee_path(&m.object)?;
            rest.push(format!("#{}", m.field.name));
            Some((root, rest))
        }
        Expression::StaticMemberExpression(m) => {
            let (root, mut rest) = callee_path(&m.object)?;
            rest.push(m.property.name.to_string());
            Some((root, rest))
        }
        Expression::CallExpression(c) => callee_path(&c.callee),
        _ => None,
    }
}

/// The call entry point `callee` names (Rule 6.15), and the name that titles it: its last
/// dotted name, or for a default import called directly the name the file gives it. Discovery
/// and the walk both read a call by this, so the walk runs the handler discovery found: the
/// root is what it was imported from, `this.field` the module of the field's written type in
/// `class`, or for a root that is no import (a local, a parameter, a chain's first call) only a
/// `module = "*"` entry matches. `is_local` says a root is bound where the call is, which hides
/// an import of its name (`function f(cron) { cron.schedule(…) }`); `type_of` gives a root's
/// written type (`jobs: Jobs`), which names it as `this.field`'s does.
pub(crate) fn entry_point_of<'c>(
    ws: &'c Workspace<'_>,
    file: &workspace::File<'_>,
    class: Option<&str>,
    is_local: impl Fn(&str) -> bool,
    type_of: impl Fn(&str) -> Option<String>,
    callee: &Expression<'_>,
) -> Option<(&'c EntryPoint, String)> {
    entry_point_named(ws, catalog_name(ws, file, class, is_local, type_of, callee)?)
}

/// A callee as the catalog names it: its module (by the root's type, field type or import) and the dotted names
/// after it, with the root as written.
struct CatalogName {
    module: Option<String>,
    names: Vec<String>,
    root: String,
}

fn catalog_name(
    ws: &Workspace<'_>,
    file: &workspace::File<'_>,
    class: Option<&str>,
    is_local: impl Fn(&str) -> bool,
    type_of: impl Fn(&str) -> Option<String>,
    callee: &Expression<'_>,
) -> Option<CatalogName> {
    let (root, rest) = callee_path(callee)?;
    // `this.jobs.registerAfter(…)`, `jobs: Jobs`: named by the type, as the walk names it.
    let field_type = (root == "this")
        .then(|| class.and_then(|c| file.classes.get(c)).zip(rest.first()))
        .flatten()
        .and_then(|(c, field)| c.field_types.get(field))
        .map(|t| (t.clone(), 1));
    // A local alias reads as the type it names (`type Registry = Jobs`), as the walk's `ty_in` does.
    let typed = field_type.or_else(|| type_of(&root).map(|t| (t, 0))).map(|(t, skip)| (file.alias_target(&t), skip));
    let import = if is_local(&root) { None } else { file.imports.get(&root) };
    let (module, names): (Option<String>, Vec<String>) = match (typed, import) {
        (Some((t, skip)), _) => {
            let (module, t) = ws.type_name(file, &t);
            (Some(module).filter(|m| !m.is_empty()), std::iter::once(t).chain(rest.into_iter().skip(skip)).collect())
        }
        // `import registerJob from "@acme/jobs"; registerJob(…)`: the module's `default`.
        (None, Some(imp)) if imp.name == "default" && rest.is_empty() => (Some(imp.module.clone()), vec!["default".to_owned()]),
        (None, Some(imp)) if imp.name == "*" || imp.name == "default" => (Some(imp.module.clone()), rest),
        (None, Some(imp)) => (Some(imp.module.clone()), std::iter::once(imp.name.clone()).chain(rest).collect()),
        (None, None) => (None, std::iter::once(root.clone()).chain(rest).collect()),
    };
    Some(CatalogName { module, names, root })
}

/// The first catalog entry point a callee so named calls, and the name its suggestions are titled by.
fn entry_point_named<'c>(ws: &'c Workspace<'_>, CatalogName { module, names, root }: CatalogName) -> Option<(&'c EntryPoint, String)> {
    let path: Vec<&str> = names.iter().map(String::as_str).collect();
    let point = ws.catalog.entry_point.iter().find(|p| p.calls(module.as_deref(), &path))?;
    // A default import is titled by the name the file gives it.
    let last = if path == ["default"] { root } else { path.last().copied().unwrap_or_default().to_owned() };
    Some((point, last))
}

/// The argument at `i`, read as written and behind a type-only wrapper (`(() => job()) as Job`) as what it wraps: none
/// when a spread comes at or before it, since which argument lands at `i` is then not known (`registerJob(...names, job)`).
pub(crate) fn handler_arg<'x, 'a>(args: &'x [Argument<'a>], i: usize) -> Option<&'x Expression<'a>> {
    if args.iter().take(i + 1).any(|a| matches!(a, Argument::SpreadElement(_))) {
        return None;
    }
    args.get(i)?.as_expression().map(Expression::get_inner_expression)
}

impl<'a> Entries<'_, 'a> {
    /// Reads a registering function's body.
    fn visit_def(&mut self, def: &FnDef<'a>) {
        match def {
            FnDef::Func(func) => {
                if let Some(b) = &func.body {
                    self.visit_function_body(b);
                }
            }
            FnDef::Arrow(a) => self.visit_arrow_function_expression(a),
        }
    }

    fn text(&self, e: &Expression<'_>) -> Option<String> {
        match e.without_parentheses() {
            Expression::StringLiteral(s) => s.value.as_str().map(str::to_owned),
            Expression::Identifier(id) => Some(id.name.to_string()),
            Expression::StaticMemberExpression(m) => Some(self.file.source(m.span).to_owned()),
            _ => None,
        }
    }

    fn local(&self, name: &str) -> bool {
        self.scopes.local(name)
    }

    fn local_fn(&self, name: &str) -> Option<bool> {
        self.scopes.local_fn(name)
    }

    /// Whether a name the registering function gives its function by a declarator or an assignment has it by `at`
    /// (`MadeFns::ready`); a declared function is hoisted, and other names are not the body's to say.
    fn ready_at(&self, name: &str, at: u32) -> bool {
        self.scopes.ready.get(name).is_none_or(|r| *r <= at)
    }

    /// Whether `e` makes a function (`is_fn`), React's `useCallback` hidden where the visit binds the name.
    fn makes_fn(&self, e: &Expression<'_>) -> bool {
        self.scopes.makes_fn(&self.file.imports, &|n| self.shadowed.iter().any(|s| s == n), e)
    }

    /// The React hook `callee` calls, as the walk reads it, unless a name bound where the visit is hides it.
    fn react_hook(&self, callee: &Expression<'_>) -> Option<String> {
        workspace::react_hook(&self.file.imports, &|n| self.shadowed.iter().any(|s| s == n) || self.local(n), callee)
    }

    /// Where `e`, a value the registering function binds and calls, is React's `useCallback` keeping a function
    /// (`const install = useCallback(…); install()`, assigned or held in an object too): the walk runs it where it is called.
    fn called_hook(&self, e: &Expression<'_>, called: bool) -> Option<u32> {
        // Behind a type-only wrapper too (`useCallback(…) as () => void`), as `makes_fn` reads it.
        match e.get_inner_expression() {
            Expression::CallExpression(c) if called && self.react_hook(&c.callee).is_some_and(|h| h == "useCallback") => Some(c.span.start),
            _ => None,
        }
    }

    /// A function value nothing calls: its body is not read, but a hook call that makes it is, which defers its
    /// function and runs its other arguments while rendering (`useCallback(() => …, [cron.schedule(…)])`).
    fn visit_uncalled(&mut self, e: &Expression<'a>) {
        if let Expression::CallExpression(c) = e.get_inner_expression() {
            self.visit_call_expression(c);
        }
    }

    /// Reads `e`, or only makes it when it is a function (`visit_uncalled`).
    fn visit_maybe_made(&mut self, e: &Expression<'a>) {
        if self.makes_fn(e) {
            self.visit_uncalled(e);
        } else {
            self.visit_expression(e);
        }
    }

    /// Reads with `hook`, when there is one, as the hook call whose function runs (`hook_run`).
    fn hooked(&mut self, hook: Option<u32>, read: impl FnOnce(&mut Self)) {
        let was = self.hook_run;
        let was_order = self.hook_order;
        if hook.is_some() {
            self.hook_order = self.order_at;
        }
        self.hook_run = hook.or(was);
        read(self);
        self.hook_run = was;
        self.hook_order = was_order;
    }

    /// Whether `root` is read from a parameter where the visit is: one a block's binding does not hide (`Scopes::params_hidden`).
    fn read_from_param(&self, root: &str) -> bool {
        self.shadowed.get(self.scopes.params_hidden(root)..).unwrap_or_default().iter().any(|s| s == root)
    }

    /// Visits what a block binds in. Its names hide imports while its own functions are told apart
    /// (`const useCallback = …` in it).
    fn scope(&mut self, block: &Opens<'_, '_>, visit: impl FnOnce(&mut Self)) {
        let plain = self.scopes.enter(block.names(&|_| false, &|_| None), self.shadowed.len());
        let names = {
            let hidden = |n: &str| self.shadowed.iter().any(|s| s == n) || self.local(n);
            let made = |e: &Expression<'_>| self.makes_fn(e) || self.scopes.names_fn(self.ws, self.index, &|n| self.read_from_param(n), e);
            block.names(&made, &|v| bound_from_call(self.ws, self.index, &hidden, v))
        };
        self.scopes.leave(plain);
        let was = self.scopes.enter(names, self.shadowed.len());
        visit(self);
        self.scopes.leave(was);
    }

    /// Offers a suggestion, ordered where the function it is in is called when that is one the
    /// registering function makes and calls (`order_at`).
    fn push(&mut self, start: u32, order: u32, title: String, entry: Entry) {
        let at = format!("{}:{}", self.file.rel, line(self.file.text, start));
        self.out.push((start, self.order_at.unwrap_or(order), Suggestion { id: slug(&title), title, entry, at, package: None }));
    }

    /// Visits a function the registering function makes under `name` and calls: what it registers
    /// is in the order of its first call (`order_at`), unless it is inside one called earlier.
    fn called_at(&mut self, name: Option<&str>, visit: impl FnOnce(&mut Self)) {
        let was = self.order_at;
        self.order_at = was.or_else(|| name.and_then(|n| self.called.get(n).copied()));
        visit(self);
        self.order_at = was;
    }

    /// A callee as the catalog names it, read by the registering function's types and names.
    fn catalog_name(&self, callee: &Expression<'_>) -> Option<CatalogName> {
        let class = self.inside.and_then(|f| f.rsplit_once('.')).map(|(c, _)| c);
        let is_local = |root: &str| self.shadowed.iter().any(|s| s == root) || self.local(root);
        // A block's or a nested function's name of the root hides the registering function's type
        // for it; a nested function's parameter types are not read here.
        let params: Vec<(&str, Option<&str>)> = self.shadowed.iter().map(|s| (s.as_str(), None)).collect();
        let type_of = |root: &str| self.scopes.type_of(root, &params, self.own);
        catalog_name(self.ws, self.file, class, is_local, type_of, callee)
    }

    /// Whether a catalog `[[handler]]` entry takes the call's function arguments (`app.post(url, handler)`): the
    /// framework calls them later, and the walk only learns their parameters' types (`Run::typed_call`).
    fn handler_entry(&self, it: &CallExpression<'_>) -> bool {
        self.catalog_name(&it.callee).is_some_and(|CatalogName { module, names, .. }| {
            module.is_some_and(|m| self.ws.catalog.handler(&m, &names.join(".")).is_some_and(|h| h.option.is_none()))
        })
    }

    /// Offers the registration `it` is, when an entry point names it. Returns the argument of an
    /// inline handler it matched, offered or not: the walk runs that function later, as its own
    /// use case, so what it registers in turn is never met (Rule 6.15).
    fn call(&mut self, it: &CallExpression<'_>) -> Option<usize> {
        let Some((EntryPoint::Call { handler, title, actor, .. }, last)) =
            self.catalog_name(&it.callee).and_then(|n| entry_point_named(self.ws, n))
        else {
            return None;
        };
        // Not one a module-level assignment binds to what is no function (`job = null`): `made` leaves it out.
        let own = |name: &str| -> Option<String> {
            (self.file.fns.contains_key(name) && self.made.named(name)).then(|| format!("{}#{name}", self.file.rel))
        };
        // A parameter's name, unless a block nearer than it binds the name (`{ const job = … }`).
        let hidden = |name: &str| self.read_from_param(name);
        // The first listed argument that is a function: made there (`inline`), the file's
        // function by a name the registering function does not bind (`named_fn`), or for a
        // keyed site one it makes (`const run = async () => …`) unless a local that is no
        // function hides it (`made_fn`).
        let (index, inline, named_fn) = handler.indexes().iter().find_map(|&i| {
            let h = handler_arg(&it.arguments, i)?;
            let named_fn = match h {
                Expression::Identifier(id) if !hidden(id.name.as_str()) && !self.local(id.name.as_str()) => own(id.name.as_str()),
                _ => None,
            };
            let made_fn = matches!(h, Expression::Identifier(id) if !hidden(id.name.as_str())
                && self.ready_at(id.name.as_str(), it.span.start)
                && self.local_fn(id.name.as_str()).unwrap_or_else(|| self.made.named(id.name.as_str())));
            let inline = function_start(h);
            (inline.is_some() || named_fn.is_some() || made_fn).then_some((i, inline, named_fn))
        })?;
        // A name it makes (not the file's own function, an entry of its own) is deferred like an inline one.
        if let Some(Expression::Identifier(id)) = handler_arg(&it.arguments, index)
            && named_fn.is_none()
            && self.ready_at(id.name.as_str(), it.span.start)
            && self.local_fn(id.name.as_str()) == Some(true)
        {
            self.handed.insert(id.name.to_string());
        }
        let by_arg = title.and_then(|i| handler_arg(&it.arguments, i)).and_then(|a| self.text(a));
        let by_key = self.prop.as_ref().filter(|(at, _)| *at == it.span.start).map(|(_, k)| k.clone());
        let title = by_arg.or(by_key).map_or_else(|| last.clone(), |t| format!("{last} {t}"));
        let entry = |entry: String, site: Option<String>| Entry { entry, actor: actor.clone(), event: None, site };
        let rel = &self.file.rel;
        match self.inside {
            Some(f) => {
                // The key the walk names a site by: the first argument's text, when it is not the
                // handler and holds no space (`registerJob("rebuild-index", fn)`). Read as written, parentheses
                // aside, as `Run::call_key` reads it: behind a type-only wrapper (`'daily' as const`) it is none.
                let key = (index != 0)
                    .then(|| it.arguments.first().and_then(Argument::as_expression).and_then(|a| self.text(a.without_parentheses())))
                    .flatten()
                    .filter(|k| !k.is_empty() && !k.contains(char::is_whitespace));
                if let Some(k) = key {
                    self.push(
                        inline.unwrap_or(it.span.start),
                        it.span.start,
                        title,
                        entry(format!("{rel}#{f}"), Some(format!("{rel}:{k}"))),
                    );
                } else if let Some(start) = inline {
                    let site = format!("{rel}:{}", line(self.file.text, start));
                    self.push(start, it.span.start, title, entry(format!("{rel}#{f}"), Some(site)));
                } else if let Some(e) = named_fn {
                    self.push(it.span.start, it.span.start, title, entry(e, None));
                }
            }
            None => {
                if let Some(e) = named_fn {
                    self.push(it.span.start, it.span.start, title, entry(e, None));
                }
            }
        }
        inline.map(|_| index)
    }

    /// The actor of the entry point a DOM element's prop names, if one does (`Catalog::jsx_actor`).
    fn dom_actor(&self, prop: &str) -> Option<String> {
        self.ws.catalog.jsx_actor(prop).map(str::to_owned)
    }

    /// The line, prop and span of an inline function an entry-point prop holds, on any element: a
    /// line site matches it (`covered`).
    fn inline_handler(&self, item: &JSXAttributeItem<'_>) -> Option<(usize, String, Span)> {
        let JSXAttributeItem::Attribute(attr) = item else { return None };
        let (JSXAttributeName::Identifier(name), Some(JSXAttributeValue::ExpressionContainer(value))) = (&attr.name, &attr.value) else {
            return None;
        };
        // Behind a type-only wrapper too (`(() => …) as Handler`), as `dom` reads it.
        let e = value.expression.as_expression().map(Expression::get_inner_expression).filter(|e| function_start(e).is_some())?;
        self.dom_actor(name.name.as_str())?;
        Some((line(self.file.text, attr.span.start), name.name.to_string(), (e.span().start, e.span().end)))
    }

    /// Whether a DOM prop's value is a function the walk runs, read as it reads it: one the
    /// component makes or holds in an object it makes (`handlers.save`), the file's, or a workspace
    /// import's by its own name. An inline function is; other expressions are judged by `dom`.
    fn names_fn(&self, e: &Expression<'_>) -> bool {
        let shadowed = |n: &str| self.shadowed.iter().any(|s| s == n);
        match e.without_parentheses() {
            Expression::Identifier(id) => {
                let n = id.name.as_str();
                // The file's own names by `made` (not one a module-level assignment binds to data), and not a module-level
                // `let`, which the walk reads as a store; another file's by what it exports.
                let elsewhere = self.ws.resolve(self.index, n).is_some_and(|(fi, _)| fi != self.index);
                self.local_fn(n).unwrap_or_else(|| !shadowed(n) && ((self.made.named(n) && !self.file.stores.contains(n)) || elsewhere))
            }
            // Only a local's that an object literal it makes holds: the walk reads no method as a value (`this.save`),
            // nor a member of an import or of an object made at the top level (`handlers.save`).
            member @ Expression::StaticMemberExpression(_) => {
                let Some((root, rest)) = callee_path(member) else { return false };
                let path = std::iter::once(root.as_str()).chain(rest.iter().map(String::as_str)).collect::<Vec<_>>().join(".");
                self.local(&root) && self.held.contains(&path)
            }
            _ => true,
        }
    }

    fn dom(&mut self, it: &JSXOpeningElement<'_>) {
        let (Some(component), JSXElementName::Identifier(tag)) = (self.inside, &it.name) else { return };
        for item in &it.attributes {
            let JSXAttributeItem::Attribute(attr) = item else { continue };
            let JSXAttributeName::Identifier(name) = &attr.name else { continue };
            let prop = name.name.as_str();
            let Some(actor) = self.dom_actor(prop) else { continue };
            let Some(JSXAttributeValue::ExpressionContainer(value)) = &attr.value else { continue };
            let Some(raw) = value.expression.as_expression() else { continue };
            // Behind a type-only wrapper (`save as Handler`) a value is what it wraps, but the walk finds it by its line,
            // not its name (`flow::handler_name`).
            let e = raw.get_inner_expression();
            let wrapped = !std::ptr::eq(e, raw.without_parentheses());
            // Read from a parameter (a prop, `actions.remove`, or a nested function's): the caller's
            // function, which the walk does not run. A block's binding nearer the prop hides the
            // parameter in turn (`read_from_param`).
            if callee_path(e).is_some_and(|(root, _)| self.read_from_param(&root)) {
                continue;
            }
            // A name or member that holds no function the code makes (`undefined`, a package's `noop`,
            // `const remove = actions.remove`): data to the walk, which collects no handler from it.
            if !self.names_fn(e) {
                continue;
            }
            // Nor a name given its function only after the prop is read (`let save; <b onClick={save} />; save = …`).
            if let Expression::Identifier(id) = e
                && !self.ready_at(id.name.as_str(), attr.span.start)
            {
                continue;
            }
            // A function it makes under a name, or holds in an object it makes (`handlers.save`), runs on the event, as
            // that use case: `Routes` skips its body.
            match e {
                Expression::Identifier(id) if self.local_fn(id.name.as_str()) == Some(true) => {
                    self.handed.insert(id.name.to_string());
                }
                member @ Expression::StaticMemberExpression(_) => self
                    .handed
                    .extend(callee_path(member).map(|(root, rest)| std::iter::once(root).chain(rest).collect::<Vec<_>>().join("."))),
                _ => {}
            }
            let event = prop.strip_prefix("on").unwrap_or(prop).to_owned();
            let rel = &self.file.rel;
            // A name the file makes no function under is a prop or a value the component was
            // handed: whoever renders it makes the function, so the walk has nothing to run.
            // The last name of a member path may be an object's key (`handlers.remove`), as the walk reads it.
            let made_name = match e {
                Expression::Identifier(id) if self.made.named(id.name.as_str()) => Some(id.name.to_string()),
                Expression::StaticMemberExpression(m) if self.made.member(m.property.name.as_str()) => Some(m.property.name.to_string()),
                _ => None,
            };
            let (site, what) = match made_name {
                Some(name) if !wrapped => (format!("{rel}:{name}"), name),
                // An inline function, React's `useCallback` of one (`makes_fn`), or a name behind a type-only wrapper,
                // is found by its line.
                named if named.is_some() || self.makes_fn(e) => {
                    let at = line(self.file.text, attr.span.start);
                    // A component handed one for the prop earlier on the line: the line site runs that one.
                    if self.covered.contains(&(at, prop.to_owned())) {
                        continue;
                    }
                    (format!("{rel}:{at}"), named.unwrap_or_else(|| tag.name.to_string()))
                }
                _ => continue,
            };
            let title = format!("{component} {what} {event}");
            let entry = Entry { entry: format!("{rel}#{component}"), actor, event: Some(event), site: Some(site) };
            self.push(attr.span.start, attr.span.start, title, entry);
        }
    }
}

impl<'a> Visit<'a> for Entries<'_, 'a> {
    // A function's parameters hide what the file makes under their names, inside it.
    fn visit_expression(&mut self, it: &Expression<'a>) {
        // And so do the names its own body binds (`const cron = …`), inside it only, as a class expression's own name
        // does inside the class (`class cron { static task = cron.schedule(…) }` calls the class).
        let (params, bound) = match it {
            Expression::ArrowFunctionExpression(a) => (Some(&*a.params), bound_arrow(a).names),
            Expression::FunctionExpression(func) => (Some(&*func.params), func.body.as_deref().map(bound_body).unwrap_or_default().names),
            Expression::ClassExpression(class) => (None, class.id.iter().map(|id| id.name.to_string()).collect()),
            _ => (None, BTreeSet::new()),
        };
        let was = self.shadowed.len();
        self.shadowed.extend(params.map(params_of).unwrap_or_default());
        self.shadowed.extend(bound);
        walk::walk_expression(self, it);
        self.shadowed.truncate(was);
    }

    // As a bound one, a function the registering function returns is only made: the walk never runs
    // it (`return () => cron.schedule(…)`), nor one an arrow's body makes (`() => () => …`). A hook
    // call that makes it still runs its other arguments (`return useCallback(…, [cron.schedule(…)])`).
    fn visit_return_statement(&mut self, it: &ReturnStatement<'a>) {
        match &it.argument {
            Some(e) if self.inside.is_some() && self.makes_fn(e) => self.visit_uncalled(e),
            _ => walk::walk_return_statement(self, it),
        }
    }

    // At the top level an arrow's body is not read, as a function's is not (`visit_function_body`),
    // an expression body too (`const make = () => () => cron.schedule(…)`): `find` scans each
    // indexed function. Inside, one that only makes a function is only made.
    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        match it.get_expression() {
            _ if self.inside.is_none() => {}
            Some(e) if self.makes_fn(e) => self.visit_uncalled(e),
            _ => walk::walk_arrow_function_expression(self, it),
        }
    }

    fn visit_statement(&mut self, it: &Statement<'a>) {
        // A function the registering function declares runs only if it is called: what it
        // registers otherwise is not this entry's (the walk would not collect it).
        if self.inside.is_some()
            && let Statement::FunctionDeclaration(func) = it
            && !func.id.as_ref().is_some_and(|id| self.called.contains_key(id.name.as_str()))
        {
            return;
        }
        let was = self.shadowed.len();
        // Its parameters and the names its body binds hide the file's own inside it only.
        let called = if let Statement::FunctionDeclaration(func) = it {
            self.shadowed.extend(params_of(&func.params));
            self.shadowed.extend(func.body.as_deref().map(bound_body).unwrap_or_default().names);
            func.id.as_ref().map(|id| id.name.as_str()).filter(|_| self.inside.is_some())
        } else {
            None
        };
        self.called_at(called, |e| walk::walk_statement(e, it));
        self.shadowed.truncate(was);
    }

    // A class the registering function declares or returns is only made: the walk never runs its methods. At the top
    // level its static fields and blocks run as the module loads; instance fields only when it is constructed.
    fn visit_class_body(&mut self, it: &ClassBody<'a>) {
        if self.inside.is_some() {
            return;
        }
        for element in &it.body {
            match element {
                ClassElement::StaticBlock(b) => self.visit_static_block(b),
                ClassElement::PropertyDefinition(p) if p.r#static => {
                    if let Some(v) = &p.value {
                        self.visit_expression(v);
                    }
                }
                _ => {}
            }
        }
    }

    // A parameter's default, which the walk never evaluates (`function unused(x = cron.schedule(…))`), nor a
    // destructuring default (`const { run = () => cron.schedule(…) } = options`): only what it binds is read.
    fn visit_formal_parameters(&mut self, _: &FormalParameters<'a>) {}

    fn visit_assignment_pattern(&mut self, it: &AssignmentPattern<'a>) {
        self.visit_binding_pattern(&it.left);
    }

    // A function a unary operator only evaluates is only made inside the registering function (`void (() => …)`).
    fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
        if self.inside.is_some() {
            self.visit_maybe_made(&it.argument);
        } else {
            walk::walk_unary_expression(self, it);
        }
    }

    // At the top level, each function's body is its own (`find`'s scan of each function).
    fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
        if self.inside.is_some() {
            walk::walk_function_body(self, it);
        }
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        // A kept hook whose function runs where it is called: its other arguments run where it is written.
        if self.hook_run == Some(it.span.start) {
            self.visit_expression(&it.callee);
            for a in &it.arguments {
                if argument_fn_start(a).is_some() {
                    self.visit_argument(a);
                } else {
                    let was = std::mem::replace(&mut self.order_at, self.hook_order);
                    self.visit_argument(a);
                    self.order_at = was;
                }
            }
            return;
        }
        let fn_args =
            || -> Vec<usize> { it.arguments.iter().enumerate().filter(|(_, a)| argument_fn_start(a).is_some()).map(|(i, _)| i).collect() };
        // Whether the skipped functions are deferred for every walk too: a registration's and a hook's are, but a
        // catalog handler entry's (`app.post(url, async () => …)`) is the route itself, which `Routes` offers.
        let (skipped, deferred): (Vec<usize>, bool) = match self.call(it) {
            Some(handler) => (vec![handler], true),
            // A React hook's functions run when React calls them, which the walk does not (it makes
            // them only), except `useMemo`'s, which runs while rendering.
            // One whose result the registering function calls runs there (`hook_run`).
            None if self.hook_run != Some(it.span.start) && self.react_hook(&it.callee).is_some_and(|h| h != "useMemo") => {
                (fn_args(), true)
            }
            // A catalog handler entry's run when the framework calls them; the walk only learns their parameters'
            // types (`Run::typed_call`). Its options form's object value is a function the object holds, which
            // `visit_object_property` already leaves unrun.
            None if self.handler_entry(it) => (fn_args(), false),
            None => (Vec::new(), false),
        };
        if skipped.is_empty() {
            walk::walk_call_expression(self, it);
            return;
        }
        // A deferred inline function's body is skipped; the callee and other arguments are read.
        if deferred {
            for a in skipped.iter().filter_map(|&i| it.arguments.get(i)) {
                self.deferred.push((a.span().start, a.span().end));
            }
        }
        self.visit_expression(&it.callee);
        if let Some(t) = &it.type_arguments {
            self.visit_ts_type_parameter_instantiation(t);
        }
        for (i, a) in it.arguments.iter().enumerate() {
            if !skipped.contains(&i) {
                self.visit_argument(a);
            }
        }
    }

    // A block's names, a loop head's and a `catch`'s hide the file's own inside it only.
    fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
        self.scope(&Opens::Block(it), |e| walk::walk_block_statement(e, it));
    }

    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        self.scope(&Opens::For(it), |e| walk::walk_for_statement(e, it));
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        self.scope(&Opens::ForIn(it), |e| walk::walk_for_in_statement(e, it));
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.scope(&Opens::ForOf(it), |e| walk::walk_for_of_statement(e, it));
    }

    fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
        self.scope(&Opens::Catch(it), |e| walk::walk_catch_clause(e, it));
    }

    fn visit_switch_statement(&mut self, it: &SwitchStatement<'a>) {
        self.scope(&Opens::Switch(it), |e| walk::walk_switch_statement(e, it));
    }

    // A function an array holds inside the registering function is only made, as the walk reads it
    // (`const pending = [() => …]`); its other elements, a hook's dependencies included, are read.
    fn visit_array_expression(&mut self, it: &ArrayExpression<'a>) {
        if self.inside.is_none() {
            return walk::walk_array_expression(self, it);
        }
        for element in &it.elements {
            match element.as_expression() {
                Some(e) if self.makes_fn(e) => self.visit_uncalled(e),
                _ => self.visit_array_expression_element(element),
            }
        }
    }

    // A function a choice or a logical operand gives inside the registering function is only made: the walk makes the
    // choice one new value (`const pending = on ? () => … : () => {}`), never running either. The test is read.
    fn visit_conditional_expression(&mut self, it: &ConditionalExpression<'a>) {
        if self.inside.is_none() {
            return walk::walk_conditional_expression(self, it);
        }
        self.visit_expression(&it.test);
        self.visit_maybe_made(&it.consequent);
        self.visit_maybe_made(&it.alternate);
    }

    fn visit_logical_expression(&mut self, it: &LogicalExpression<'a>) {
        if self.inside.is_none() {
            return walk::walk_logical_expression(self, it);
        }
        self.visit_maybe_made(&it.left);
        self.visit_maybe_made(&it.right);
    }

    // As a declared one, a function bound to a name (`const start = () => …`, or kept by
    // `useCallback`) inside the registering function; functions handed to calls are still read.
    // One it calls by that name runs (`run()`).
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        let name = match &it.id {
            BindingPattern::BindingIdentifier(id) => Some(id.name.to_string()),
            _ => None,
        };
        let bound_fn = it.init.as_ref().is_some_and(|e| self.makes_fn(e));
        if self.inside.is_some() && bound_fn && !name.as_ref().is_some_and(|n| self.called.contains_key(n)) {
            if let Some(init) = &it.init {
                self.visit_uncalled(init);
            }
            return;
        }
        let called = name.clone().filter(|_| self.inside.is_some() && bound_fn);
        let object = it.init.as_ref().is_some_and(|e| matches!(e.get_inner_expression(), Expression::ObjectExpression(_)));
        let was = std::mem::replace(&mut self.holder, name.filter(|_| object));
        let hook = it.init.as_ref().and_then(|e| self.called_hook(e, called.is_some()));
        self.hooked(hook, |e| e.called_at(called.as_deref(), |e| walk::walk_variable_declarator(e, it)));
        self.holder = was;
    }

    // As a bound one, a function an assignment makes inside the registering function runs only if a plain `=`
    // gives it a name the function calls (`start = () => …`, then `start()`), as in the walk; otherwise
    // (`jobs.run = …`, `run ||= …`, or never called) only the target is read.
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if self.inside.is_none() || !self.makes_fn(&it.right) {
            walk::walk_assignment_expression(self, it);
            return;
        }
        let name = match (&it.left, it.operator) {
            (AssignmentTarget::AssignmentTargetIdentifier(id), AssignmentOperator::Assign) => Some(id.name.as_str()),
            _ => None,
        };
        if let Some(n) = name.filter(|n| self.called.contains_key(*n)) {
            let hook = self.called_hook(&it.right, true);
            self.hooked(hook, |e| e.called_at(Some(n), |e| walk::walk_assignment_expression(e, it)));
        } else {
            self.visit_assignment_target(&it.left);
            self.visit_uncalled(&it.right);
        }
    }

    // A function an object property holds is only made where the object is, even one handed to a
    // call (`register({ run: () => … })`): the walk does not run it there, unless the registering
    // function calls it through the name that holds the object (`jobs.run()`).
    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        let key = crate::flow::key_text(&it.key);
        let path = self.holder.as_ref().zip(key.as_ref()).map(|(h, k)| format!("{h}.{k}"));
        let bound_fn = self.inside.is_some() && self.makes_fn(&it.value);
        if bound_fn && !path.as_ref().is_some_and(|p| self.called.contains_key(p)) {
            self.visit_uncalled(&it.value);
            return;
        }
        let called = path.clone().filter(|_| bound_fn);
        let object = matches!(it.value.without_parentheses(), Expression::ObjectExpression(_));
        let was_holder = std::mem::replace(&mut self.holder, path.filter(|_| object));
        let was = self.prop.take();
        self.prop = key.map(|k| (it.value.span().start, k));
        let hook = self.called_hook(&it.value, called.is_some());
        self.hooked(hook, |e| e.called_at(called.as_deref(), |e| walk::walk_object_property(e, it)));
        self.prop = was;
        self.holder = was_holder;
    }

    // An inline function a DOM element's event prop holds runs on its event only, which no
    // other entry's site wants: what it registers is not read. A component's props are, since
    // the walk may call them (`<Job onDone={() => …} />`).
    fn visit_jsx_opening_element(&mut self, it: &JSXOpeningElement<'a>) {
        self.dom(it);
        if !matches!(it.name, JSXElementName::Identifier(_)) {
            let held: Vec<_> = it.attributes.iter().filter_map(|i| self.inline_handler(i)).map(|(at, prop, _)| (at, prop)).collect();
            self.covered.extend(held);
            walk::walk_jsx_opening_element(self, it);
            return;
        }
        self.visit_jsx_element_name(&it.name);
        if let Some(t) = &it.type_arguments {
            self.visit_ts_type_parameter_instantiation(t);
        }
        for item in &it.attributes {
            // What it registers runs on the event, later: a route or stage event in it is not offered either.
            if let Some((.., span)) = self.inline_handler(item) {
                self.deferred.push(span);
                continue;
            }
            self.visit_jsx_attribute_item(item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::slug;
    use crate::catalog::Catalog;
    use std::path::Path;

    /// The schedules suggested for `files`, with `catalog` beside the built-in entries: title and site.
    fn schedules(files: &[(&str, &str)], catalog: &str) -> Vec<String> {
        let sources = crate::workspace::Sources::from_files(
            Path::new("/src"),
            files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect(),
        );
        let catalog = Catalog::builtin().with(Catalog::parse(catalog).unwrap());
        let allocs: Vec<oxc_allocator::Allocator> = sources.texts.iter().map(|_| oxc_allocator::Allocator::default()).collect();
        let mut broken = Vec::new();
        let programs = crate::workspace::parse(&sources, &allocs, &mut broken);
        let ws = crate::workspace::Workspace::index(&sources, &programs, &catalog);
        super::find(&ws, &programs)
            .into_iter()
            .filter(|s| s.entry.actor == "Scheduler")
            .map(|s| format!("{} | {}", s.title, s.entry.site.unwrap_or_default()))
            .collect()
    }

    /// Only the options' own keys say they repeat: `{ metadata: { repeat } }` does not, nor
    /// does a `repeat` the helper makes and does not return.
    #[test]
    fn a_nested_repeat_is_not_a_schedule() {
        let main = "import { Queue } from \"bullmq\";\nimport { nested, unused, top, arrow } from \"./options\";\n\
                    export function a() { const q = new Queue(\"a\"); q.add(\"x\", {}, { metadata: { repeat: 1 } }); }\n\
                    export function b() { const q = new Queue(\"b\"); q.add(\"x\", {}, nested()); }\n\
                    export function c() { const q = new Queue(\"c\"); q.add(\"x\", {}, unused()); }\n\
                    export function d() { const q = new Queue(\"d\"); q.add(\"x\", {}, top()); }\n\
                    export function e() { const q = new Queue(\"e\"); q.add(\"x\", {}, arrow()); }\n";
        let options = "export function nested() { return { metadata: { repeat: 1 } }; }\n\
                       export function unused() { const repeat = { repeat: 1 }; return { jobId: \"x\" }; }\n\
                       export function top() { return { repeat: 1, jobId: \"x\" }; }\n\
                       export const arrow = () => ({ repeat: 1 });\n";
        assert_eq!(
            schedules(&[("main.ts", main), ("options.ts", options)], ""),
            ["d schedule | main.ts:d:schedule", "e schedule | main.ts:e:schedule"]
        );
    }

    /// A client made in a function that does not run here does not rename the one made around it.
    #[test]
    fn a_nested_client_does_not_hide_the_outer_one() {
        let main = "import { Queue } from \"bullmq\";\n\
                    export function main() {\n  const q = new Queue(\"a\");\n  function later() { const q = new Queue(\"b\"); return q; }\n  \
                    q.add(\"x\", {}, { repeat: { every: 1 } });\n}\n";
        assert_eq!(schedules(&[("main.ts", main)], ""), ["a schedule | main.ts:a:schedule"]);
    }

    /// A parameter hides a client of its name made around it: `later(q)`'s `q` is what it is
    /// handed, which the walk binds to the argument, in an arrow's expression body too.
    #[test]
    fn a_parameter_hides_the_client_around_it() {
        let main = |later: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\ninterface Other {{ add(a: string, b: object, c: object): void }}\n\
                 export function main(other: Other) {{\n  const q = new Queue(\"a\");\n  {later}\n  later(other);\n}}\n"
            )
        };
        let block = main("function later(q: Other) { q.add(\"x\", {}, { repeat: { every: 1 } }); }");
        assert!(schedules(&[("main.ts", &block)], "").is_empty(), "{block}");
        let arrow = main("const later = (q: Other) => q.add(\"x\", {}, { repeat: { every: 1 } });");
        assert!(schedules(&[("main.ts", &arrow)], "").is_empty(), "{arrow}");
    }

    /// Two repeatable adds to one queue in one function are one use case: the entry and site
    /// they share, where the first add is.
    #[test]
    fn two_adds_to_one_queue_in_one_function_are_one_schedule() {
        let main = "import { Queue } from \"bullmq\";\n\
                    export function main() {\n  const q = new Queue(\"a\");\n  \
                    q.add(\"x\", {}, { repeat: { every: 1 } });\n  q.add(\"y\", {}, { repeat: { every: 2 } });\n}\n";
        assert_eq!(schedules(&[("main.ts", main)], ""), ["a schedule | main.ts:a:schedule"]);
    }

    /// A schedule's add runs in a nested function only when the function holding it calls that
    /// one by name; a callback handed inline runs where it is handed (Rule 1.17).
    #[test]
    fn an_add_in_an_uncalled_nested_function_is_no_schedule() {
        let main = |call: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\n\
                 export function main() {{\n  const q = new Queue(\"a\");\n  \
                 function later() {{ q.add(\"x\", {{}}, {{ repeat: {{ every: 1 }} }}); }}\n  {call}\n}}\n"
            )
        };
        assert!(schedules(&[("main.ts", &main(""))], "").is_empty());
        assert_eq!(schedules(&[("main.ts", &main("later();"))], ""), ["a schedule | main.ts:a:schedule"]);
        // Called only by a nested function nothing calls, `later` does not run either; called by
        // one that runs, it does.
        assert!(schedules(&[("main.ts", &main("function unused() { later(); }"))], "").is_empty());
        assert_eq!(schedules(&[("main.ts", &main("function a() { later(); }\n  a();"))], ""), ["a schedule | main.ts:a:schedule"]);
        let arrow = "import { Queue } from \"bullmq\";\n\
                     export function main() {\n  const q = new Queue(\"a\");\n  \
                     const later = () => q.add(\"x\", {}, { repeat: { every: 1 } });\n}\n";
        assert!(schedules(&[("main.ts", arrow)], "").is_empty());
        let inline = "import { Queue } from \"bullmq\";\n\
                      export function main() {\n  const q = new Queue(\"a\");\n  \
                      [1].forEach(() => q.add(\"x\", {}, { repeat: { every: 1 } }));\n}\n";
        assert_eq!(schedules(&[("main.ts", inline)], ""), ["a schedule | main.ts:a:schedule"]);
    }

    /// A client class imported by default is named by its local name, as the walk names it
    /// (`Run::outside_class`).
    #[test]
    fn a_default_imported_client_class_makes_a_schedule() {
        let catalog = "[[sink]]\nmodule = \"@acme/jobs\"\nfunction = \"Jobs.add\"\nactor = \"Queue\"\npayload = 1\nrepeat_arg = 2\n";
        let main = "import Jobs from \"@acme/jobs\";\n\
                    export function main() { const q = new Jobs(\"reports\"); q.add(\"x\", {}, { repeat: { every: 1 } }); }\n";
        assert_eq!(schedules(&[("main.ts", main)], catalog), ["reports schedule | main.ts:reports:schedule"]);
    }

    /// A sink with an options argument and no actor has no Scheduler use case: the walk keeps
    /// schedules only for sinks that name their actor.
    #[test]
    fn a_schedule_sink_without_an_actor_is_no_schedule() {
        let catalog = "[[sink]]\nmodule = \"@acme/jobs\"\nfunction = \"Jobs.add\"\npayload = 0\nrepeat_arg = 1\n";
        let main = "import { Jobs } from \"@acme/jobs\";\n\
                    export function main() { const j = new Jobs(\"mail\"); j.add({}, { repeat: 1 }); }\n";
        assert!(schedules(&[("main.ts", main)], catalog).is_empty());
    }

    /// Finding use cases reads `useCallback` as the walk's `hook_name` does, so a function it says
    /// a name makes is one the walk returns: parentheses around the callee hide the hook from both,
    /// and a member of any import from React is the hook (Rule 7.2).
    #[test]
    fn use_callback_is_read_as_the_walk_reads_hooks() {
        use oxc_ast::ast::{Expression, Statement};
        use oxc_span::GetSpan;
        let main = "import React, { useCallback, useCallback as useCb, useState } from \"react\";\n\
                    import * as R from \"react\";\nimport { useCallback as other } from \"./hooks\";\n\
                    useCallback(f); useCb(f); React.useCallback(f); R.useCallback(f); useState.useCallback(f);\n\
                    (useCallback)(f); (React.useCallback)(f); other(f); hooks.useCallback(f);\n";
        let sources = crate::workspace::Sources::from_files(Path::new("/src"), vec![("main.ts".to_owned(), main.to_owned())]);
        let allocs: Vec<oxc_allocator::Allocator> = sources.texts.iter().map(|_| oxc_allocator::Allocator::default()).collect();
        let mut broken = Vec::new();
        let programs = crate::workspace::parse(&sources, &allocs, &mut broken);
        let catalog = Catalog::builtin();
        let ws = crate::workspace::Workspace::index(&sources, &programs, &catalog);
        let imports = &ws.files.at(0).imports;
        let read: Vec<(Option<&str>, bool, bool)> = programs[0]
            .body
            .iter()
            .filter_map(|s| match s {
                Statement::ExpressionStatement(e) => match &e.expression {
                    Expression::CallExpression(c) => Some(&c.callee),
                    _ => None,
                },
                _ => None,
            })
            .map(|callee| {
                let walk = crate::workspace::react_hook(imports, &|_| false, callee).is_some_and(|h| h == "useCallback");
                (
                    main.get(callee.span().start as usize..callee.span().end as usize),
                    super::is_use_callback(imports, &|_| false, callee),
                    walk,
                )
            })
            .collect();
        let expected = [
            ("useCallback", true),
            ("useCb", true),
            ("React.useCallback", true),
            ("R.useCallback", true),
            ("useState.useCallback", true),
            ("(useCallback)", false),
            ("(React.useCallback)", false),
            ("other", false),
            ("hooks.useCallback", false),
        ];
        let expected: Vec<(Option<&str>, bool, bool)> = expected.iter().map(|&(c, b)| (Some(c), b, b)).collect();
        assert_eq!(read, expected);
    }

    /// A function made in an arrow's expression body is not made at the top level: another
    /// component's `onClick={open}` names nothing it can run.
    #[test]
    fn a_function_an_arrow_returns_is_not_made_at_the_top_level() {
        let main = "export const makeHandlers = () => ({ open: () => \"opened\" });\n\
                    export function Other() {\n  return <button onClick={open}>x</button>;\n}\n";
        let sources = crate::workspace::Sources::from_files(Path::new("/src"), vec![("main.tsx".to_owned(), main.to_owned())]);
        let catalog = Catalog::builtin();
        let allocs: Vec<oxc_allocator::Allocator> = sources.texts.iter().map(|_| oxc_allocator::Allocator::default()).collect();
        let mut broken = Vec::new();
        let programs = crate::workspace::parse(&sources, &allocs, &mut broken);
        let ws = crate::workspace::Workspace::index(&sources, &programs, &catalog);
        let found: Vec<String> = super::find(&ws, &programs).into_iter().map(|s| s.id).collect();
        assert!(found.is_empty(), "{found:?}");
        let e = crate::Entry {
            entry: "main.tsx#Other".into(),
            actor: "User".into(),
            event: Some("Click".into()),
            site: Some("main.tsx:open".into()),
        };
        let h = crate::check::check_sources(&sources, &[("open".to_owned(), e)], &catalog);
        assert!(h[0].problem.is_some(), "{h:?}");
    }

    /// How the use case `main.ts#main` at `site` checks: its problem, if any.
    fn site_problem(main: &str, site: &str) -> Option<String> {
        let sources = crate::workspace::Sources::from_files(Path::new("/src"), vec![("main.ts".to_owned(), main.to_owned())]);
        let e = crate::Entry { entry: "main.ts#main".into(), actor: "Scheduler".into(), event: None, site: Some(site.into()) };
        crate::check::check_sources(&sources, &[("s".to_owned(), e)], &Catalog::builtin()).remove(0).problem
    }

    /// A block's own `const` hides the options and the client of its name only until it ends: the
    /// add after it repeats, on the queue made around it.
    #[test]
    fn a_block_hides_options_and_clients_only_inside_it() {
        let main = "import { Queue } from \"bullmq\";\n\
                    export async function main() {\n  const q = new Queue(\"alpha\");\n  const opts = { repeat: { every: 1 } };\n  \
                    {\n    const opts = {};\n    const q = new Queue(\"beta\");\n  }\n  await q.add(\"tick\", {}, opts);\n}\n";
        assert_eq!(schedules(&[("main.ts", main)], ""), ["alpha schedule | main.ts:alpha:schedule"]);
        assert_eq!(site_problem(main, "main.ts:alpha:schedule"), None);
    }

    /// A client assigned again may be either queue, as the lookup does not follow control flow:
    /// its add names none, and a site on the new queue is unsettled, not broken. An assignment in
    /// a block counts after it, and so does one by destructuring.
    #[test]
    fn a_client_assigned_again_names_no_queue() {
        let plain = "import { Queue } from \"bullmq\";\n\
                     export async function main() {\n  let q = new Queue(\"alpha\");\n  q = new Queue(\"beta\");\n  \
                     await q.add(\"tick\", {}, { repeat: { every: 1 } });\n}\n";
        let in_block = "import { Queue } from \"bullmq\";\n\
                        export async function main(x: boolean) {\n  let q = new Queue(\"alpha\");\n  if (x) {\n    q = new Queue(\"beta\");\n  }\n  \
                        await q.add(\"tick\", {}, { repeat: { every: 1 } });\n}\n";
        let destructured = "import { Queue } from \"bullmq\";\n\
                            export async function main() {\n  let q = new Queue(\"alpha\");\n  [q] = [new Queue(\"beta\")];\n  \
                            await q.add(\"tick\", {}, { repeat: { every: 1 } });\n}\n";
        let shorthand = "import { Queue } from \"bullmq\";\n\
                         export async function main() {\n  let q = new Queue(\"alpha\");\n  ({ q } = { q: new Queue(\"beta\") });\n  \
                         await q.add(\"tick\", {}, { repeat: { every: 1 } });\n}\n";
        for main in [plain, in_block, destructured, shorthand] {
            assert_eq!(schedules(&[("main.ts", main)], ""), Vec::<String>::new(), "{main}");
            assert_eq!(site_problem(main, "main.ts:beta:schedule"), None, "{main}");
        }
    }

    /// Every sink with the method is tried, each with its own options argument, and only on a
    /// client its module makes: a `Set`'s add is no schedule.
    #[test]
    fn each_add_sink_is_tried_on_its_own_clients() {
        let catalog = "[[sink]]\nmodule = \"@acme/jobs\"\nfunction = \"Jobs.add\"\npayload = 0\nactor = \"Queue\"\nrepeat_arg = 1\n";
        let main = "import { Jobs } from \"@acme/jobs\";\n\
                    export function main() { const j = new Jobs(\"mail\"); j.add({}, { repeat: 1 }); }\n\
                    export function other() { const set = new Set(\"ab\"); set.add(\"x\", {}, { repeat: 1 }); }\n";
        assert_eq!(schedules(&[("main.ts", main)], catalog), ["mail schedule | main.ts:mail:schedule"]);
    }

    /// A sink that names its queue by an argument (`target_arg`) schedules to that queue, not to
    /// the one its client was made for, as the walk names it: the site checks healthy and runs.
    #[test]
    fn a_schedule_names_its_queue_by_the_target_argument() {
        let catalog = "[[sink]]\nmodule = \"@acme/jobs\"\nfunction = \"Jobs.add\"\npayload = 1\nactor = \"Queue\"\n\
                       target_arg = 0\nrepeat_arg = 2\n";
        let main = "import { Jobs } from \"@acme/jobs\";\n\
                    export function main() {\n  const j = new Jobs(\"all\");\n  j.add(\"digest\", {}, { repeat: 1 });\n}\n";
        assert_eq!(schedules(&[("main.ts", main)], catalog), ["digest schedule | main.ts:digest:schedule"]);
        let sources = crate::workspace::Sources::from_files(Path::new("/src"), vec![("main.ts".to_owned(), main.to_owned())]);
        let catalog = Catalog::builtin().with(Catalog::parse(catalog).unwrap());
        let e = crate::Entry {
            entry: "main.ts#main".into(),
            actor: "Scheduler".into(),
            event: None,
            site: Some("main.ts:digest:schedule".into()),
        };
        let h = crate::check::check_sources(&sources, &[("digest".to_owned(), e.clone())], &catalog);
        assert_eq!(h[0].problem, None, "{h:?}");
        let opts = crate::Options { catalog, ..crate::Options::new(crate::Tier::One, crate::Level::Function) };
        let m = crate::analyze_sources(&sources, Path::new("/src"), &e, &opts).unwrap();
        let touches = m.touches();
        let to: Vec<Option<&str>> = touches.iter().filter(|t| !t.from_actor).map(|t| t.target.as_deref()).collect();
        assert_eq!(to, [Some("digest")]);
    }

    /// The health of `site` as `entry`'s Scheduler use case, and the queues its analysis sends to.
    fn schedule_runs(files: &[(&str, &str)], catalog: &str, entry: &str, site: &str) -> (Option<String>, Vec<Option<String>>) {
        let sources = crate::workspace::Sources::from_files(
            Path::new("/src"),
            files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect(),
        );
        let catalog = Catalog::builtin().with(Catalog::parse(catalog).unwrap());
        let e = crate::Entry { entry: entry.into(), actor: "Scheduler".into(), event: None, site: Some(site.into()) };
        let h = crate::check::check_sources(&sources, &[("case".to_owned(), e.clone())], &catalog);
        let opts = crate::Options { catalog, ..crate::Options::new(crate::Tier::One, crate::Level::Function) };
        let to = crate::analyze_sources(&sources, Path::new("/src"), &e, &opts).map_or_else(
            |err| vec![Some(format!("{err}"))],
            |m| m.touches().iter().filter(|t| !t.from_actor).map(|t| t.target.clone()).collect(),
        );
        (h[0].problem.clone(), to)
    }

    /// An adapter declared in the same file, implementing the catalog's interface, is a queue
    /// client as the walk finds it (`interface_sink`): its repeatable add is a schedule.
    #[test]
    fn a_same_file_adapter_makes_a_schedule() {
        let catalog =
            "[[sink]]\nmodule = \"@acme/queue\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\nrepeat_arg = 2\n";
        let main = "import type { QueueClient } from \"@acme/queue\";\n\
                    class LocalQueueClient implements QueueClient {\n  constructor(readonly name: string) {}\n  \
                    add(job: string, data: object, options: object): void {}\n}\n\
                    export function main() {\n  const q = new LocalQueueClient(\"digest\");\n  q.add(\"x\", {}, { repeat: 1 });\n}\n";
        let package = "{ \"name\": \"@acme/queue\", \"main\": \"src/index.ts\" }";
        let index = "export interface QueueClient {\n  add(job: string, data: object, options: object): void;\n}\n";
        let files = [("main.ts", main), ("queue/package.json", package), ("queue/src/index.ts", index)];
        assert_eq!(schedules(&files, catalog), ["digest schedule | main.ts:digest:schedule"]);
        let (problem, to) = schedule_runs(&files, catalog, "main.ts#main", "main.ts:digest:schedule");
        assert_eq!((problem, to), (None, vec![Some("digest".to_owned())]));
        // Behind a barrel that imports the interface and exports it again, or exported under
        // another name, it is still the catalog's interface.
        let types = "export interface QueueClient {\n  add(job: string, data: object, options: object): void;\n}\n";
        let barrel = "import type { QueueClient } from \"./types\";\nexport type { QueueClient };\n";
        let files = [("main.ts", main), ("queue/package.json", package), ("queue/src/index.ts", barrel), ("queue/src/types.ts", types)];
        assert_eq!(schedules(&files, catalog), ["digest schedule | main.ts:digest:schedule"]);
        let aliased =
            "interface Client {\n  add(job: string, data: object, options: object): void;\n}\nexport { Client as QueueClient };\n";
        let files = [("main.ts", main), ("queue/package.json", package), ("queue/src/index.ts", aliased)];
        assert_eq!(schedules(&files, catalog), ["digest schedule | main.ts:digest:schedule"]);
    }

    /// The walk takes the sink of the interface a client's class implements before a `module = "*"`
    /// sink of the method, as finding use cases does: a wildcard `add` naming its target by the
    /// first argument would name the queue `x`, not the client's `digest` (Rule 6.14, 6.18).
    #[test]
    fn an_implemented_interface_sink_decides_before_a_wildcard_of_the_method() {
        let wild_add = "[[sink]]\nmodule = \"*\"\nfunction = \"add\"\npayload = 1\nactor = \"Queue\"\ntarget_arg = 0\nrepeat_arg = 2\n";
        let add = "[[sink]]\nmodule = \"@acme/queue\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\nrepeat_arg = 2\n";
        let catalog = format!("{wild_add}{add}");
        let main = "import type { QueueClient } from \"@acme/queue\";\n\
                    class LocalQueueClient implements QueueClient {\n  constructor(readonly name: string) {}\n  \
                    add(job: string, data: object, options: object): void {}\n}\n\
                    export function main() {\n  const q = new LocalQueueClient(\"digest\");\n  q.add(\"x\", {}, { repeat: 1 });\n}\n";
        let package = "{ \"name\": \"@acme/queue\", \"main\": \"src/index.ts\" }";
        let index = "export interface QueueClient {\n  add(job: string, data: object, options: object): void;\n}\n";
        let files = [("main.ts", main), ("queue/package.json", package), ("queue/src/index.ts", index)];
        assert_eq!(schedules(&files, &catalog), ["digest schedule | main.ts:digest:schedule"]);
        let (problem, to) = schedule_runs(&files, &catalog, "main.ts#main", "main.ts:digest:schedule");
        assert_eq!((problem, to), (None, vec![Some("digest".to_owned())]));
    }

    /// A workspace class's own sink names no client of it, as the walk types a `new` of a workspace
    /// class only by its interfaces (`interface_sink`): `Adapter.add` with `repeat_arg` makes no
    /// schedule when the interface's `Client.add` has none (Rule 6.18).
    #[test]
    fn a_workspace_class_is_a_client_by_its_interfaces_only() {
        let own = "[[sink]]\nmodule = \"@acme/queue\"\nfunction = \"Adapter.add\"\npayload = 1\nactor = \"Queue\"\nrepeat_arg = 2\n";
        let client = "[[sink]]\nmodule = \"@acme/queue\"\nfunction = \"Client.add\"\npayload = 1\nactor = \"Queue\"\n";
        let catalog = format!("{own}{client}");
        let main = "import { Adapter } from \"@acme/queue\";\nexport function main() {\n  const q = new Adapter(\"digest\");\n  \
                    q.add(\"x\", {}, { repeat: 1 });\n}\n";
        let package = "{ \"name\": \"@acme/queue\", \"main\": \"src/index.ts\" }";
        let index = "export interface Client {\n  add(job: string, data: object, options: object): void;\n}\n\
                     export class Adapter implements Client {\n  constructor(readonly name: string) {}\n  \
                     add(job: string, data: object, options: object): void {}\n}\n";
        let files = [("main.ts", main), ("queue/package.json", package), ("queue/src/index.ts", index)];
        assert!(schedules(&files, &catalog).is_empty(), "{:?}", schedules(&files, &catalog));
        // The walk finds no such schedule; the check calls a repeatable add it cannot name unsettled.
        let (_, to) = schedule_runs(&files, &catalog, "main.ts#main", "main.ts:digest:schedule");
        assert_eq!(to, [Some("no handler at site `main.ts:digest:schedule`: has the code moved?".to_owned())]);
    }

    /// A sink that is a plain function (`add` of `jobs`) has no client: its repeatable call schedules the queue its target
    /// argument names, as the walk finds it, and a call made once is no schedule.
    #[test]
    fn a_repeatable_call_to_a_sink_function_is_a_schedule_of_the_queue_it_names() {
        let catalog = "[[sink]]\nmodule = \"jobs\"\nfunction = \"add\"\npayload = 1\nactor = \"Queue\"\ntarget_arg = 0\nrepeat_arg = 2\n";
        let main = "import { add } from \"jobs\";\nexport function main() {\n  add(\"digest\", {}, { repeat: 1 });\n}\n";
        let files = [("main.ts", main)];
        assert_eq!(schedules(&files, catalog), ["digest schedule | main.ts:digest:schedule"]);
        let (problem, to) = schedule_runs(&files, catalog, "main.ts#main", "main.ts:digest:schedule");
        assert_eq!((problem, to), (None, vec![Some("digest".to_owned())]));
        // Once only, it is no schedule, and the site is broken.
        let once = "import { add } from \"jobs\";\nexport function main() {\n  add(\"digest\", {}, {});\n}\n";
        let (problem, _) = schedule_runs(&[("main.ts", once)], catalog, "main.ts#main", "main.ts:digest:schedule");
        assert!(problem.is_some());
    }

    /// A client made by an outside class no sink names still takes a `module = "*"` sink of the
    /// method, as the walk does when no class or interface sink fits (`flow::Run::sink`, Rule 6.14).
    #[test]
    fn a_wildcard_sink_names_the_queue_of_a_client_no_class_sink_fits() {
        let catalog = "[[sink]]\nmodule = \"*\"\nfunction = \"add\"\npayload = 1\nactor = \"Queue\"\ntarget_arg = 0\nrepeat_arg = 2\n";
        let main = "import { Client } from \"acme\";\nexport function main() {\n  const q = new Client(\"all\");\n  \
                    q.add(\"digest\", {}, { repeat: 1 });\n}\n";
        let files = [("main.ts", main)];
        assert_eq!(schedules(&files, catalog), ["digest schedule | main.ts:digest:schedule"]);
        let (problem, to) = schedule_runs(&files, catalog, "main.ts#main", "main.ts:digest:schedule");
        assert_eq!((problem, to), (None, vec![Some("digest".to_owned())]));
        // A function handed to that add is not run, as the walk reads it as a sink call.
        let handed = "import { Client } from \"acme\";\nexport function main() {\n  const q = new Client(\"all\");\n  \
                      q.add(\"once\", () => {\n    q.add(\"digest\", {}, { repeat: 1 });\n  });\n}\n";
        assert!(schedules(&[("main.ts", handed)], catalog).is_empty(), "{handed}");
    }

    /// A parameter's written type picks its class's sink before one named by the method alone, as the
    /// walk's lookup does (`flow::Run::sink`): `q: Queue` of bullmq adds to the queue its callers made
    /// it for, which the lookup cannot name (unsettled, no suggestion). Untyped, or of a type no sink
    /// fits, the wildcard names the queue by its argument.
    #[test]
    fn a_typed_parameter_takes_its_class_sink_before_the_wildcard() {
        let catalog = "[[sink]]\nmodule = \"*\"\nfunction = \"add\"\npayload = 1\nactor = \"Queue\"\ntarget_arg = 0\nrepeat_arg = 2\n";
        let main = |param: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nimport {{ Other }} from \"acme\";\nexport function main({param}) {{\n  \
                 q.add(\"digest\", {{}}, {{ repeat: 1 }});\n}}\n"
            )
        };
        let typed = main("q: Queue");
        assert!(schedules(&[("main.ts", &typed)], catalog).is_empty(), "{typed}");
        let (problem, to) = schedule_runs(&[("main.ts", &typed)], catalog, "main.ts#main", "main.ts:digest:schedule");
        assert_eq!(problem, None, "{typed}");
        assert!(to.iter().flatten().any(|e| e.contains("digest:schedule")), "the walk finds no such site either: {to:?}");
        for param in ["q", "q: Other"] {
            let text = main(param);
            assert_eq!(schedules(&[("main.ts", &text)], catalog), ["digest schedule | main.ts:digest:schedule"], "{text}");
        }
    }

    /// A helper that returns options spread from repeating ones repeats, as the walk flattens the spread: a `const`
    /// of its own holding them (`return { ...base, jobId }`), or a nested literal. One spread from options that do not
    /// repeat does not.
    #[test]
    fn a_helper_returning_spread_options_repeats() {
        let main = |helper: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\n{helper}\nexport function main() {{\n  const q = new Queue(\"mail\");\n  \
                 q.add(\"x\", {{}}, opts());\n}}\n"
            )
        };
        for helper in [
            "function opts() {\n  const base = { repeat: { every: 1000 } };\n  return { ...base, jobId: \"digest\" };\n}",
            "function opts() {\n  return { ...{ repeat: { every: 1000 } }, jobId: \"digest\" };\n}",
            "const opts = () => ({ ...{ repeat: { every: 1000 } } });",
        ] {
            let text = main(helper);
            assert_eq!(schedules(&[("main.ts", &text)], ""), ["mail schedule | main.ts:mail:schedule"], "{text}");
            let (problem, to) = schedule_runs(&[("main.ts", &text)], "", "main.ts#main", "main.ts:mail:schedule");
            assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{text}");
        }
        let plain = main("function opts() {\n  const base = { delay: 1000 };\n  return { ...base };\n}");
        assert_eq!(schedules(&[("main.ts", &plain)], ""), Vec::<String>::new(), "{plain}");
    }

    /// A queue client behind a type-only wrapper (`new Queue("mail") as Queue`) is the client it wraps, as the walk
    /// reads it.
    #[test]
    fn a_wrapped_queue_client_schedules() {
        for made in ["new Queue(\"mail\") as Queue", "new Queue(\"mail\") satisfies Queue", "new Queue(\"mail\")!"] {
            let text = format!(
                "import {{ Queue }} from \"bullmq\";\nexport function main() {{\n  const q = {made};\n  \
                 q.add(\"tick\", {{}}, {{ repeat: {{ every: 1000 }} }});\n}}\n"
            );
            assert_eq!(schedules(&[("main.ts", &text)], ""), ["mail schedule | main.ts:mail:schedule"], "{text}");
            let (problem, to) = schedule_runs(&[("main.ts", &text)], "", "main.ts#main", "main.ts:mail:schedule");
            assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{text}");
        }
    }

    /// A function setup only makes is no schedule, behind a type-only wrapper (`(() => q.add(…)) as F`) or held in an
    /// array a call is handed (`register([() => q.add(…)])`), as the walk never runs it; but a hook's dependencies run
    /// while rendering (`useCallback(() => {}, [q.add(…)])`).
    #[test]
    fn a_wrapped_or_stored_function_is_no_schedule_and_a_hooks_dependencies_are() {
        let add = "q.add(\"tick\", {}, { repeat: { every: 1000 } })";
        let main = |body: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nimport {{ useCallback }} from \"react\";\nimport {{ register }} from \"registry\";\n\
                 export function main() {{\n  const q = new Queue(\"mail\");\n  {body}\n}}\n"
            )
        };
        for body in [
            format!("const later = (() => {add}) as () => unknown;\n  void later;"),
            format!("const later = (() => {add}) satisfies () => unknown;\n  void later;"),
            format!("register([() => {add}]);"),
            // Behind type-only wrappers: an object's function or the object itself, a loose object, a returned one, and
            // an assigned function.
            format!("const jobs = {{ run: (() => {add}) as () => unknown }};\n  void jobs;"),
            format!("const jobs = {{ run: () => {add} }} as {{ run: () => unknown }};\n  void jobs;"),
            format!("register({{ run: () => {add} }} as const);"),
            format!("return {{ run: () => {add} }} as const;"),
            format!("let later: () => unknown;\n  later = (() => {add}) as () => unknown;\n  void later;"),
            // An array a name holds: nothing calls its function in setup.
            format!("const tasks = [() => {add}];\n  void tasks;"),
            // An object a loose one holds, or spreads, is loose too.
            format!("register({{ nested: {{ run: () => {add} }} }});"),
            format!("register({{ ...{{ run: () => {add} }} }});"),
            // A holder given a value twice: `jobs.run()` runs the replacement's.
            format!("let jobs = {{ run: () => {add} }};\n  jobs = {{ run: () => {{}} }};\n  jobs.run();"),
            // A block's own binding of the name is another function: `run?.()` there calls that one.
            format!("const run = () => {add};\n  {{\n    let run: (() => unknown) | undefined;\n    run?.();\n  }}"),
            // A call before the name has its function runs nothing.
            format!("let run: (() => unknown) | undefined;\n  run?.();\n  run = () => {add};"),
            // A choice or a logical operand makes its functions; nothing calls them.
            format!("const task = Math.random() > 0.5 ? () => {add} : () => {{}};\n  void task;"),
            format!("const task = Math.random() > 0.5 && (() => {add});\n  void task;"),
            // An object an array holds is loose: its functions are only made.
            format!("const tasks = [{{ run: () => {add} }}];\n  void tasks;"),
        ] {
            let text = main(&body);
            assert_eq!(schedules(&[("main.ts", &text)], ""), Vec::<String>::new(), "{text}");
            let (_, to) = schedule_runs(&[("main.ts", &text)], "", "main.ts#main", "main.ts:mail:schedule");
            assert!(to.iter().all(|t| t.as_deref() != Some("mail")), "{text}: {to:?}");
        }
        // A hook's dependencies run, and so does a wrapped function its name calls.
        for body in [
            format!("useCallback(() => {{}}, [{add}]);"),
            format!("const jobs = {{ run: (() => {add}) as () => unknown }};\n  jobs.run();"),
            format!("let later: () => unknown;\n  later = (() => {add}) as () => unknown;\n  later();"),
            // An uncalled function's parameter default runs only when it is called: the client stays.
            format!("const unused = (x = (q = undefined as never)) => x;\n  void unused;\n  {add};"),
        ] {
            let text = main(&body);
            assert_eq!(schedules(&[("main.ts", &text)], ""), ["mail schedule | main.ts:mail:schedule"], "{text}");
            let (problem, to) = schedule_runs(&[("main.ts", &text)], "", "main.ts#main", "main.ts:mail:schedule");
            assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{text}");
        }
    }

    /// A sink's function imported by name or as a namespace schedules the queue its target argument names.
    #[test]
    fn an_imported_sink_function_names_its_queue_by_its_target_argument() {
        let catalog =
            "[[sink]]\nmodule = \"@acme/jobs\"\nfunction = \"add\"\npayload = 1\nactor = \"Queue\"\ntarget_arg = 0\nrepeat_arg = 2\n";
        // Imported by name or as a namespace, as the walk finds the sink (`flow::Run::sink_call`).
        for text in [
            "import { add } from \"@acme/jobs\";\nexport function main() {\n  add(\"mail\", {}, { repeat: { every: 1000 } });\n}\n",
            "import * as jobs from \"@acme/jobs\";\nexport function main() {\n  jobs.add(\"mail\", {}, { repeat: { every: 1000 } });\n}\n",
        ] {
            assert_eq!(schedules(&[("main.ts", text)], catalog), ["mail schedule | main.ts:mail:schedule"], "{text}");
            let (problem, to) = schedule_runs(&[("main.ts", text)], catalog, "main.ts#main", "main.ts:mail:schedule");
            assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{text}");
        }
    }

    /// The first sink of the call decides, as the walk's `Catalog::sink` takes it: an earlier entry that does not repeat
    /// makes the add no schedule, whatever a later one says.
    #[test]
    fn an_imported_sink_function_takes_the_first_entry_of_its_name() {
        let entry = |repeat: &str| {
            format!("[[sink]]\nmodule = \"@acme/jobs\"\nfunction = \"add\"\npayload = 1\nactor = \"Queue\"\ntarget_arg = 0\n{repeat}")
        };
        let catalog = entry("") + &entry("repeat_arg = 2\n");
        let text = "import { add } from \"@acme/jobs\";\nexport function main() {\n  add(\"mail\", {}, { repeat: { every: 1000 } });\n}\n";
        assert_eq!(schedules(&[("main.ts", text)], &catalog), Vec::<String>::new(), "{text}");
        let (_, to) = schedule_runs(&[("main.ts", text)], &catalog, "main.ts#main", "main.ts:mail:schedule");
        assert!(to.iter().all(|t| t.as_deref() != Some("mail")), "{to:?}");
    }

    #[test]
    fn what_the_walk_prunes_or_never_evaluates_is_no_schedule() {
        let add = "q.add(\"tick\", {}, { repeat: { every: 1000 } })";
        let main = |params: &str, body: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nexport function main({params}) {{\n  const q = new Queue(\"mail\");\n  {body}\n}}\n"
            )
        };
        for text in [
            // A choice its literal test decides, directly or through a local helper; a literal `if` too.
            main("", &format!("const task = true ? undefined : {add};\n  void task;")),
            main("", &format!("function install() {{\n    {add};\n  }}\n  void (false ? install() : undefined);")),
            main("", &format!("function install() {{\n    {add};\n  }}\n  if (false) {{\n    install();\n  }}")),
            main("", &format!("if (false) {{\n    {add};\n  }}")),
            // A destructuring default, which the walk never evaluates either, directly or through a local helper.
            main("o: { a?: unknown }", &format!("const {{ a = {add} }} = o;\n  void a;")),
            main("o: { a?: unknown }", &format!("function install() {{\n    {add};\n  }}\n  const {{ a = install() }} = o;\n  void a;")),
            // A closure `void` only evaluates, directly or calling a local helper: the walk makes it and runs neither.
            main("", &format!("void (() => {add});")),
            main("", &format!("const install = () => {add};\n  void (() => install());")),
            // A choice's test when literals decide it: the walk takes the branch without evaluating the test.
            main("", &format!("const n = ({add} || true) ? 1 : 0;\n  void n;")),
            // What follows a statement that always ends the function, directly or in a local helper called.
            main("", &format!("return;\n  {add};")),
            main("", &format!("if (true) {{\n    throw new Error(\"no\");\n  }}\n  {add};")),
            main("", &format!("function install() {{\n    return;\n    {add};\n  }}\n  install();")),
            // An object a choice or a logical operand gives is loose: nothing calls its functions.
            main("", &format!("const tasks = Math.random() > 0.5 ? {{ run: () => {add} }} : {{}};\n  void tasks;")),
            main("on: boolean", &format!("const tasks = on && {{ run: () => {add} }};\n  void tasks;")),
            // A parameter's default, which the walk never evaluates.
            "import { Queue } from \"bullmq\";\nexport function main(x = new Queue(\"mail\").add(\"tick\", {}, { repeat: { every: 1000 } })) {\n  \
             void x;\n}\n"
                .to_owned(),
        ] {
            assert_eq!(schedules(&[("main.ts", &text)], ""), Vec::<String>::new(), "{text}");
            let (_, to) = schedule_runs(&[("main.ts", &text)], "", "main.ts#main", "main.ts:mail:schedule");
            assert!(to.iter().all(|t| t.as_deref() != Some("mail")), "{text}: {to:?}");
        }
        // The branch a literal test keeps still schedules.
        let kept = main("", &format!("const task = true ? {add} : undefined;\n  void task;"));
        assert_eq!(schedules(&[("main.ts", &kept)], ""), ["mail schedule | main.ts:mail:schedule"], "{kept}");
        let (problem, to) = schedule_runs(&[("main.ts", &kept)], "", "main.ts#main", "main.ts:mail:schedule");
        assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{kept}");
    }

    #[test]
    fn a_function_kept_by_use_callback_runs_where_its_hook_is_called() {
        let text = "import { Queue } from \"bullmq\";\nimport { useCallback } from \"react\";\nexport function main() {\n  \
                    const q = new Queue(\"mail\");\n  const install = () => q.add(\"tick\", {}, { repeat: { every: 1000 } });\n  \
                    const stable = useCallback(install, []);\n  stable();\n}\n";
        let (problem, to) = schedule_runs(&[("main.ts", text)], "", "main.ts#main", "main.ts:mail:schedule");
        assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{text}");
        assert_eq!(schedules(&[("main.ts", text)], ""), ["mail schedule | main.ts:mail:schedule"], "{text}");
        // Not past a name given a value twice: which function the hook kept is not read without a walk.
        let twice = "import { Queue } from \"bullmq\";\nimport { useCallback } from \"react\";\nexport function main() {\n  \
                     const q = new Queue(\"mail\");\n  let install = () => q.add(\"tick\", {}, { repeat: { every: 1000 } });\n  \
                     const stable = useCallback(install, []);\n  install = () => undefined;\n  stable();\n}\n";
        assert_eq!(schedules(&[("main.ts", twice)], ""), Vec::<String>::new(), "{twice}");
    }

    /// A helper that returns another helper's call (`return defaults()`) repeats when that one does, as the walk calls
    /// it through, a few helpers deep; one that cycles does not.
    #[test]
    fn a_helper_returning_a_helpers_options_repeats() {
        let main = |helpers: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\n{helpers}\nexport function main() {{\n  const q = new Queue(\"mail\");\n  \
                 q.add(\"x\", {{}}, options());\n}}\n"
            )
        };
        for helpers in [
            "function defaults() {\n  return { repeat: { every: 1000 } };\n}\nfunction options() {\n  return defaults();\n}",
            "const defaults = () => ({ repeat: { every: 1000 } });\nconst options = async () => await defaults();",
        ] {
            let text = main(helpers);
            assert_eq!(schedules(&[("main.ts", &text)], ""), ["mail schedule | main.ts:mail:schedule"], "{text}");
            let (problem, to) = schedule_runs(&[("main.ts", &text)], "", "main.ts#main", "main.ts:mail:schedule");
            assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{text}");
        }
        // A local helper returning one's call too, the file's or another local's declared before it.
        for (top, local) in [
            ("function defaults() {\n  return { repeat: { every: 1000 } };\n}\n", "function options() {\n    return defaults();\n  }"),
            ("", "function inner() {\n    return { repeat: { every: 1000 } };\n  }\n  function options() {\n    return inner();\n  }"),
            ("", "const inner = () => ({ repeat: { every: 1000 } });\n  const options = () => inner();"),
        ] {
            let text = format!(
                "import {{ Queue }} from \"bullmq\";\n{top}export function main() {{\n  const q = new Queue(\"mail\");\n  {local}\n  \
                 q.add(\"x\", {{}}, options());\n}}\n"
            );
            assert_eq!(schedules(&[("main.ts", &text)], ""), ["mail schedule | main.ts:mail:schedule"], "{text}");
            let (problem, to) = schedule_runs(&[("main.ts", &text)], "", "main.ts#main", "main.ts:mail:schedule");
            assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{text}");
        }
        // A parameter of the called helper's name hides the file's: the walk calls what it holds.
        let hidden = "import { Queue } from \"bullmq\";\nfunction defaults() {\n  return { repeat: { every: 1000 } };\n}\n\
                      export function main(defaults: () => object) {\n  const q = new Queue(\"mail\");\n  \
                      function options() {\n    return defaults();\n  }\n  q.add(\"x\", {}, options());\n}\n";
        assert_eq!(schedules(&[("main.ts", hidden)], ""), Vec::<String>::new(), "{hidden}");
        let cycle = main("function a(): object {\n  return options();\n}\nfunction options(): object {\n  return a();\n}");
        assert_eq!(schedules(&[("main.ts", &cycle)], ""), Vec::<String>::new(), "{cycle}");
        // A return in a branch the walk prunes by its literal test returns nothing, directly or through a helper.
        for helpers in [
            "function options(): object {\n  if (false) {\n    return { repeat: { every: 1000 } };\n  }\n  return {};\n}",
            "function options(): object {\n  if (!true || 1 === 2) return { repeat: { every: 1000 } };\n  return {};\n}",
            "function options(): object {\n  if (true) return {};\n  else return { repeat: { every: 1000 } };\n}",
            "function defaults() {\n  return { repeat: { every: 1000 } };\n}\nfunction options(): object {\n  if (false) return defaults();\n  return {};\n}",
            // Nor one after a return that always ends the helper, or a literal `if` whose live branch returns.
            "function options(): object {\n  return {};\n  return { repeat: { every: 1000 } };\n}",
            "function options(): object {\n  if (true) return {};\n  return { repeat: { every: 1000 } };\n}",
            "function options(): object {\n  if (false) {\n  } else {\n    throw new Error(\"no\");\n  }\n  return { repeat: { every: 1000 } };\n}",
            // A helper's call returned after one too (`return {}; return defaults()`).
            "function defaults() {\n  return { repeat: { every: 1000 } };\n}\nfunction options(): object {\n  return {};\n  return defaults();\n}",
        ] {
            let text = main(helpers);
            assert_eq!(schedules(&[("main.ts", &text)], ""), Vec::<String>::new(), "{text}");
        }
        // One in the branch it keeps still returns the options.
        let kept = main("function options(): object {\n  if (true) return { repeat: { every: 1000 } };\n  return {};\n}");
        assert_eq!(schedules(&[("main.ts", &kept)], ""), ["mail schedule | main.ts:mail:schedule"], "{kept}");
        let (problem, to) = schedule_runs(&[("main.ts", &kept)], "", "main.ts#main", "main.ts:mail:schedule");
        assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{kept}");
        // A parameter or local of the helper's name is not the workspace helper: the walk calls what it holds.
        let defaults = "function defaults() {\n  return { repeat: { every: 1000 } };\n}\n";
        for helper in [
            "function options(defaults?: () => object) {\n  return defaults?.() ?? {};\n}",
            "function options(defaults = () => ({})) {\n  return defaults();\n}",
            "function options() {\n  const defaults = () => ({});\n  return defaults();\n}",
            "function options() {\n  function defaults() {\n    return {};\n  }\n  return defaults();\n}",
            "function options() {\n  try {\n    return {};\n  } catch (defaults) {\n    return defaults();\n  }\n}",
            "function options() {\n  class defaults {}\n  return defaults();\n}",
            // Nor is a name the helper gives another value, destructuring too: the walk calls that.
            "function options() {\n  defaults = () => ({});\n  return defaults();\n}",
            "function options() {\n  [defaults] = [() => ({})];\n  return defaults();\n}",
            "function options() {\n  ({ defaults } = { defaults: () => ({}) });\n  return defaults();\n}",
            "function options() {\n  ({ d: defaults = () => ({}) } = {});\n  return defaults();\n}",
        ] {
            let text = main(&format!("{defaults}{helper}"));
            assert_eq!(schedules(&[("main.ts", &text)], ""), Vec::<String>::new(), "{text}");
        }
    }

    /// A schedule in a function under a name the setup gives a value twice (`let run = …; run = …; run()`) is not
    /// found: the walk calls the replacement, so the site would name nothing. Called once, it is.
    #[test]
    fn a_schedule_in_a_replaced_function_is_not_found() {
        let main = |replace: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nexport function main() {{\n  const q = new Queue(\"mail\");\n  \
                 let run = () => q.add(\"tick\", {{}}, {{ repeat: {{ every: 1000 }} }});\n{replace}  run();\n}}\n"
            )
        };
        let kept = main("");
        assert_eq!(schedules(&[("main.ts", &kept)], ""), ["mail schedule | main.ts:mail:schedule"], "{kept}");
        let replaced = main("  run = () => {};\n");
        assert_eq!(schedules(&[("main.ts", &replaced)], ""), Vec::<String>::new(), "{replaced}");
        let (problem, _) = schedule_runs(&[("main.ts", &replaced)], "", "main.ts#main", "main.ts:mail:schedule");
        assert!(problem.is_some(), "the walk finds none: {replaced}");
    }

    /// Options behind a type-only wrapper (`as const`, `satisfies`, `!`) repeat, as the walk reads through it, in
    /// discovery and the check alike.
    #[test]
    fn options_behind_a_type_assertion_repeat() {
        let main = |before: &str, options: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nexport function main() {{\n  const q = new Queue(\"mail\");\n{before}  \
                 q.add(\"x\", {{}}, {options});\n}}\n"
            )
        };
        for (before, options) in [
            ("", "{ repeat: { every: 1000 } } as const"),
            ("", "{ repeat: { every: 1000 } } satisfies object"),
            ("", "{ ...({ repeat: { every: 1000 } } as const) }"),
            ("  const opts = { repeat: { every: 1000 } } as const;\n", "opts"),
            ("  const opts = { repeat: { every: 1000 } };\n", "opts!"),
        ] {
            let text = main(before, options);
            assert_eq!(schedules(&[("main.ts", &text)], ""), ["mail schedule | main.ts:mail:schedule"], "{text}");
            let (problem, to) = schedule_runs(&[("main.ts", &text)], "", "main.ts#main", "main.ts:mail:schedule");
            assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{text}");
        }
    }

    /// Options spread from repeating ones repeat (`{ ...opts }`), as the walk flattens the spread: a
    /// `const` holding them, a nested literal, a helper's result. Spread from options that do not
    /// repeat, or from a `let` assigned again, they do not (Rule 6.18).
    #[test]
    fn options_spread_from_a_repeating_const_repeat() {
        let main = |before: &str, options: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nexport function main() {{\n  const q = new Queue(\"mail\");\n{before}  \
                 q.add(\"x\", {{}}, {options});\n}}\n"
            )
        };
        for (before, options) in [
            ("  const opts = { repeat: { every: 1000 } };\n", "{ ...opts }"),
            ("  const opts = { repeat: { every: 1000 } };\n  const more = { ...opts, jobId: \"a\" };\n", "more"),
            ("", "{ ...{ repeat: { every: 1000 } } }"),
        ] {
            let text = main(before, options);
            assert_eq!(schedules(&[("main.ts", &text)], ""), ["mail schedule | main.ts:mail:schedule"], "{text}");
            let (problem, to) = schedule_runs(&[("main.ts", &text)], "", "main.ts#main", "main.ts:mail:schedule");
            assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{text}");
        }
        for (before, options) in [
            ("  const opts = { delay: 1 };\n", "{ ...opts }"),
            ("  let opts = { repeat: { every: 1000 } };\n  opts = { delay: 1 };\n", "{ ...opts }"),
        ] {
            let text = main(before, options);
            assert!(schedules(&[("main.ts", &text)], "").is_empty(), "{text}");
        }
    }

    /// A class implementing an alias of the catalog's interface implements the interface: the alias
    /// is followed to what it names (`type Client = QueueClient`), and an alias cycle names nothing.
    #[test]
    fn an_adapter_implementing_an_alias_makes_a_schedule() {
        let catalog =
            "[[sink]]\nmodule = \"@acme/queue\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\nrepeat_arg = 2\n";
        let adapter = |head: &str, implements: &str| {
            format!(
                "{head}class LocalQueueClient implements {implements} {{\n  constructor(readonly name: string) {{}}\n  \
                 add(job: string, data: object, options: object): void {{}}\n}}\n\
                 export function main() {{\n  const q = new LocalQueueClient(\"digest\");\n  q.add(\"x\", {{}}, {{ repeat: 1 }});\n}}\n"
            )
        };
        let main = adapter("import type { QueueClient } from \"@acme/queue\";\ntype Client = QueueClient;\n", "Client");
        let package = "{ \"name\": \"@acme/queue\", \"main\": \"src/index.ts\" }";
        let index = "export interface QueueClient {\n  add(job: string, data: object, options: object): void;\n}\n";
        let files = [("main.ts", main.as_str()), ("queue/package.json", package), ("queue/src/index.ts", index)];
        assert_eq!(schedules(&files, catalog), ["digest schedule | main.ts:digest:schedule"]);
        let (problem, to) = schedule_runs(&files, catalog, "main.ts#main", "main.ts:digest:schedule");
        assert_eq!((problem, to), (None, vec![Some("digest".to_owned())]));
        let cycle = adapter("type A = B;\ntype B = A;\n", "A");
        assert!(schedules(&[("main.ts", cycle.as_str())], catalog).is_empty());
    }

    /// The first sink that fits a call decides, as the walk's lookup does (`Catalog::sink`): a
    /// `QueueClient.*` with no options argument before `QueueClient.add` makes no schedule.
    #[test]
    fn the_first_matching_sink_decides_a_schedule() {
        let any = "[[sink]]\nmodule = \"@acme/queue\"\nfunction = \"QueueClient.*\"\npayload = 1\nactor = \"Queue\"\n";
        let add = "[[sink]]\nmodule = \"@acme/queue\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\nrepeat_arg = 2\n";
        let main = "import type { QueueClient } from \"@acme/queue\";\n\
                    class LocalQueueClient implements QueueClient {\n  constructor(readonly name: string) {}\n  \
                    add(job: string, data: object, options: object): void {}\n}\n\
                    export function main() {\n  const q = new LocalQueueClient(\"digest\");\n  q.add(\"x\", {}, { repeat: 1 });\n}\n";
        let package = "{ \"name\": \"@acme/queue\", \"main\": \"src/index.ts\" }";
        let index = "export interface QueueClient {\n  add(job: string, data: object, options: object): void;\n}\n";
        let files = [("main.ts", main), ("queue/package.json", package), ("queue/src/index.ts", index)];
        assert!(schedules(&files, &format!("{any}{add}")).is_empty());
        let catalog = format!("{add}{any}");
        assert_eq!(schedules(&files, &catalog), ["digest schedule | main.ts:digest:schedule"]);
        let (problem, to) = schedule_runs(&files, &catalog, "main.ts#main", "main.ts:digest:schedule");
        assert_eq!((problem, to), (None, vec![Some("digest".to_owned())]));
        // On a value the function was handed, a `module = "*"` sink with no options argument first decides too.
        let wild = "[[sink]]\nmodule = \"*\"\nfunction = \"dispatch\"\npayload = 1\nactor = \"Queue\"\ntarget_arg = 0\n";
        let wild_repeat = format!("{wild}repeat_arg = 2\n");
        let handed = "export function main(context: { dispatch(q: string, job: object, o: object): void }) {\n  \
                      context.dispatch(\"digest\", {}, { repeat: { every: 1 } });\n}\n";
        assert!(schedules(&[("main.ts", handed)], &format!("{wild}{wild_repeat}")).is_empty());
        assert_eq!(schedules(&[("main.ts", handed)], &format!("{wild_repeat}{wild}")), ["digest schedule | main.ts:digest:schedule"]);
        // The sink of a client made by `new` decides before any `module = "*"` one, as `Run::sink`
        // looks: one that fits and makes no schedule leaves none for a wildcard of the method to make.
        let wild_add = "[[sink]]\nmodule = \"*\"\nfunction = \"add\"\npayload = 1\nactor = \"Queue\"\ntarget_arg = 0\nrepeat_arg = 2\n";
        assert!(schedules(&files, &format!("{any}{wild_add}")).is_empty());
        // A client of no known type fits every sink: which one the walk finds is not known, so a
        // wildcard of the method is still tried.
        let other = "[[sink]]\nmodule = \"@acme/other\"\nfunction = \"Other.dispatch\"\npayload = 1\nactor = \"Queue\"\n";
        let untyped = "export function main(provider: any) {\n  const q = provider.createQueue(\"digest\");\n  \
                       q.dispatch(\"digest\", {}, { repeat: 1 });\n}\n";
        assert_eq!(schedules(&[("main.ts", untyped)], &format!("{other}{wild_repeat}")), ["digest schedule | main.ts:digest:schedule"]);
    }

    /// A client a call made, of no type a lookup knows, fits every sink of its method: the first
    /// that schedules the add is the one, so a project's `QueueClient.add` with its own options
    /// argument is found after the built-in bullmq `Queue.add`, as the walk finds it by the type.
    #[test]
    fn an_untyped_client_is_scheduled_by_the_first_sink_that_schedules_it() {
        let catalog = "[[sink]]\nmodule = \"@acme/q\"\nfunction = \"QueueClient.add\"\npayload = 0\nactor = \"Queue\"\nrepeat_arg = 1\n";
        let package = "{ \"name\": \"@acme/q\", \"main\": \"src/index.ts\" }";
        let index = "export interface QueueClient {\n  add(data: object, options?: object): Promise<void>;\n}\n\
                     export interface QueueProvider {\n  createQueue(name: string): QueueClient;\n}\n";
        let main = "import type { QueueProvider } from \"@acme/q\";\n\
                    export async function main(provider: QueueProvider) {\n  await provider.createQueue(\"mail\").add({}, { repeat: 1 });\n}\n";
        let files = [("main.ts", main), ("q/package.json", package), ("q/src/index.ts", index)];
        assert_eq!(schedules(&files, catalog), ["mail schedule | main.ts:mail:schedule"]);
        let (problem, to) = schedule_runs(&files, catalog, "main.ts#main", "main.ts:mail:schedule");
        assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]));
    }

    /// A seam method is the one the package exports: a private interface of the same name in another of
    /// its files (`a.ts`, read first) does not decide what `createQueue` returns (`Workspace::seam_method`).
    #[test]
    fn a_seam_is_read_from_the_package_entry_before_a_private_namesake() {
        let catalog = "[[sink]]\nmodule = \"@acme/q\"\nfunction = \"QueueClient.add\"\npayload = 0\nactor = \"Queue\"\nrepeat_arg = 1\n";
        let package = "{ \"name\": \"@acme/q\", \"main\": \"src/index.ts\" }";
        let index = "export interface QueueClient {\n  add(data: object, options?: object): Promise<void>;\n}\n\
                     export interface QueueProvider {\n  createQueue(name: string): QueueClient;\n}\n";
        let private = "interface Other {\n  add(data: object, options?: object): Promise<void>;\n}\n\
                       interface QueueProvider {\n  createQueue(name: string): Other;\n}\nexport const x = 1;\n";
        let main = "import type { QueueProvider } from \"@acme/q\";\n\
                    export async function main(provider: QueueProvider) {\n  await provider.createQueue(\"mail\").add({}, { repeat: 1 });\n}\n";
        let files = [("main.ts", main), ("q/package.json", package), ("q/src/a.ts", private), ("q/src/index.ts", index)];
        let (problem, to) = schedule_runs(&files, catalog, "main.ts#main", "main.ts:mail:schedule");
        assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]));
    }

    /// The seam a call is made through is read before its arguments run: one that rebinds the
    /// receiver's name does not retype what the call returns.
    #[test]
    fn an_argument_rebinding_the_receiver_keeps_the_seam_it_was_called_on() {
        let catalog = "[[sink]]\nmodule = \"@acme/q\"\nfunction = \"QueueClient.add\"\npayload = 0\nactor = \"Queue\"\nrepeat_arg = 1\n";
        let package = "{ \"name\": \"@acme/q\", \"main\": \"src/index.ts\" }";
        let index = "export interface QueueClient {\n  add(data: object, options?: object): Promise<void>;\n}\n\
                     export interface QueueProvider {\n  createQueue(name: string, x?: unknown): QueueClient;\n}\n\
                     export interface OtherClient {\n  add(data: object, options?: object): Promise<void>;\n}\n\
                     export interface OtherProvider {\n  createQueue(name: string, x?: unknown): OtherClient;\n}\n";
        let main = "import type { OtherProvider, QueueProvider } from \"@acme/q\";\n\
                    export async function main(provider: QueueProvider, other: OtherProvider) {\n  \
                    await provider.createQueue(\"mail\", (provider = other)).add({}, { repeat: 1 });\n}\n";
        let files = [("main.ts", main), ("q/package.json", package), ("q/src/index.ts", index)];
        let (problem, to) = schedule_runs(&files, catalog, "main.ts#main", "main.ts:mail:schedule");
        assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]));
    }

    /// Options an async helper returns repeat when awaited, inline or through a `const`, as the
    /// walk reads `await` (Rule 6.18).
    #[test]
    fn awaited_repeating_options_are_a_schedule() {
        let opts = "export async function options() {\n  return { repeat: { every: 1 } };\n}\n";
        for body in ["q.add(\"x\", {}, await options());", "const o = await options();\n  q.add(\"x\", {}, o);"] {
            let main = format!(
                "import {{ Queue }} from \"bullmq\";\nimport {{ options }} from \"./opts\";\n\
                 export async function main() {{\n  const q = new Queue(\"mail\");\n  {body}\n}}\n"
            );
            let files = [("main.ts", main.as_str()), ("opts.ts", opts)];
            assert_eq!(schedules(&files, ""), ["mail schedule | main.ts:mail:schedule"], "{main}");
            let (problem, to) = schedule_runs(&files, "", "main.ts#main", "main.ts:mail:schedule");
            assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{main}");
        }
    }

    /// A parameter hides an imported function of its name: `options()` there is not the helper
    /// whose object repeats, as the walk calls it.
    #[test]
    fn a_parameter_hides_an_imported_repeat_helper() {
        let opts = "export function options() {\n  return { repeat: { every: 1 } };\n}\n";
        let main = |params: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nimport {{ options }} from \"./opts\";\n\
                 export function main({params}) {{\n  const q = new Queue(\"mail\");\n  q.add(\"x\", {{}}, options());\n}}\n"
            )
        };
        let hidden = main("options: () => object");
        assert!(schedules(&[("main.ts", &hidden), ("opts.ts", opts)], "").is_empty(), "{hidden}");
        let free = main("");
        assert_eq!(schedules(&[("main.ts", &free), ("opts.ts", opts)], ""), ["mail schedule | main.ts:mail:schedule"]);
        // So does a function the body declares, hoisted: before the add or after it, or in its block.
        let local = "function options() {\n    return {};\n  }";
        for body in [
            format!("  {local}\n  const q = new Queue(\"mail\");\n  q.add(\"x\", {{}}, options());"),
            format!("  const q = new Queue(\"mail\");\n  q.add(\"x\", {{}}, options());\n  {local}"),
            format!("  const q = new Queue(\"mail\");\n  {{\n  q.add(\"x\", {{}}, options());\n  {local}\n  }}"),
        ] {
            let text = format!(
                "import {{ Queue }} from \"bullmq\";\nimport {{ options }} from \"./opts\";\nexport function main() {{\n{body}\n}}\n"
            );
            assert!(schedules(&[("main.ts", &text), ("opts.ts", opts)], "").is_empty(), "{text}");
        }
    }

    /// An add the walk does not run in setup is no schedule: one inside a DOM element's event
    /// prop, or a `useCallback` nothing calls. A `useCallback` the component calls is run.
    #[test]
    fn an_add_in_a_deferred_function_is_no_schedule() {
        let page = |body: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nimport {{ useCallback, useEffect, useLayoutEffect, useMemo }} from \"react\";\n\
                 export function Page() {{\n  const q = new Queue(\"mail\");\n{body}\n}}\n"
            )
        };
        let add = "q.add(\"x\", {}, { repeat: { every: 1 } })";
        for body in [
            format!("  return <button onClick={{() => {add}}}>x</button>;"),
            format!("  const save = useCallback(() => {add}, []);\n  return <button>x</button>;"),
            format!("  return <button onClick={{useCallback(() => {add}, [])}}>x</button>;"),
            // A React hook's functions run when React calls them, which the walk does not, except `useMemo`'s.
            format!("  useEffect(() => {{ {add}; }}, []);\n  return <button>x</button>;"),
            format!("  useLayoutEffect(() => {{ {add}; }}, []);\n  return <button>x</button>;"),
            format!("  function every() {{ {add}; }}\n  useEffect(() => every(), []);\n  return <button>x</button>;"),
        ] {
            let text = page(&body);
            assert!(schedules(&[("Page.tsx", &text)], "").is_empty(), "{text}");
        }
        let memo = page(&format!("  const v = useMemo(() => {add}, []);\n  return <button>{{v}}</button>;"));
        let files = [("Page.tsx", memo.as_str())];
        assert_eq!(schedules(&files, ""), ["mail schedule | Page.tsx:mail:schedule"]);
        let (problem, to) = schedule_runs(&files, "", "Page.tsx#Page", "Page.tsx:mail:schedule");
        assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]));
        let called = page(&format!("  const save = useCallback(() => {add}, []);\n  save();\n  return <button>x</button>;"));
        let files = [("Page.tsx", called.as_str())];
        assert_eq!(schedules(&files, ""), ["mail schedule | Page.tsx:mail:schedule"]);
        let (problem, to) = schedule_runs(&files, "", "Page.tsx#Page", "Page.tsx:mail:schedule");
        assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]));
    }

    /// The walk calls no function a DOM element's attribute holds in setup: an entry prop a catalog
    /// names (`props = "action"`) runs on its own, like `onClick`, and any other is data
    /// (`flow::Run::eval_jsx`). An add in one, inline or by name, is no schedule.
    #[test]
    fn an_add_in_a_dom_elements_attribute_is_no_schedule() {
        let catalog = "[[entry_point]]\nform = \"jsx\"\nprops = \"action\"\nactor = \"User\"\n";
        let page = |body: &str| {
            format!("import {{ Queue }} from \"bullmq\";\nexport function Page() {{\n  const q = new Queue(\"mail\");\n{body}\n}}\n")
        };
        let add = "q.add(\"x\", {}, { repeat: { every: 1 } })";
        for body in [
            format!("  return <form action={{() => {add}}}>x</form>;"),
            format!("  const save = () => {add};\n  return <form action={{save}}>x</form>;"),
            format!("  return <form ref={{() => {add}}}>x</form>;"),
            format!("  return <button onClick={{() => {add}}}>x</button>;"),
        ] {
            let text = page(&body);
            let files = [("Page.tsx", text.as_str())];
            assert!(schedules(&files, catalog).is_empty(), "{text}");
            let (_, to) = schedule_runs(&files, catalog, "Page.tsx#Page", "Page.tsx:mail:schedule");
            assert_ne!(to, [Some("mail".to_owned())], "the walk does not run it either: {text}");
        }
    }

    /// A function an entry point registers runs later, as its own use case, not in setup
    /// (Rule 6.15): an add in it is no schedule. The call's other arguments still run.
    #[test]
    fn an_add_in_a_registered_handler_is_no_schedule() {
        let main = |args: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nimport cron from \"node-cron\";\nexport function main() {{\n  \
                 const q = new Queue(\"mail\");\n  cron.schedule({args});\n}}\n"
            )
        };
        let add = "q.add(\"x\", {}, { repeat: { every: 1 } })";
        // The registration itself is the Scheduler's use case too; only adds' sites end in `:schedule`.
        let adds =
            |text: &str| -> Vec<String> { schedules(&[("main.ts", text)], "").into_iter().filter(|s| s.ends_with(":schedule")).collect() };
        let registered = main(&format!("\"* * * * *\", () => {add}"));
        assert_eq!(adds(&registered), Vec::<String>::new(), "{registered}");
        // Argument 0 is no handler: a function there is run where the call is.
        let other = main(&format!("(() => {add})(), () => undefined"));
        assert_eq!(adds(&other), ["mail schedule | main.ts:mail:schedule"]);
    }

    /// Options a local `const` holds repeat as the walk reads the value: `const opts = { repeat };
    /// q.add(…, opts)` is a schedule. A parameter of its name around the add hides it.
    #[test]
    fn options_a_local_const_holds_repeat() {
        let main = |body: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nexport function main() {{\n  const q = new Queue(\"mail\");\n  \
                 const opts = {{ repeat: {{ every: 1000 }} }};\n{body}\n}}\n"
            )
        };
        let local = main("  q.add(\"x\", {}, opts);");
        let files = [("main.ts", local.as_str())];
        assert_eq!(schedules(&files, ""), ["mail schedule | main.ts:mail:schedule"]);
        let (problem, to) = schedule_runs(&files, "", "main.ts#main", "main.ts:mail:schedule");
        assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]));
        let hidden = main("  const later = (opts: object) => q.add(\"x\", {}, opts);\n  later({});");
        assert!(schedules(&[("main.ts", &hidden)], "").is_empty(), "{hidden}");
        // So does a function of its name the inner body hoists.
        let hoisted = main("  const later = () => {\n    q.add(\"x\", {}, opts);\n    function opts() {}\n  };\n  later();");
        assert!(schedules(&[("main.ts", &hoisted)], "").is_empty(), "{hoisted}");
    }

    /// A sink only takes the functions it is handed: the walk does not run them, so an add in one
    /// is no schedule, and the check finds no site for it. A function its arguments call runs.
    #[test]
    fn a_function_handed_to_a_sink_does_not_run() {
        let main = |body: &str| {
            format!("import {{ Queue }} from \"bullmq\";\nexport function main() {{\n  const q = new Queue(\"mail\");\n{body}\n}}\n")
        };
        let handed = main("  q.add(\"once\", () => {\n    q.add(\"tick\", {}, { repeat: { every: 1000 } });\n  });");
        let files = [("main.ts", handed.as_str())];
        assert!(schedules(&files, "").is_empty(), "{handed}");
        let (problem, _) = schedule_runs(&files, "", "main.ts#main", "main.ts:mail:schedule");
        assert!(problem.is_some(), "{handed}");
        let made = main("  q.add(\"once\", (() => {\n    q.add(\"tick\", {}, { repeat: { every: 1000 } });\n    return {};\n  })());");
        let files = [("main.ts", made.as_str())];
        assert_eq!(schedules(&files, ""), ["mail schedule | main.ts:mail:schedule"], "{made}");
        let (problem, to) = schedule_runs(&files, "", "main.ts#main", "main.ts:mail:schedule");
        assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]));
    }

    /// A function an assignment makes runs only when a plain `=` gives it a name the function
    /// calls, as the walk runs it (and `Entries` reads it): one never called, a member's, or one
    /// assigned by another operator makes no schedule.
    #[test]
    fn an_assigned_function_schedules_only_when_called_by_its_name() {
        let main = |body: &str| {
            format!("import {{ Queue }} from \"bullmq\";\nexport function main() {{\n  const q = new Queue(\"mail\");\n{body}\n}}\n")
        };
        let add = "{ q.add(\"x\", {}, { repeat: { every: 1000 } }); }";
        let called = main(&format!("  let start;\n  start = () => {add};\n  start();"));
        let files = [("main.ts", called.as_str())];
        assert_eq!(schedules(&files, ""), ["mail schedule | main.ts:mail:schedule"], "{called}");
        let (problem, to) = schedule_runs(&files, "", "main.ts#main", "main.ts:mail:schedule");
        assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{called}");
        for body in [
            format!("  let start;\n  start = () => {add};"),
            format!("  const jobs: {{ run?: () => void }} = {{}};\n  jobs.run = () => {add};\n  jobs.run();"),
            format!("  let run: (() => void) | undefined;\n  run ||= () => {add};\n  run();"),
        ] {
            let text = main(&body);
            let files = [("main.ts", text.as_str())];
            let (problem, to) = schedule_runs(&files, "", "main.ts#main", "main.ts:mail:schedule");
            assert!(matches!(to.as_slice(), [Some(e)] if e.contains("no handler at site")), "the walk runs it: {text}");
            assert!(problem.is_some(), "{text}");
            assert!(schedules(&files, "").is_empty(), "{text}");
        }
    }

    /// A loop head's, a `switch` case's and a `catch` parameter's names hide options of their
    /// name only inside, as a block's do: the `const` around holds its repeat after them, for
    /// discovery and the check alike.
    #[test]
    fn a_loop_switch_or_catch_name_hides_repeating_options_only_inside() {
        let main = |body: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nexport function main(k: number) {{\n  const q = new Queue(\"mail\");\n  \
                 const opts = {{ repeat: {{ every: 1000 }} }};\n{body}\n  q.add(\"x\", {{}}, opts);\n}}\n"
            )
        };
        for inner in [
            "  for (const opts of []) {}",
            "  for (const opts in {}) {}",
            "  for (let opts = 0; opts < 1; opts++) {}",
            "  switch (k) {\n    case 1:\n      const opts = 1;\n  }",
            "  try {} catch (opts) {}",
            "  {\n    const opts = 1;\n  }",
        ] {
            let text = main(inner);
            let files = [("main.ts", text.as_str())];
            assert_eq!(schedules(&files, ""), ["mail schedule | main.ts:mail:schedule"], "{text}");
            // The check reads the site as discovery does. (The walk does not scope a block's names
            // yet, so what its run sends to is not asserted.)
            let (problem, _) = schedule_runs(&files, "", "main.ts#main", "main.ts:mail:schedule");
            assert_eq!(problem, None, "{text}");
        }
        // Inside the `catch`, its parameter is the options: they do not repeat.
        let caught = "import { Queue } from \"bullmq\";\nexport function main() {\n  const q = new Queue(\"mail\");\n  \
                      const opts = { repeat: { every: 1000 } };\n  try {} catch (opts) {\n    q.add(\"x\", {}, opts);\n  }\n}\n";
        assert!(schedules(&[("main.ts", caught)], "").is_empty(), "{caught}");
    }

    /// Options a local function returns repeat as a workspace function's do: the walk runs local helpers.
    /// A parameter of the helper's name hides it.
    #[test]
    fn options_a_local_function_returns_repeat() {
        let main = |body: &str| {
            format!("import {{ Queue }} from \"bullmq\";\nexport function main() {{\n  const q = new Queue(\"mail\");\n{body}\n}}\n")
        };
        for helper in [
            "  function options() {\n    return { repeat: { every: 1000 } };\n  }",
            "  const options = () => ({ repeat: { every: 1000 } });",
            "  const options = function () {\n    return { repeat: { every: 1000 } };\n  };",
        ] {
            let text = main(&format!("{helper}\n  q.add(\"tick\", {{}}, options());"));
            let files = [("main.ts", text.as_str())];
            assert_eq!(schedules(&files, ""), ["mail schedule | main.ts:mail:schedule"], "{text}");
            let (problem, to) = schedule_runs(&files, "", "main.ts#main", "main.ts:mail:schedule");
            assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{text}");
        }
        // One that returns no repeat is no schedule.
        let plain = main("  function options() {\n    return { delay: 1 };\n  }\n  q.add(\"tick\", {}, options());");
        assert!(schedules(&[("main.ts", &plain)], "").is_empty(), "{plain}");
        let hidden = main(
            "  function options() {\n    return { repeat: { every: 1000 } };\n  }\n  \
             const later = (options: () => object) => q.add(\"x\", {}, options());\n  later(() => ({}));",
        );
        assert!(schedules(&[("main.ts", &hidden)], "").is_empty(), "{hidden}");
    }

    /// Options a helper returns through a `const` of its own body repeat as an object it returns
    /// does: `const opts = { repeat }; return opts`. A `let` it may assign again, or a `const` of
    /// a function made in it, is not followed.
    #[test]
    fn options_a_helper_returns_through_its_own_const_repeat() {
        let main = |body: &str| {
            format!("import {{ Queue }} from \"bullmq\";\nexport function main() {{\n  const q = new Queue(\"mail\");\n{body}\n}}\n")
        };
        let returned = "function options() {\n  const opts = { repeat: { every: 1000 } };\n  return opts;\n}\n";
        let top = format!("{returned}{}", main("  q.add(\"tick\", {}, options());"));
        let local = main(&format!("  {}\n  q.add(\"tick\", {{}}, options());", returned.replace('\n', "\n  ").trim_end()));
        for text in [&top, &local] {
            let files = [("main.ts", text.as_str())];
            assert_eq!(schedules(&files, ""), ["mail schedule | main.ts:mail:schedule"], "{text}");
            let (problem, to) = schedule_runs(&files, "", "main.ts#main", "main.ts:mail:schedule");
            assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{text}");
        }
        for helper in [
            "function options() {\n  let opts = { repeat: { every: 1000 } };\n  opts = {};\n  return opts;\n}\n",
            "function options() {\n  const make = () => {\n    const opts = { repeat: { every: 1000 } };\n    return opts;\n  };\n  \
             return opts;\n}\n",
        ] {
            let text = format!("{helper}{}", main("  q.add(\"tick\", {}, options());"));
            assert!(schedules(&[("main.ts", &text)], "").is_empty(), "{text}");
        }
    }

    /// A class made inside a function is not indexed, so the walk never runs its methods: an add in
    /// one, or in a function only such a method calls, is no schedule, and the check finds no site.
    /// A top-level class's method is an entry of its own and still schedules.
    #[test]
    fn an_add_in_a_nested_class_is_no_schedule() {
        let main = |body: &str| {
            format!("import {{ Queue }} from \"bullmq\";\nexport function main() {{\n  const q = new Queue(\"mail\");\n{body}\n}}\n")
        };
        let add = "q.add(\"t\", {}, { repeat: 1 })";
        for body in [
            format!("  class C {{\n    run() {{\n      {add};\n    }}\n  }}\n  new C().run();"),
            format!(
                "  function helper() {{\n    {add};\n  }}\n  class C {{\n    run() {{\n      helper();\n    }}\n  }}\n  new C().run();"
            ),
        ] {
            let text = main(&body);
            let files = [("main.ts", text.as_str())];
            assert!(schedules(&files, "").is_empty(), "{text}");
            let (problem, _) = schedule_runs(&files, "", "main.ts#main", "main.ts:mail:schedule");
            assert!(problem.is_some(), "{text}");
        }
        let top = format!(
            "import {{ Queue }} from \"bullmq\";\nexport class Jobs {{\n  run() {{\n    const q = new Queue(\"mail\");\n    {add};\n  }}\n}}\n"
        );
        let files = [("main.ts", top.as_str())];
        assert_eq!(schedules(&files, ""), ["mail schedule | main.ts:mail:schedule"], "{top}");
        let (problem, to) = schedule_runs(&files, "", "main.ts#Jobs.run", "main.ts:mail:schedule");
        assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{top}");
    }

    /// A handler an entry point registers on a typed receiver (`jobs: Jobs`, `this.jobs` of a
    /// field typed `Jobs`) runs later too, as the walk names the call by the type: an add in it
    /// is no schedule. An untyped receiver of that name is no `Jobs`.
    #[test]
    fn an_add_in_a_handler_registered_on_a_typed_receiver_is_no_schedule() {
        let catalog = "[[entry_point]]\nform = \"call\"\nmodule = \"@acme/jobs\"\nfunction = \"Jobs.registerAfter\"\nhandler = 1\nactor = \"Queue\"\n";
        let head = "import { Queue } from \"bullmq\";\nimport type { Jobs } from \"@acme/jobs\";\n";
        let add = "q.add(\"x\", {}, { repeat: 1 })";
        let adds = |text: &str| -> Vec<String> {
            schedules(&[("main.ts", text)], catalog).into_iter().filter(|s| s.ends_with(":schedule")).collect()
        };
        let param = format!(
            "{head}export function main(jobs: Jobs) {{\n  const q = new Queue(\"mail\");\n  jobs.registerAfter(\"x\", () => {add});\n}}\n"
        );
        assert_eq!(adds(&param), Vec::<String>::new(), "{param}");
        let field = format!(
            "{head}export class Worker {{\n  private jobs: Jobs;\n  start() {{\n    const q = new Queue(\"mail\");\n    \
             this.jobs.registerAfter(\"x\", () => {add});\n  }}\n}}\n"
        );
        assert_eq!(adds(&field), Vec::<String>::new(), "{field}");
        // An arrow in the method keeps its `this`: the field's class still names the call.
        let nested = format!(
            "{head}export class Worker {{\n  private jobs: Jobs;\n  start() {{\n    const q = new Queue(\"mail\");\n    \
             const go = () => this.jobs.registerAfter(\"x\", () => {add});\n    go();\n  }}\n}}\n"
        );
        assert_eq!(adds(&nested), Vec::<String>::new(), "{nested}");
        let untyped = param.replace("main(jobs: Jobs)", "main(jobs)");
        assert_eq!(adds(&untyped), ["mail schedule | main.ts:mail:schedule"]);
    }

    /// A named function the setup reaches only through what it does not run (a handler an entry
    /// point registers, an element's inline event prop, a `useCallback` bound to no name or never
    /// called) does not run in setup: its add is no schedule. Called directly, or through a
    /// `useCallback` the component calls by name, it runs.
    #[test]
    fn an_add_reached_only_through_a_deferred_function_is_no_schedule() {
        let page = |body: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nimport {{ useCallback }} from \"react\";\nimport cron from \"node-cron\";\n\
                 export function Page() {{\n  const q = new Queue(\"mail\");\n  \
                 const enqueue = () => q.add(\"x\", {{}}, {{ repeat: {{ every: 1 }} }});\n{body}\n}}\n"
            )
        };
        let adds =
            |text: &str| -> Vec<String> { schedules(&[("Page.tsx", text)], "").into_iter().filter(|s| s.ends_with(":schedule")).collect() };
        for body in [
            "  cron.schedule(\"* * * * *\", () => enqueue());\n  return null;",
            "  return <button onClick={() => enqueue()}>x</button>;",
            "  const save = useCallback(() => enqueue(), []);\n  return <button>x</button>;",
            "  return <button onClick={useCallback(() => enqueue(), [])}>x</button>;",
        ] {
            let text = page(body);
            assert_eq!(adds(&text), Vec::<String>::new(), "{text}");
        }
        for body in ["  enqueue();\n  return null;", "  const save = useCallback(() => enqueue(), []);\n  save();\n  return null;"] {
            let text = page(body);
            assert_eq!(adds(&text), ["mail schedule | Page.tsx:mail:schedule"], "{text}");
            let (problem, to) = schedule_runs(&[("Page.tsx", &text)], "", "Page.tsx#Page", "Page.tsx:mail:schedule");
            assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{text}");
        }
    }

    /// A function the setup returns, an arrow's body makes or a property of an object bound to no
    /// name holds is only made: the walk does not run it there, even an object handed to a call. An
    /// add in it is no schedule, nor one a named
    /// function makes that only such a function calls. One called at once or handed a call runs, and
    /// so does one called through the name its object is bound to.
    #[test]
    fn an_add_in_a_function_the_setup_only_makes_is_no_schedule() {
        let main = |body: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\ndeclare function register(o: object): void;\nexport function main() {{\n  \
                 const q = new Queue(\"mail\");\n  const enqueue = () => q.add(\"x\", {{}}, {{ repeat: {{ every: 1 }} }});\n{body}\n}}\n"
            )
        };
        let add = "q.add(\"x\", {}, { repeat: { every: 1 } })";
        for body in [
            format!("  return () => {{ {add}; }};"),
            format!("  const f = () => () => {{ {add}; }};\n  f();"),
            format!("  register({{ run: () => {{ {add}; }} }});"),
            format!("  return {{ run() {{ {add}; }} }};"),
            "  return () => enqueue();".to_owned(),
            "  register({ run: () => enqueue() });".to_owned(),
            // Nor through a workspace function handed the object, which the walk does not call it from.
            format!("  runAll({{ run: () => {{ {add}; }} }});\n  function runAll(o: {{ run: () => void }}) {{\n    o.run();\n  }}"),
            // Nor one of an object bound to a name that is not called through it, as discovery reads it (`Entries`).
            format!("  const jobs = {{ run: () => {{ {add}; }} }};"),
            format!("  const jobs = {{ run() {{ {add}; }} }};\n  register(jobs);"),
            format!("  const jobs = {{ inner: {{ run: () => {{ {add}; }} }} }};"),
            "  const jobs = { run: () => enqueue() };".to_owned(),
        ] {
            let text = main(&body);
            let files = [("main.ts", text.as_str())];
            assert!(schedules(&files, "").is_empty(), "{text}");
            let (_, to) = schedule_runs(&files, "", "main.ts#main", "main.ts:mail:schedule");
            assert_ne!(to, [Some("mail".to_owned())], "the walk does not run it either: {text}");
        }
        for body in [
            format!("  (() => {{ {add}; }})();"),
            format!("  ['a'].forEach(() => {{ {add}; }});"),
            format!("  register(() => {{ {add}; }});"),
            "  register(() => enqueue());".to_owned(),
            // An object bound to a name may be called through it, as the walk does.
            format!("  const jobs = {{ run: () => {{ {add}; }} }};\n  jobs.run();"),
            format!("  const jobs = {{ run() {{ {add}; }} }};\n  jobs.run();"),
            "  const jobs = { run: () => enqueue() };\n  jobs.run();".to_owned(),
        ] {
            let text = main(&body);
            let files = [("main.ts", text.as_str())];
            assert_eq!(schedules(&files, ""), ["mail schedule | main.ts:mail:schedule"], "{text}");
            let (problem, to) = schedule_runs(&files, "", "main.ts#main", "main.ts:mail:schedule");
            assert_eq!((problem, to), (None, vec![Some("mail".to_owned())]), "{text}");
        }
    }

    /// A parameter or local hides an imported class of its name, and a namespace import's root:
    /// `new Queue("mail")` there is not the `bullmq` one, as the walk reads it.
    #[test]
    fn a_parameter_hides_an_imported_client_class() {
        let given = |body: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nimport * as bull from \"bullmq\";\ninterface Other {{ new (n: string): any }}\n{body}\n"
            )
        };
        for body in [
            "export function main(Queue: Other) {\n  const q = new Queue(\"mail\");\n  q.add(\"x\", {}, { repeat: { every: 1 } });\n}",
            "export function main(bull: { Queue: Other }) {\n  const q = new bull.Queue(\"mail\");\n  q.add(\"x\", {}, { repeat: { every: 1 } });\n}",
            "export function main(make: () => Other) {\n  const Queue = make();\n  const q = new Queue(\"mail\");\n  \
             q.add(\"x\", {}, { repeat: { every: 1 } });\n}",
        ] {
            let text = given(body);
            assert!(schedules(&[("main.ts", &text)], "").is_empty(), "{text}");
        }
        let around = given("export function main() {\n  const q = new Queue(\"mail\");\n  q.add(\"x\", {}, { repeat: { every: 1 } });\n}");
        assert_eq!(schedules(&[("main.ts", &around)], ""), ["mail schedule | main.ts:mail:schedule"]);
    }

    /// A `module = "*"` sink that names its queue by an argument is a schedule on any value the
    /// function was handed or binds, as the walk finds it (Rule 6.14): no client made for a queue.
    #[test]
    fn a_wildcard_sink_with_a_target_argument_schedules_on_a_parameter() {
        let catalog = "[[sink]]\nmodule = \"*\"\nfunction = \"dispatch\"\npayload = 1\nactor = \"Queue\"\ntarget_arg = 0\nrepeat_arg = 2\n";
        let main = "export function main(context: { dispatch(q: string, job: object, o: object): void }) {\n  \
                    context.dispatch(\"digest\", {}, { repeat: { every: 1 } });\n}\n";
        assert_eq!(schedules(&[("main.ts", main)], catalog), ["digest schedule | main.ts:digest:schedule"]);
        // Its method matches with `*` as the catalog's lookup does.
        let any = catalog.replace("\"dispatch\"", "\"*\"");
        assert_eq!(schedules(&[("main.ts", main)], &any), ["digest schedule | main.ts:digest:schedule"]);
        let (problem, to) = schedule_runs(&[("main.ts", main)], catalog, "main.ts#main", "main.ts:digest:schedule");
        assert_eq!((problem, to), (None, vec![Some("digest".to_owned())]));
        // A global's or an import's dispatch is no value the code was handed.
        let global = "import { context } from \"./ctx\";\nexport function main() {\n  context.dispatch(\"digest\", {}, { repeat: { every: 1 } });\n}\n";
        let ctx = "export const context = { dispatch(q: string, job: object, o: object) {} };\n";
        assert!(schedules(&[("main.ts", global), ("ctx.ts", ctx)], catalog).is_empty());
    }

    /// A sink's class and method match with `*` as the walk's catalog lookup does: `Jobs.*` and
    /// `*.add` both name `new Jobs("mail").add(…)`.
    #[test]
    fn a_schedule_sink_matches_a_wildcard_class_or_method() {
        let main = "import { Jobs } from \"@acme/jobs\";\n\
                    export function main() { const j = new Jobs(\"mail\"); j.add({}, { repeat: 1 }); }\n";
        for function in ["Jobs.*", "*.add"] {
            let catalog =
                format!("[[sink]]\nmodule = \"@acme/jobs\"\nfunction = \"{function}\"\npayload = 0\nactor = \"Queue\"\nrepeat_arg = 1\n");
            assert_eq!(schedules(&[("main.ts", main)], &catalog), ["mail schedule | main.ts:mail:schedule"], "{function}");
        }
    }

    /// A client made at the module's top level is a store the walk changes, not a sink it calls:
    /// its repeatable add is no schedule, only one a function makes is.
    #[test]
    fn a_module_level_client_has_no_schedule() {
        let main = "import { Queue } from \"bullmq\";\nconst q = new Queue(\"mail\");\n\
                    export function main() {\n  q.add(\"x\", {}, { repeat: { every: 1000 } });\n}\n";
        assert!(schedules(&[("main.ts", main)], "").is_empty());
    }

    /// What `files` suggests, by id and site, and the health of `site` as a Click of `entry`.
    fn dom_events(files: &[(&str, &str)], entry: &str, site: &str) -> (Vec<String>, Option<String>) {
        let sources = crate::workspace::Sources::from_files(
            Path::new("/src"),
            files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect(),
        );
        let catalog = Catalog::builtin();
        let allocs: Vec<oxc_allocator::Allocator> = sources.texts.iter().map(|_| oxc_allocator::Allocator::default()).collect();
        let mut broken = Vec::new();
        let programs = crate::workspace::parse(&sources, &allocs, &mut broken);
        let ws = crate::workspace::Workspace::index(&sources, &programs, &catalog);
        let found = super::find(&ws, &programs).into_iter().map(|s| format!("{} | {}", s.id, s.entry.site.unwrap_or_default())).collect();
        let e = crate::Entry { entry: entry.into(), actor: "User".into(), event: Some("Click".into()), site: Some(site.into()) };
        let h = crate::check::check_sources(&sources, &[("case".to_owned(), e)], &catalog);
        (found, h[0].problem.clone())
    }

    /// A handler destructured from what a workspace function returns is made there, and the walk
    /// runs it (Rule 1.21): its DOM event is a use case, and its site is healthy. One from an
    /// outside package's call may be data, and is not.
    #[test]
    fn a_handler_destructured_from_a_workspace_call_names_a_dom_event() {
        let hook = "export function useMarker() {\n  return { mark: () => \"marked\" };\n}\n";
        let page = |from: &str| {
            format!(
                "import {{ useMarker }} from \"{from}\";\nexport function Page() {{\n  const {{ mark }} = useMarker();\n  \
                 return <button onClick={{mark}}>x</button>;\n}}\n"
            )
        };
        let ours = page("./useMarker");
        let files = [("useMarker.ts", hook), ("Page.tsx", ours.as_str())];
        let (found, problem) = dom_events(&files, "Page.tsx#Page", "Page.tsx:mark");
        assert_eq!(found, ["page-mark-click | Page.tsx:mark"]);
        assert_eq!(problem, None);
        let sources = crate::workspace::Sources::from_files(
            Path::new("/src"),
            files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect(),
        );
        let e = crate::Entry {
            entry: "Page.tsx#Page".into(),
            actor: "User".into(),
            event: Some("Click".into()),
            site: Some("Page.tsx:mark".into()),
        };
        let opts = crate::Options::new(crate::Tier::One, crate::Level::Function);
        crate::analyze_sources(&sources, Path::new("/src"), &e, &opts).unwrap();
        // Behind a type-only wrapper (`{ … } as const`) the object is what it wraps, as the walk evaluates it.
        let wrapped = "export function useMarker() {\n  return { mark: () => \"marked\" } as const;\n}\n";
        let files = [("useMarker.ts", wrapped), ("Page.tsx", ours.as_str())];
        let (found, problem) = dom_events(&files, "Page.tsx#Page", "Page.tsx:mark");
        assert_eq!((found, problem), (vec!["page-mark-click | Page.tsx:mark".to_owned()], None));
        let sources = crate::workspace::Sources::from_files(
            Path::new("/src"),
            files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect(),
        );
        crate::analyze_sources(&sources, Path::new("/src"), &e, &opts).unwrap();
        let theirs = page("outside-hooks");
        let (found, problem) = dom_events(&[("Page.tsx", theirs.as_str())], "Page.tsx#Page", "Page.tsx:mark");
        assert!(found.is_empty(), "{found:?}");
        assert!(problem.is_some());
        // A parameter of the hook's name hides the import: the walk calls the parameter.
        let hidden = ours.replace("export function Page()", "export function Page(useMarker: () => { mark: string })");
        let (found, problem) = dom_events(&[("useMarker.ts", hook), ("Page.tsx", hidden.as_str())], "Page.tsx#Page", "Page.tsx:mark");
        assert!(found.is_empty(), "{found:?}");
        assert!(problem.is_some());
    }

    /// A member of an object a workspace call returns, read through the name it is bound to
    /// (`const actions = useMarker(); onClick={actions.mark}`), is a handler when the key holds a
    /// function there: the walk runs it (Rule 1.21). A key the object lacks is no handler, and one whose
    /// value cannot be read (another call's result) is neither offered nor reported broken.
    #[test]
    fn a_member_of_an_object_a_workspace_call_returns_names_a_dom_event() {
        let hook = "export function useMarker() {\n  return { mark: () => \"marked\", later: build() };\n}\n\
                    function build() {\n  return 1;\n}\n";
        let run = |name: &str| {
            let text = format!(
                "import {{ useMarker }} from \"./useMarker\";\nexport function Page() {{\n  const actions = useMarker();\n  \
                 return <button onClick={{actions.{name}}}>x</button>;\n}}\n"
            );
            dom_events(&[("useMarker.ts", hook), ("Page.tsx", text.as_str())], "Page.tsx#Page", &format!("Page.tsx:{name}"))
        };
        assert_eq!(run("mark"), (vec!["page-mark-click | Page.tsx:mark".to_owned()], None));
        let (found, problem) = run("other");
        assert!(found.is_empty() && problem.is_some(), "{found:?} {problem:?}");
        let (found, problem) = run("later");
        assert!(found.is_empty(), "{found:?}");
        assert_eq!(problem, None);
        // Behind type-only wrappers, the call's or what it awaits, as the walk evaluates them.
        for (asyncness, init) in [
            ("", "useMarker() as { mark: () => string }"),
            ("", "useMarker()!"),
            ("async ", "(await useMarker()) as { mark: () => string }"),
            ("async ", "await (useMarker() as { mark: () => string })"),
        ] {
            let text = format!(
                "import {{ useMarker }} from \"./useMarker\";\nexport {asyncness}function Page() {{\n  const actions = {init};\n  \
                 return <button onClick={{actions.mark}}>x</button>;\n}}\n"
            );
            let found = dom_events(&[("useMarker.ts", hook), ("Page.tsx", text.as_str())], "Page.tsx#Page", "Page.tsx:mark");
            assert_eq!(found, (vec!["page-mark-click | Page.tsx:mark".to_owned()], None), "{init}");
        }
        // And the walk runs the function the key holds.
        let text = "import { useMarker } from \"./useMarker\";\nexport function Page() {\n  const actions = useMarker();\n  \
                    return <button onClick={actions.mark}>x</button>;\n}\n";
        let sources = crate::workspace::Sources::from_files(
            Path::new("/src"),
            [("useMarker.ts", hook), ("Page.tsx", text)].iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect(),
        );
        let e = crate::Entry {
            entry: "Page.tsx#Page".into(),
            actor: "User".into(),
            event: Some("Click".into()),
            site: Some("Page.tsx:mark".into()),
        };
        crate::analyze_sources(&sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function)).unwrap();
    }

    /// A name bound from a workspace call is a handler when the callee returns a function, or an
    /// object whose key holds one (made there, or a function the callee makes, `return { mark }`):
    /// the walk runs it. A key holding data (a prop forwarded) is no handler, and a return that
    /// cannot be read (another call's result) is neither offered nor reported broken.
    #[test]
    fn a_handler_bound_from_a_workspace_call_is_read_from_what_it_returns() {
        let make = "export function makeSave() {\n  return () => fetch(\"/save\");\n}\n\
                    export function getActions(props: { onSave: () => void }) {\n  return { onSave: props.onSave };\n}\n\
                    export function useMarker() {\n  const mark = () => \"marked\";\n  return { mark };\n}\n\
                    export function later() {\n  return makeSave();\n}\n";
        let page = |bind: &str, name: &str| {
            format!(
                "import {{ makeSave, getActions, useMarker, later }} from \"./make\";\n\
                 export function Page(props: {{ onSave: () => void }}) {{\n  {bind};\n  \
                 return <button onClick={{{name}}}>x</button>;\n}}\n"
            )
        };
        let run = |bind: &str, name: &str| {
            let text = page(bind, name);
            dom_events(&[("make.ts", make), ("Page.tsx", text.as_str())], "Page.tsx#Page", &format!("Page.tsx:{name}"))
        };
        let (found, problem) = run("const save = makeSave()", "save");
        assert_eq!((found, problem), (vec!["page-save-click | Page.tsx:save".to_owned()], None));
        let (found, problem) = run("const { mark } = useMarker()", "mark");
        assert_eq!((found, problem), (vec!["page-mark-click | Page.tsx:mark".to_owned()], None));
        let (found, problem) = run("const { onSave } = getActions(props)", "onSave");
        assert!(found.is_empty(), "{found:?}");
        assert!(problem.is_some());
        let (found, problem) = run("const save = later()", "save");
        assert!(found.is_empty(), "{found:?}");
        assert_eq!(problem, None);
        // Such a name hides the file's function of that name: still not offered.
        let shadowing = format!("{}export function save() {{\n  fetch(\"/top\");\n}}\n", page("const save = later()", "save"));
        let (found, _) = dom_events(&[("make.ts", make), ("Page.tsx", shadowing.as_str())], "Page.tsx#Page", "Page.tsx:save");
        assert!(!found.iter().any(|f| f.starts_with("page-save-click")), "{found:?}");
        // And the walk runs the function returned.
        let text = page("const save = makeSave()", "save");
        let sources = crate::workspace::Sources::from_files(
            Path::new("/src"),
            [("make.ts", make), ("Page.tsx", text.as_str())].iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect(),
        );
        let e = crate::Entry {
            entry: "Page.tsx#Page".into(),
            actor: "User".into(),
            event: Some("Click".into()),
            site: Some("Page.tsx:save".into()),
        };
        crate::analyze_sources(&sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function)).unwrap();
    }

    /// A function a function the file does not index makes (an IIFE's `const save = () => …`) is
    /// the component's handler to the check, as the walk runs it; data such a function binds
    /// (`const save = props.onSave`) still hides the file's name and is reported.
    #[test]
    fn a_function_an_unindexed_function_makes_is_a_handler_to_the_check() {
        let page = |bind: &str| {
            format!(
                "export function Page(props: {{ onSave: () => void }}) {{\n  return (() => {{\n    {bind};\n    \
                 return <button onClick={{save}}>x</button>;\n  }})();\n}}\n"
            )
        };
        let made = page("const save = () => fetch(\"/save\")");
        let files = [("Page.tsx", made.as_str())];
        let (_, problem) = dom_events(&files, "Page.tsx#Page", "Page.tsx:save");
        assert_eq!(problem, None, "{made}");
        let sources = crate::workspace::Sources::from_files(Path::new("/src"), vec![("Page.tsx".to_owned(), made.clone())]);
        let e = crate::Entry {
            entry: "Page.tsx#Page".into(),
            actor: "User".into(),
            event: Some("Click".into()),
            site: Some("Page.tsx:save".into()),
        };
        let opts = crate::Options::new(crate::Tier::One, crate::Level::Function);
        crate::analyze_sources(&sources, Path::new("/src"), &e, &opts).unwrap_or_else(|err| panic!("{made}: {err}"));
        let data = page("const save = props.onSave");
        let (_, problem) = dom_events(&[("Page.tsx", data.as_str())], "Page.tsx#Page", "Page.tsx:save");
        assert!(problem.is_some(), "{data}");
    }

    /// The same names bound in a block are read from what the callee returns too, and a returned
    /// member is a function when the callee makes its key one (`return handlers.save`), data when
    /// it reads a parameter (`props.onSave`), and not known otherwise (`window.onSave`).
    #[test]
    fn a_handler_bound_in_a_block_or_returned_as_a_member_is_read_from_what_it_returns() {
        let make = "export function makeSave() {\n  return () => fetch(\"/save\");\n}\n\
                    export function getActions(props: { onSave: () => void }) {\n  return { onSave: props.onSave };\n}\n\
                    export function useMarker() {\n  const mark = () => \"marked\";\n  return { mark };\n}\n\
                    export function later() {\n  return makeSave();\n}\n\
                    export function makeHandlers() {\n  const handlers = { save: () => fetch(\"/h\") };\n  return handlers.save;\n}\n\
                    export function makeKeyed() {\n  const handlers = { save: () => fetch(\"/k\") };\n  return { save: handlers.save };\n}\n\
                    export function fromWindow() {\n  return window.onSave;\n}\n";
        let page = |bind: &str, name: &str, in_block: bool| {
            let body = format!("{bind};\n  return <button onClick={{{name}}}>x</button>;");
            let body = if in_block { format!("if (props) {{\n    {body}\n  }}\n  return null;") } else { body };
            format!(
                "import {{ makeSave, getActions, useMarker, later, makeHandlers, makeKeyed, fromWindow }} from \"./make\";\n\
                 export function Page(props: {{ onSave: () => void }}) {{\n  {body}\n}}\n"
            )
        };
        let run = |bind: &str, name: &str, in_block: bool| {
            let text = page(bind, name, in_block);
            let files = [("make.ts", make), ("Page.tsx", text.as_str())];
            let (found, problem) = dom_events(&files, "Page.tsx#Page", &format!("Page.tsx:{name}"));
            (found.into_iter().any(|f| f.starts_with(&format!("page-{}-click", slug(name)))), problem.is_some(), text)
        };
        let offered = |bind: &str, name: &str, in_block: bool| {
            let (found, problem, text) = run(bind, name, in_block);
            assert_eq!((found, problem), (true, false), "{text}");
            // The walk runs it.
            let sources = crate::workspace::Sources::from_files(
                Path::new("/src"),
                vec![("make.ts".to_owned(), make.to_owned()), ("Page.tsx".to_owned(), text.clone())],
            );
            let e = crate::Entry {
                entry: "Page.tsx#Page".into(),
                actor: "User".into(),
                event: Some("Click".into()),
                site: Some(format!("Page.tsx:{name}")),
            };
            let opts = crate::Options::new(crate::Tier::One, crate::Level::Function);
            crate::analyze_sources(&sources, Path::new("/src"), &e, &opts).unwrap_or_else(|err| panic!("{text}: {err}"));
        };
        for in_block in [true, false] {
            if in_block {
                offered("const save = makeSave()", "save", in_block);
                offered("const { mark } = useMarker()", "mark", in_block);
                // Forwarded data is still no handler, and still reported.
                let (found, problem, text) = run("const { onSave } = getActions(props)", "onSave", in_block);
                assert_eq!((found, problem), (false, true), "{text}");
                let (found, problem, text) = run("const save = later()", "save", in_block);
                assert_eq!((found, problem), (false, false), "{text}");
            }
            offered("const save = makeHandlers()", "save", in_block);
            offered("const { save } = makeKeyed()", "save", in_block);
            let (found, problem, text) = run("const save = fromWindow()", "save", in_block);
            assert_eq!((found, problem), (false, false), "{text}");
        }
    }

    /// A workspace function the file imports names a DOM event's handler, as the walk runs it
    /// (`flow::Run::eval_jsx`); an imported value that is no function does not, nor does a
    /// parameter of its name.
    #[test]
    fn an_imported_workspace_function_names_a_dom_event() {
        let actions = "export function save() {\n  return \"saved\";\n}\nexport const label = \"x\";\n";
        let page = |handed: &str| {
            format!(
                "import {{ save, label }} from \"./actions\";\nexport function Component() {{\n  \
                 return <button onClick={{{handed}}}>{{label}}</button>;\n}}\n"
            )
        };
        let ours = page("save");
        let files = [("actions.ts", actions), ("Component.tsx", ours.as_str())];
        let (found, problem) = dom_events(&files, "Component.tsx#Component", "Component.tsx:save");
        assert_eq!(found, ["component-save-click | Component.tsx:save"]);
        assert_eq!(problem, None);
        let sources = crate::workspace::Sources::from_files(
            Path::new("/src"),
            files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect(),
        );
        let e = crate::Entry {
            entry: "Component.tsx#Component".into(),
            actor: "User".into(),
            event: Some("Click".into()),
            site: Some("Component.tsx:save".into()),
        };
        let opts = crate::Options::new(crate::Tier::One, crate::Level::Function);
        crate::analyze_sources(&sources, Path::new("/src"), &e, &opts).unwrap();
        let data = page("label");
        let (found, problem) =
            dom_events(&[("actions.ts", actions), ("Component.tsx", &data)], "Component.tsx#Component", "Component.tsx:label");
        assert!(found.is_empty(), "{found:?}");
        assert!(problem.is_some());
        let hidden = ours.replace("export function Component()", "export function Component({ save }: { save: () => void })");
        let (found, problem) =
            dom_events(&[("actions.ts", actions), ("Component.tsx", &hidden)], "Component.tsx#Component", "Component.tsx:save");
        assert!(found.is_empty(), "{found:?}");
        assert!(problem.is_some());
    }

    /// A component's parameter hides a function of that name the file makes: `onClick={save}` in
    /// `Button({ save })` is a prop, whoever renders Button makes it, so it is no use case.
    #[test]
    fn a_parameter_hides_a_handler_of_its_name() {
        let button = "function save() {\n  return \"saved\";\n}\n\
                      export function Button({ save }: { save: () => void }) {\n  return <button onClick={save}>x</button>;\n}\n";
        let (found, problem) = dom_events(&[("Button.tsx", button)], "Button.tsx#Button", "Button.tsx:save");
        assert!(found.is_empty(), "{found:?}");
        assert!(problem.is_some());
    }

    /// An object's key names the last of a member path (`handlers.remove`), as the walk reads it,
    /// but no bare handler: `onClick={remove}` is unbound there.
    #[test]
    fn an_object_key_names_a_member_path_handler_only() {
        let row = |handed: &str| {
            format!(
                "export function Row() {{\n  const handlers = {{ remove: () => \"removed\" }};\n  return <button onClick={{{handed}}} />;\n}}\n"
            )
        };
        let (found, problem) = dom_events(&[("Row.tsx", &row("handlers.remove"))], "Row.tsx#Row", "Row.tsx:remove");
        assert_eq!(found, ["row-remove-click | Row.tsx:remove"], "{found:?}");
        assert_eq!(problem, None);
        let (found, problem) = dom_events(&[("Row.tsx", &row("remove"))], "Row.tsx#Row", "Row.tsx:remove");
        assert!(found.is_empty(), "{found:?}");
        assert!(problem.is_some());
    }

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

    #[test]
    fn a_dom_events_table_names_its_event() {
        let entry = crate::Entry {
            entry: "App.tsx#SaveButton".into(),
            actor: "User".into(),
            event: Some("Click".into()),
            site: Some("App.tsx:save".into()),
        };
        let s = super::Suggestion { id: "save".into(), title: "Save".into(), entry, at: "App.tsx:3".into(), package: None };
        let toml = s.to_toml("src").unwrap();
        assert!(toml.contains("event = \"Click\"\n"), "{toml}");
    }

    /// A queue named by a dotted string keeps its whole name, as the walk and a stage's `name` do:
    /// two queues ending alike are two schedules, each healthy and sending to its own queue (Rule 6.18).
    #[test]
    fn dotted_queue_names_are_two_schedules() {
        let main = "import { Queue } from \"bullmq\";\n\
                    export async function main() {\n\
                    \x20 await new Queue(\"billing.digest\").add(\"tick\", {}, { repeat: { every: 1000 } });\n\
                    \x20 await new Queue(\"marketing.digest\").add(\"tick\", {}, { repeat: { every: 1000 } });\n}\n";
        let files = [("main.ts", main)];
        assert_eq!(
            schedules(&files, ""),
            ["billing-digest schedule | main.ts:billing-digest:schedule", "marketing-digest schedule | main.ts:marketing-digest:schedule"]
        );
        for q in ["billing-digest", "marketing-digest"] {
            assert_eq!(schedule_runs(&files, "", "main.ts#main", &format!("main.ts:{q}:schedule")), (None, vec![Some(q.to_owned())]));
        }
    }
}
