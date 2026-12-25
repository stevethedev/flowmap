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

use crate::catalog::{Catalog, EntryPoint};
use crate::workspace::{FnDef, Workspace};
use crate::{AnalyzeError, Entry, workspace};
use oxc_ast::ast::{
    Argument, ArrayExpression, ArrowFunctionBody, ArrowFunctionExpression, AssignmentExpression, AssignmentOperator, AssignmentPattern,
    AssignmentTarget, AssignmentTargetMaybeDefault, AssignmentTargetProperty, AssignmentTargetPropertyIdentifier, BindingIdentifier,
    BindingPattern, BlockStatement, CallExpression, CatchClause, CatchParameter, ClassBody, ClassElement, ConditionalExpression,
    Declaration, ExportDefaultDeclarationKind, Expression, ForInStatement, ForOfStatement, ForStatement, ForStatementInit,
    ForStatementLeft, FormalParameters, FunctionBody, JSXAttributeItem, JSXAttributeName, JSXAttributeValue, JSXElementName,
    JSXOpeningElement, LogicalExpression, MethodDefinition, ObjectProperty, ObjectPropertyKind, Program, ReturnStatement,
    SimpleAssignmentTarget, Statement, SwitchStatement, TSInterfaceDeclaration, TSType, TSTypeAliasDeclaration, UnaryExpression,
    VariableDeclaration, VariableDeclarationKind, VariableDeclarator,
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

fn find(ws: &Workspace<'_>, programs: &[Program<'_>]) -> Vec<Suggestion> {
    // By site: the innermost function that registers a route is its entry. Beside each, the
    // order the walk collects it in (`Entries::out`).
    let mut found: BTreeMap<(String, u32), (u32, u32, Suggestion)> = BTreeMap::new();
    let points = &ws.catalog.entry_point;
    for (index, (f, program)) in ws.files.iter().zip(programs).enumerate().filter(|(_, (f, _))| !is_test(&f.rel)) {
        // At the top level, and files that are entry points by where they are and what they
        // export: no function holds them, so the first found stays.
        let top = made_fns(f, program);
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
            let Bound { names: locals, types, .. } = bound_in(def, params);
            let shadowed = params_of(params);
            let hidden = locals.iter().cloned().chain(shadowed.iter().cloned()).collect();
            let MadeIn { fns: local_fns, rebound, ready, kept } = made_in(f, &hidden, def);
            let made: BTreeSet<String> = top.union(&local_fns).cloned().collect();
            let called = through_kept(called_in(def), &kept, &given_twice(def));
            let held = held_in(f, &hidden, def);
            let mut entries = Entries {
                ws,
                index,
                file: f,
                inside: Some(name.as_str()),
                made: &made,
                called: &called,
                order_at: None,
                hook_run: None,
                hook_order: None,
                held: &held,
                holder: None,
                locals: &locals,
                local_fns: &local_fns,
                ready: &ready,
                rebound: &rebound,
                types: &types,
                own: shadowed.len(),
                shadowed,
                scoped: Vec::new(),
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

const fn def_span(def: &FnDef<'_>) -> (u32, u32) {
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

/// The names a file makes functions under at its top level, by which a registration's handler
/// is named (Rule 6.15): its indexed functions not under a dotted name (not a method,
/// `Controller.focus`, nor an object's member), and any `const x = () => …`,
/// `const x = useCallback(() => …)` or `function x() {}` outside a function's body, unless an
/// assignment there binds the name to what is no function. An object's key binds no name the
/// handler could be (`{ run: () => … }`).
fn made_fns(f: &workspace::File<'_>, program: &Program<'_>) -> BTreeSet<String> {
    let names = f.fns.keys().filter(|k| !k.contains('.')).cloned().collect();
    let none = BTreeSet::new();
    let mut made = Made::new(names, &f.imports, &none);
    made.visit_program(program);
    made.names.difference(&made.rebound).cloned().collect()
}

/// The functions one registering function's own body makes under a name, not a nested
/// function's (`function helper() { const job = () => … }`), and the names its body assigns
/// what is no function (`job = null`), which are not among them. `hidden` are the names it
/// binds, which hide React's `useCallback` (`is_fn`).
fn made_in(f: &workspace::File<'_>, hidden: &BTreeSet<String>, def: &FnDef<'_>) -> MadeIn {
    let mut made = Made::new(BTreeSet::new(), &f.imports, hidden);
    walk_own_body(&mut made, def);
    MadeIn { fns: made.names.difference(&made.rebound).cloned().collect(), rebound: made.rebound, ready: made.ready, kept: made.kept }
}

/// What one registering function's own body makes (`made_in`).
struct MadeIn {
    /// The names it makes functions under.
    fns: BTreeSet<String>,
    /// The names it assigns what is no function.
    rebound: BTreeSet<String>,
    /// Where a declarator or an assignment first gives a name its function (`Made::ready`).
    ready: BTreeMap<String, u32>,
    /// The names bound to React's `useCallback` of a named function, with that name (`Made::kept`).
    kept: BTreeMap<String, String>,
}

/// Whether an argument before argument `i` of a call assigns `name` what is no function (`(cb = null, 'x'), cb`), read
/// as `Made` reads a body, not inside a nested function: the walk then reads no function there either, as discovery does.
pub(crate) fn rebound_before(imports: &HashMap<String, workspace::Import>, args: &[Argument<'_>], i: usize, name: &str) -> bool {
    let none = BTreeSet::new();
    let mut made = Made::new(BTreeSet::new(), imports, &none);
    for e in args.iter().take(i).filter_map(Argument::as_expression) {
        made.visit_expression(e);
    }
    made.rebound.contains(name)
}

/// The dotted paths of the functions object literals hold that one registering function's own body
/// binds to a name (`const handlers = { save: () => … }` holds `handlers.save`), not a nested function's.
/// None under a name the body also binds to other data, in any block (`{ const handlers = props.actions }`).
fn held_in(f: &workspace::File<'_>, hidden: &BTreeSet<String>, def: &FnDef<'_>) -> BTreeSet<String> {
    let mut held = HeldPaths { paths: BTreeSet::new(), rebound: BTreeSet::new(), holder: None, imports: &f.imports, hidden };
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
}

impl<'a> Visit<'a> for HeldPaths<'_> {
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        let name = if let (BindingPattern::BindingIdentifier(id), Some(Expression::ObjectExpression(_))) =
            (&it.id, it.init.as_ref().map(Expression::get_inner_expression))
        {
            Some(id.name.to_string())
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
        walk::walk_variable_declarator(self, it);
    }

    fn visit_statement(&mut self, it: &Statement<'a>) {
        match it {
            Statement::FunctionDeclaration(func) => {
                if self.blocks == 0 {
                    self.names.extend(func.id.as_ref().map(|id| id.name.to_string()));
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
fn param_types(params: &FormalParameters<'_>) -> BTreeMap<String, String> {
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
/// it is made a function there (`is_fn`).
type Scoped = (String, Option<String>, bool);

/// The names a block's own declarations bind (`let`, `const`, classes, functions). A `let` with no value is made a
/// function by a plain `=` of one in a later statement directly in the block (`let job; job = async () => …`); unlike
/// `Made` at a function's level, an assignment nested deeper in the block is not read for it.
fn lexical(is_fn: &dyn Fn(&Expression<'_>) -> bool, stmts: &[Statement<'_>]) -> Vec<Scoped> {
    stmts
        .iter()
        .enumerate()
        .flat_map(|(i, st)| match st {
            Statement::VariableDeclaration(d) => {
                block_declared(is_fn, d, &|name| assigns_fn(is_fn, stmts.get(i + 1..).unwrap_or_default(), name))
            }
            Statement::ClassDeclaration(c) => c.id.iter().map(|id| (id.name.to_string(), None, false)).collect(),
            Statement::FunctionDeclaration(f) => f.id.iter().map(|id| (id.name.to_string(), None, true)).collect(),
            _ => Vec::new(),
        })
        .collect()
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

/// What a `let` or `const` binds, for the block it is in; nothing for a `var`, the function's. A binding with no value
/// is a function when `assigned` says a later statement assigns it one.
fn block_declared(is_fn: &dyn Fn(&Expression<'_>) -> bool, d: &VariableDeclaration<'_>, assigned: &dyn Fn(&str) -> bool) -> Vec<Scoped> {
    if d.kind == VariableDeclarationKind::Var {
        return Vec::new();
    }
    d.declarations
        .iter()
        .flat_map(|v| {
            let (t, made) = match &v.id {
                BindingPattern::BindingIdentifier(id) => {
                    let made = v.init.as_ref().map_or_else(|| assigned(&id.name), is_fn);
                    (workspace::type_name(v.type_annotation.as_deref()), made)
                }
                _ => (None, false),
            };
            v.id.get_binding_identifiers().into_iter().map(move |id| (id.name.to_string(), t.clone(), made))
        })
        .collect()
}

/// The names a function's parameters bind: `(a, { b }, ...c)` binds a, b and c.
fn params_of(params: &FormalParameters<'_>) -> Vec<String> {
    let rest = params.rest.iter().map(|r| &r.rest.argument);
    params.items.iter().map(|p| &p.pattern).chain(rest).flat_map(|p| p.get_binding_identifiers()).map(|id| id.name.to_string()).collect()
}

/// Names functions are made under, outside any function's body the visit enters.
struct Made<'f> {
    names: BTreeSet<String>,
    /// The names an assignment binds to what is no function (`save = props.onSave`, `job = null`), as `HeldPaths`
    /// reads assignments: the walk reads such a name as that value, so it is no handler.
    rebound: BTreeSet<String>,
    /// The file's imports, which say a `useCallback` is React's (`is_fn`).
    imports: &'f HashMap<String, workspace::Import>,
    /// Names bound where the visit is, which hide an imported `useCallback`.
    hidden: &'f BTreeSet<String>,
    /// Where a declarator or an assignment first gives each name its function, at its end: before it the walk
    /// reads the name as what it held (`let job; registerJob("x", job); job = …` hands nothing). A declared function
    /// is hoisted, so it has none.
    ready: BTreeMap<String, u32>,
    /// The names bound to React's `useCallback` of a function made under a name (`const stable = useCallback(install, [])`),
    /// each with that name: the walk's hook returns it, so calling or handing `stable` calls or hands `install`.
    kept: BTreeMap<String, String>,
}

impl<'f> Made<'f> {
    const fn new(names: BTreeSet<String>, imports: &'f HashMap<String, workspace::Import>, hidden: &'f BTreeSet<String>) -> Self {
        Self { names, rebound: BTreeSet::new(), imports, hidden, ready: BTreeMap::new(), kept: BTreeMap::new() }
    }

    /// The name `e` keeps when it is React's `useCallback` of a function made under one (`useCallback(install, [])`).
    fn kept_name(&self, e: &Expression<'_>) -> Option<String> {
        let hidden = |n: &str| self.hidden.contains(n);
        let Expression::CallExpression(c) = e.get_inner_expression() else { return None };
        workspace::react_hook(self.imports, &hidden, &c.callee).filter(|h| h == "useCallback")?;
        match c.arguments.first().and_then(|a| a.as_expression()).map(Expression::get_inner_expression) {
            Some(Expression::Identifier(id)) if self.names.contains(id.name.as_str()) && !self.rebound.contains(id.name.as_str()) => {
                Some(id.name.to_string())
            }
            _ => None,
        }
    }
}

/// A function, or React's `useCallback` of one (`useCallback(f)`, `React.useCallback(f)`), as
/// the walk reads the hook (`hook_name`); another `useCallback` is any call, and so is an imported
/// one a local `hidden` names hides (`const useCallback = …` inside a function). A type-only wrapper (`as`,
/// `satisfies`, `!`) is what it wraps, as the walk reads it.
fn is_fn(imports: &HashMap<String, workspace::Import>, hidden: &dyn Fn(&str) -> bool, e: &Expression<'_>) -> bool {
    match e.get_inner_expression() {
        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => true,
        Expression::CallExpression(c) => {
            let hook = workspace::react_hook(imports, hidden, &c.callee).is_some_and(|h| h == "useCallback");
            hook && c.arguments.first().and_then(|a| a.as_expression()).is_some_and(|f| is_fn(imports, hidden, f))
        }
        _ => false,
    }
}

impl Made<'_> {
    /// A function, or React's `useCallback` kept of one: made inline, or a function made earlier under the name it is
    /// handed (`useCallback(save, [])`), as the walk returns the hook's first argument. A parameter or prop is no such name.
    fn makes_fn(&self, e: &Expression<'_>) -> bool {
        is_fn(self.imports, &|n| self.hidden.contains(n), e) || self.kept_name(e).is_some()
    }
}

impl<'a> Visit<'a> for Made<'_> {
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&it.id, &it.init)
            && self.makes_fn(init)
        {
            if let Some(k) = self.kept_name(init) {
                self.kept.insert(id.name.to_string(), k);
            }
            self.names.insert(id.name.to_string());
            self.ready.entry(id.name.to_string()).or_insert(it.span.end);
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_statement(&mut self, it: &Statement<'a>) {
        if let Statement::FunctionDeclaration(func) = it
            && let Some(id) = &func.id
        {
            self.names.insert(id.name.to_string());
        }
        walk::walk_statement(self, it);
    }

    // An assignment of a function keeps the name one (`save = useCallback(…)`), and a plain `=` makes it one
    // (`let job; job = () => …`); any other binds it to data.
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if self.makes_fn(&it.right) {
            if it.operator == AssignmentOperator::Assign
                && let AssignmentTarget::AssignmentTargetIdentifier(id) = &it.left
            {
                if let Some(k) = self.kept_name(&it.right) {
                    self.kept.insert(id.name.to_string(), k);
                }
                self.names.insert(id.name.to_string());
                self.ready.entry(id.name.to_string()).or_insert(it.span.end);
            }
            self.visit_expression(&it.right);
        } else {
            walk::walk_assignment_expression(self, it);
        }
    }

    fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
        rebind(&mut self.rebound, it);
        walk::walk_simple_assignment_target(self, it);
    }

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

/// Where something starts and ends in its file's text.
type Span = (u32, u32);

/// Registrations at the top level (Rule 6.15): only a named handler, its own entry, wherever the
/// call is (`export const task = cron.schedule(…, poll)`). Function bodies are each function's own.
/// Also the spans of the inline handlers they defer. `made` are the names the file makes functions under (`made_fns`).
fn top_level(
    ws: &Workspace<'_>,
    index: usize,
    f: &workspace::File<'_>,
    program: &Program<'_>,
    made: &BTreeSet<String>,
) -> (Vec<(u32, u32, Suggestion)>, Vec<Span>) {
    let none = BTreeSet::new();
    let no_types = BTreeMap::new();
    let no_calls = BTreeMap::new();
    let mut top = Entries {
        ws,
        index,
        file: f,
        inside: None,
        made,
        called: &no_calls,
        order_at: None,
        hook_run: None,
        hook_order: None,
        held: &none,
        holder: None,
        locals: &none,
        local_fns: &none,
        ready: &BTreeMap::new(),
        rebound: &none,
        types: &no_types,
        own: 0,
        shadowed: Vec::new(),
        scoped: Vec::new(),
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
    /// The names the registering function can name a handler by: the file's (`made_fns`) and its own (`made_in`).
    made: &'f BTreeSet<String>,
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
    /// The names the registering function's body binds (`bound_in`), which hide the file's own.
    locals: &'f BTreeSet<String>,
    /// The functions its body makes under a name (`made_in`).
    local_fns: &'f BTreeSet<String>,
    /// Where a declarator or an assignment of the registering function first gives a name its function (`Made::ready`).
    ready: &'f BTreeMap<String, u32>,
    /// The names its body assigns what is no function (`made_in`): a block's function under one is none either.
    rebound: &'f BTreeSet<String>,
    /// The written types of the registering function's parameters and locals (`jobs: Jobs`).
    types: &'f BTreeMap<String, String>,
    /// How many of `shadowed` are the registering function's own parameters.
    own: usize,
    /// The names the blocks around the call bind, with their written types and whether each is
    /// made a function: like `locals`, in that block only (`{ const cron = … }`). Each keeps how many
    /// of `shadowed` there were where its block began: a parameter of the same name past those is
    /// deeper, and hides it.
    scoped: Vec<(String, Option<String>, bool, usize)>,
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
            let root = path.split_once('.').map_or(path.as_str(), |(root, _)| root);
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
/// (`Called::defined`, `Called::declared`): `called_in` follows none of them.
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
            let module = Some(ws.type_module(file, &t)).filter(|m| !m.is_empty());
            (module, std::iter::once(t).chain(rest.into_iter().skip(skip)).collect())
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

    /// Whether the registering function binds `name` where the visit is: in its body, or in a
    /// block around it.
    fn local(&self, name: &str) -> bool {
        self.locals.contains(name) || self.scoped.iter().any(|(n, ..)| n == name)
    }

    /// Whether `e` makes a function (`is_fn`), React's `useCallback` hidden where the visit binds the name.
    fn makes_fn(&self, e: &Expression<'_>) -> bool {
        is_fn(&self.file.imports, &|n| self.shadowed.iter().any(|s| s == n) || self.local(n), e)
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

    /// Whether a name the registering function gives its function by a declarator or an assignment has it by `at`
    /// (`Made::ready`); a declared function is hoisted, and other names are not the body's to say.
    fn ready_at(&self, name: &str, at: u32) -> bool {
        self.ready.get(name).is_none_or(|r| *r <= at)
    }

    /// For a name the registering function binds where the visit is, whether it makes it a
    /// function: the nearest block's binding decides (`{ const job = null }`), else its body's.
    fn local_fn(&self, name: &str) -> Option<bool> {
        if let Some((.., made, _)) = self.scoped.iter().rev().find(|(n, ..)| n == name) {
            return Some(*made && !self.rebound.contains(name));
        }
        self.locals.contains(name).then(|| self.local_fns.contains(name))
    }

    /// Whether `root` is read from a parameter where the visit is: one past the nearest block's binding of it
    /// (a nested function's inside that block), else any (`function App(save) { { const save = … } }` is the block's).
    fn read_from_param(&self, root: &str) -> bool {
        let depth = self.scoped.iter().rev().find(|(n, ..)| n == root).map_or(0, |(.., depth)| *depth);
        self.shadowed.get(depth..).unwrap_or_default().iter().any(|s| s == root)
    }

    /// Reads `read` with `names` bound, as a block's own names are while its statements are read.
    fn hiding<T>(&mut self, names: Vec<Scoped>, read: impl FnOnce(&Self) -> T) -> T {
        let was = self.scoped.len();
        let depth = self.shadowed.len();
        self.scoped.extend(names.into_iter().map(|(n, t, f)| (n, t, f, depth)));
        let out = read(self);
        self.scoped.truncate(was);
        out
    }

    /// Visits what a block binds `names` in.
    fn scope(&mut self, names: Vec<Scoped>, visit: impl FnOnce(&mut Self)) {
        let was = self.scoped.len();
        let depth = self.shadowed.len();
        self.scoped.extend(names.into_iter().map(|(n, t, f)| (n, t, f, depth)));
        visit(self);
        self.scoped.truncate(was);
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
        // A block's or a nested function's name of the root hides the registering function's type for it.
        let type_of = |root: &str| -> Option<String> {
            if let Some((_, t, _, depth)) = self.scoped.iter().rev().find(|(n, ..)| n == root)
                && !self.shadowed.get(*depth..).unwrap_or_default().iter().any(|s| s == root)
            {
                return t.clone();
            }
            let nested = self.shadowed.get(self.own..).unwrap_or_default();
            if nested.iter().any(|s| s == root) { None } else { self.types.get(root).cloned() }
        };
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
            (self.file.fns.contains_key(name) && self.made.contains(name)).then(|| format!("{}#{name}", self.file.rel))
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
                && self.local_fn(id.name.as_str()).unwrap_or_else(|| self.made.contains(id.name.as_str())));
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
                self.local_fn(n).unwrap_or_else(|| !shadowed(n) && ((self.made.contains(n) && !self.file.stores.contains(n)) || elsewhere))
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
            // function, which the walk does not run.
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
            let named = match e {
                Expression::Identifier(id) => Some(id.name.to_string()),
                Expression::StaticMemberExpression(m) => Some(m.property.name.to_string()),
                Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => None,
                _ => continue,
            };
            let (site, what) = match named {
                Some(name) if !wrapped => (format!("{rel}:{name}"), name),
                named => {
                    let at = line(self.file.text, attr.span.start);
                    // A component handed one for the prop earlier on the line: the line site runs that one.
                    if self.covered.contains(&(at, prop.to_owned())) {
                        continue;
                    }
                    (format!("{rel}:{at}"), named.unwrap_or_else(|| tag.name.to_string()))
                }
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
        // Its names hide imports while its own functions are told apart (`const useCallback = …` in it).
        let names = self.hiding(lexical(&|_| false, &it.body), |e| lexical(&|x| e.makes_fn(x), &it.body));
        self.scope(names, |e| walk::walk_block_statement(e, it));
    }

    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        let names = match &it.init {
            Some(ForStatementInit::VariableDeclaration(d)) => block_declared(&|e| self.makes_fn(e), d, &|_| false),
            _ => Vec::new(),
        };
        self.scope(names, |e| walk::walk_for_statement(e, it));
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        let names = match &it.left {
            ForStatementLeft::VariableDeclaration(d) => block_declared(&|e| self.makes_fn(e), d, &|_| false),
            _ => Vec::new(),
        };
        self.scope(names, |e| walk::walk_for_in_statement(e, it));
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        let names = match &it.left {
            ForStatementLeft::VariableDeclaration(d) => block_declared(&|e| self.makes_fn(e), d, &|_| false),
            _ => Vec::new(),
        };
        self.scope(names, |e| walk::walk_for_of_statement(e, it));
    }

    fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
        let names =
            it.param.iter().flat_map(|p| p.pattern.get_binding_identifiers()).map(|id| (id.name.to_string(), None, false)).collect();
        self.scope(names, |e| walk::walk_catch_clause(e, it));
    }

    fn visit_switch_statement(&mut self, it: &SwitchStatement<'a>) {
        let names = it.cases.iter().flat_map(|c| lexical(&|e| self.makes_fn(e), &c.consequent)).collect();
        self.scope(names, |e| walk::walk_switch_statement(e, it));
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
}
