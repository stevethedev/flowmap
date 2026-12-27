//! Upkeep (design: Teaching Flowmap): whether each use case still finds its code.
//!
//! A lookup in the indexed folder, not a walk, and where a broken one may have gone, only from
//! names the code gives: the same function in another file, the one method left of its class,
//! the same key in another file, or the functions made in its entry.

use crate::catalog::Catalog;
use crate::flow::call_key_in;
use crate::suggest::{MadeFns, Opens, def_span};
use crate::workspace::{File, FnDef, Workspace};
use crate::{AnalyzeError, Entry, workspace};
use oxc_ast::ast::{
    ArrayExpressionElement, ArrowFunctionBody, ArrowFunctionExpression, AssignmentExpression, BindingPattern, BlockStatement,
    CallExpression, CatchClause, Expression, ForInStatement, ForOfStatement, ForStatement, FormalParameters, FunctionBody, JSXAttribute,
    JSXAttributeName, JSXAttributeValue, JSXElementName, JSXOpeningElement, ObjectProperty, ObjectPropertyKind, Statement, SwitchStatement,
    TSTypeAnnotation, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub use flowmap_model::health::{Candidate, Health};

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
    let made: Vec<MadeFns> = programs.iter().enumerate().map(|(i, p)| crate::suggest::made_fns(&ws, i, p)).collect();
    // The names any file makes a function under, object keys too: `handlers.done` is a function some file made.
    let all: BTreeSet<&str> = made.iter().flat_map(|m| m.names.iter().chain(&m.keys)).map(String::as_str).collect();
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
    /// Lines where functions are made in different indexed functions: the line's key is the
    /// first one's, which the walk running another never meets, so no key names them.
    crowded: BTreeSet<usize>,
    /// By key: the indexed functions a call with that key is made in.
    keys: BTreeMap<String, BTreeSet<String>>,
    /// By key: how many calls with it are handed a function, and whether one of them is in a
    /// function made inside an indexed one (`function later() {…}`), which runs when it is called.
    calls: BTreeMap<String, (usize, bool)>,
    /// Names and members a JSX attribute is given (`onClick={exportDrawing}`), each with the
    /// indexed function the attribute is in (empty at the top level) and its event (`Click`).
    jsx: BTreeSet<(String, String, String)>,
    /// The JSX attributes given a name or member read from a parameter (`onClick={onSave}`, `actions.remove`), as
    /// `jsx` holds them: a rendered component's props may hold a function its renderer hands it.
    jsx_props: BTreeSet<(String, String, String)>,
    /// By line: the JSX attributes there handed a function, each with the indexed function it is
    /// in, its event, and the name it is given by (none for one made inline). The walk finds a
    /// line site with an event by its attribute's line (`flow::site_match`).
    jsx_lines: BTreeSet<(usize, String, String, Option<String>)>,
    /// The line, function and event of each entry-prop attribute whose value is a call that is no React hook of a function
    /// (`onClick={makeHandler()}`), a choice or a sequence: it may give one, which a lookup cannot know, so a line site there
    /// is unsettled.
    jsx_calls: BTreeSet<(usize, String, String)>,
    /// The components each indexed function renders by a name (`<Child />`): the walk collects a
    /// site's handlers in each (`flow::eval_jsx`).
    renders: BTreeSet<(String, String)>,
    /// The names each indexed function calls, or dotted paths from one (`renderButton()`, `views.renderButton()`), or
    /// hands a call by a bare name (`items.map(renderRow)`):
    /// the walk enters the workspace functions they resolve to, and collects a site's handlers there too.
    /// One resolving to none (`fetch()`) is not entered, so it hides nothing, unlike a component.
    calls_named: BTreeSet<(String, String)>,
    /// The names the file's entry-prop attributes hand a function by (`onClick={save}`, `handlers.save`), however
    /// bound, as the walk reads them (`flow::JsxHandlers`): a key of one of them is no one function's.
    jsx_names: BTreeSet<String>,
    /// The indexed functions that render a component the lookup cannot name (`<ui.Child />`, a
    /// local or a parameter of that name), or call through a local it cannot follow (`helpers.renderButton()` of
    /// `const helpers = { renderButton }`): one of them may render any.
    renders_unnamed: BTreeSet<String>,
    /// Whether the file has a repeatable add whose queue the lookup cannot name (`suggest::Schedules::read`):
    /// a missing `<queue>:schedule` key is then unsettled, not broken.
    unnamed_schedules: bool,
}

/// The names a file's calls may hand a function by, for a lookup without a walk.
struct Names<'n, 'a> {
    ws: &'n Workspace<'a>,
    file: usize,
    /// The names the file makes functions under (`suggest::made_fns`).
    made: &'n MadeFns,
    /// The names any file makes functions under, and its objects' keys that hold one.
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
    /// one made there (in an object or an array too, `route({ url, handler })`), a name the file makes or a
    /// workspace function it imports, a local a call returned (`const h = make()`), a method of
    /// the file's own (`this.handle`, `.bind` too), or a member some file makes a function under,
    /// at any depth (`routes.jobs.handler`).
    fn hands_fn(&self, e: &Expression<'_>) -> bool {
        // A type-only wrapper (`as`, `satisfies`, `!`) hands what it wraps, as the walk reads it.
        match e.get_inner_expression() {
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => true,
            Expression::Identifier(id) => {
                let n = id.name.as_str();
                self.made.named(n)
                    || self.results.contains(n)
                    || self.ws.resolve(self.file, n).is_some_and(|(f, name)| self.ws.files.at(f).fns.contains_key(&name))
            }
            Expression::StaticMemberExpression(m) => {
                let name = m.property.name.as_str();
                match m.object.without_parentheses() {
                    Expression::ThisExpression(_) => self.made.member(name),
                    Expression::Identifier(_) | Expression::StaticMemberExpression(_) => self.all.contains(name),
                    _ => false,
                }
            }
            // `this.handle.bind(this)`: the function bound.
            Expression::CallExpression(c) => match c.callee.without_parentheses() {
                Expression::StaticMemberExpression(m) if m.property.name == "bind" => self.hands_fn(&m.object),
                _ => false,
            },
            // Spread into a literal too (`{ ...{ handler } }`, `[...[h]]`), which the walk flattens.
            Expression::ObjectExpression(o) => o.properties.iter().any(|p| match p {
                ObjectPropertyKind::ObjectProperty(p) => self.hands_fn(&p.value),
                ObjectPropertyKind::SpreadProperty(s) => self.hands_fn(&s.argument),
            }),
            Expression::ArrayExpression(a) => a.elements.iter().any(|e| match e {
                ArrayExpressionElement::SpreadElement(s) => self.hands_fn(&s.argument),
                e => e.as_expression().is_some_and(|e| self.hands_fn(e)),
            }),
            // A choice may hand either branch (the walk prunes a test it can decide), a sequence its last value.
            Expression::ConditionalExpression(c) => self.hands_fn(&c.consequent) || self.hands_fn(&c.alternate),
            Expression::SequenceExpression(s) => s.expressions.last().is_some_and(|e| self.hands_fn(e)),
            _ => false,
        }
    }
}

impl Places {
    /// Whether key `k` finds the function made at `line`: its calls are made in one function, and
    /// of the functions made for a call with that key this is the first, since the walk finds a
    /// key site at the first and a later one keeps its line (Rule 6.16), and no other function makes one on the line.
    fn key_names(&self, line: usize, k: &str) -> bool {
        !self.crowded.contains(&line)
            && self.keys.get(k).is_some_and(|ins| ins.len() == 1)
            && !self.unordered(k)
            && !self.jsx_names.contains(k)
            && self.made.iter().find(|(_, (_, key))| key.as_deref() == Some(k)).is_some_and(|(first, _)| *first == line)
    }

    /// Whether the walk may meet key `k`'s calls in another order than the text's: one of several
    /// is in a function made inside its own, run only where that one is called. The key then
    /// names no handler a lookup can tell.
    fn unordered(&self, k: &str) -> bool {
        matches!(self.calls.get(k), Some((n, true)) if *n > 1)
    }

    /// Whether a JSX attribute in function `inside` is given a function named `name`, for
    /// `event` when there is one: the walk runs a site with an event only for its own prop.
    fn jsx_in(&self, inside: &str, name: &str, event: Option<&str>) -> bool {
        self.jsx.iter().any(|(i, n, ev)| i == inside && n == name && event.is_none_or(|e| e == ev))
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
        let mut v = Visitor {
            text: f.text,
            spans,
            names,
            shadowed: Vec::new(),
            params: Vec::new(),
            scopes: Vec::new(),
            nested: 0,
            other_args: Vec::new(),
            members: BTreeSet::new(),
            made_around: Vec::new(),
            made_unindexed: BTreeSet::new(),
            aliases: BTreeMap::new(),
            opaque: BTreeSet::new(),
            out: Self::default(),
        };
        v.visit_program(program);
        // A DOM event is named by a function its component makes, or the file's top level does,
        // not by a prop it was handed nor by what another component makes (`suggest::made_near`).
        let top = crate::suggest::made_at_top(names.ws, names.file, program);
        // The last name of a member path may be an object's key (`handlers.remove`); a bare name may not.
        let unindexed = std::mem::take(&mut v.made_unindexed);
        let mut near: BTreeMap<String, MadeFns> = BTreeMap::new();
        let mut made_near = |inside: &String, n: &String, member: bool| {
            if !member && unindexed.contains(&(inside.clone(), n.clone())) {
                return true;
            }
            let m = near.entry(inside.clone()).or_insert_with(|| {
                f.fns.get(inside.as_str()).map_or_else(|| top.clone(), |def| crate::suggest::made_near(names.ws, names.file, def, &top))
            });
            // A name bound from a workspace call whose returns do not say is not reported broken, nor is such a key.
            if member { m.member(n) || m.maybe_member(n) } else { m.named(n) || m.maybe(n) }
        };
        let members = std::mem::take(&mut v.members);
        v.out.jsx.retain(|(inside, n, ev)| {
            let member = members.iter().any(|(_, i, e, m)| i == inside && e == ev && m == n);
            made_near(inside, n, member)
        });
        v.out.jsx_lines.retain(|(line, inside, ev, n)| {
            n.as_ref().is_none_or(|n| made_near(inside, n, members.contains(&(*line, inside.clone(), ev.clone(), n.clone()))))
        });
        // A repeatable job is found by `<queue>:schedule` in the function that adds it.
        let (scheduled, unnamed) = crate::suggest::Schedules::read(names.ws, names.file, program);
        for (start, queue) in scheduled {
            let inside = v.inside(start).unwrap_or_default();
            v.out.keys.entry(format!("{queue}:schedule")).or_default().insert(inside);
        }
        v.out.unnamed_schedules = !unnamed.is_empty();
        v.out
    }
}

struct Visitor<'t, 'n, 'a> {
    text: &'t str,
    spans: Vec<(u32, u32, &'t str)>,
    names: &'t Names<'n, 'a>,
    /// Parameter names of the functions around, which hide a function of that name, each with
    /// its written type (`jobs: Jobs`), which names a call on it as discovery names it.
    shadowed: Vec<(String, Option<String>)>,
    /// The parameters last read, for the function body that follows them.
    params: Vec<(String, Option<String>)>,
    /// What each indexed function around binds where the visit is, innermost last, as discovery
    /// reads it: a name it binds to data is that data to the walk, whatever the file makes. Each
    /// keeps how many of `shadowed` were around where it began: those past it are nested in it.
    scopes: Vec<(crate::suggest::Scopes, usize)>,
    /// How many functions made by name, and not indexed, are around: `function later() {…}` in `main`.
    nested: usize,
    /// The call entry points around, each with its handler's argument: the walk runs none of the
    /// functions made in its other arguments, however deep, unless a registration nearer holds
    /// them as its handler (Rule 6.15, `in_other_arg`).
    other_args: Vec<(Span, Span)>,
    /// The JSX attributes handed a member path (`handlers.remove`), as `Places::jsx_lines` holds
    /// them: its last name may be an object's key (`suggest::MadeFns::member`).
    members: BTreeSet<(usize, String, String, String)>,
    /// The functions the unindexed functions around make under a name (`suggest::bound_by`).
    made_around: Vec<String>,
    /// The handlers named by one of `made_around`, each with the indexed function holding it: the
    /// walk runs an IIFE's `const save = () => …` as its component's (Rule 1.12).
    made_unindexed: BTreeSet<(String, String)>,
    /// The locals each indexed function binds to a name the file resolves (`const render = renderButton`), by function and
    /// local: the walk calls what the local holds (`render()`).
    aliases: BTreeMap<(String, String), String>,
    /// The locals each indexed function binds to an object it makes or a module it imports (`const views = await
    /// import("./views")`), by function (`""` for the file's top level) and local: a call through one may reach what the
    /// lookup cannot name.
    opaque: BTreeSet<(String, String)>,
    out: Places,
}

impl Visitor<'_, '_, '_> {
    /// The argument a call entry point's handler is, when one it lists hands a function.
    fn entry_point_handler(&self, it: &CallExpression<'_>) -> Option<usize> {
        let ws = self.names.ws;
        let file = ws.files.at(self.names.file);
        let class = self.inside(it.span.start);
        let class = class.as_deref().and_then(|f| f.rsplit_once('.')).map(|(c, _)| c);
        // Outside an indexed function no body binds anything: only the parameters around type a root.
        let outside = crate::suggest::Scopes::default();
        let (scope, own) = self.scopes.last().map_or((&outside, 0), |(s, own)| (s, *own));
        let is_local = |root: &str| self.shadowed.iter().any(|(s, _)| s == root) || scope.local(root);
        // As the walk types it, by the rule discovery shares (`Scopes::type_of`): a block's or the
        // body's written type, or the nearest parameter's; one with no written type hides an outer
        // one's. Discovery reads no nested function's parameter types (`Entries::call`); the walk does.
        let params: Vec<(&str, Option<&str>)> = self.shadowed.iter().map(|(n, t)| (n.as_str(), t.as_deref())).collect();
        let type_of = |root: &str| scope.type_of(root, &params, own);
        let (crate::catalog::EntryPoint::Call { handler, .. }, _) =
            crate::suggest::entry_point_of(ws, file, class, is_local, type_of, &it.callee)?
        else {
            return None;
        };
        // A name an earlier argument assigns what is no function is none there (`(cb = null, 'x'), cb`), as the walk reads it.
        let rebound = |i: usize, e: &Expression<'_>| {
            matches!(e.without_parentheses(), Expression::Identifier(id)
                if crate::suggest::rebound_before(ws, self.names.file, &it.arguments, i, &id.name))
        };
        handler
            .indexes()
            .iter()
            .copied()
            .find(|&i| crate::suggest::handler_arg(&it.arguments, i).is_some_and(|e| self.names.hands_fn(e) && !rebound(i, e)))
    }

    fn inside(&self, at: u32) -> Option<String> {
        self.spans.iter().find(|(a, b, _)| *a <= at && at < *b).map(|(_, _, n)| (*n).to_owned())
    }

    /// Reads with one more nested function around when `start`, a function made by name, is not
    /// an indexed one.
    fn nest(&mut self, start: Option<u32>, read: impl FnOnce(&mut Self)) {
        let nested = start.is_some_and(|at| !self.spans.iter().any(|(a, _, _)| *a == at));
        self.nested += usize::from(nested);
        read(self);
        self.nested -= usize::from(nested);
    }

    /// Whether `e` makes a function where the visit is (`Scopes::makes_fn`): outside an indexed
    /// function no body binds anything, so only the parameters around hide React's `useCallback`.
    fn makes_fn(&self, e: &Expression<'_>) -> bool {
        let outside = crate::suggest::Scopes::default();
        let scope = self.scopes.last().map_or(&outside, |(s, _)| s);
        scope.makes_fn(&self.names.ws.files.at(self.names.file).imports, &|n| self.read_from_param(n), e)
    }

    /// Where the function `e` makes starts, when it makes one: a literal, or React's `useCallback` keeping one.
    fn bound_fn(&self, e: &Expression<'_>) -> Option<u32> {
        Some(e.without_parentheses()).filter(|e| is_fn(e) || self.makes_fn(e)).map(|e| e.span().start)
    }

    /// Whether `name` is read from a parameter of a function around: one a block's binding nearer it does not hide,
    /// as discovery reads it (`suggest::Scopes::params_hidden`).
    fn read_from_param(&self, name: &str) -> bool {
        let hidden = self.scopes.last().map_or(0, |(s, _)| s.params_hidden(name));
        self.shadowed.get(hidden..).unwrap_or_default().iter().any(|(s, _)| s == name)
    }

    /// Whether a member chain's root is a parameter of a function around: `actions` of `actions.remove`,
    /// through calls too (`actions.get().remove`), as discovery reads it (`suggest::callee_path`).
    fn root_shadowed(&self, e: &Expression<'_>) -> bool {
        match e.without_parentheses() {
            Expression::Identifier(id) => self.read_from_param(id.name.as_str()),
            Expression::StaticMemberExpression(m) => self.root_shadowed(&m.object),
            Expression::CallExpression(c) => self.root_shadowed(&c.callee),
            _ => false,
        }
    }

    /// Whether `at` is inside an argument of a call entry point other than its handler. The
    /// nearest registration that holds it decides, as the walk reads it (`flow::Run::outside_other_args`):
    /// one made in an argument that runs first (`registerAfter("x", () => { registerJob("y", …) }, …)`)
    /// is held to its own handler.
    fn in_other_arg(&self, at: u32) -> bool {
        for (call, handler) in self.other_args.iter().rev() {
            if handler.start <= at && at < handler.end {
                return false;
            }
            if call.start <= at && at < call.end {
                return true;
            }
        }
        false
    }

    /// The indexed function that is `arrow` or has `body`.
    fn def_of(&self, arrow: Option<Span>, body: Option<Span>) -> Option<&FnDef<'_>> {
        self.names.ws.files.at(self.names.file).fns.values().find(|d| match d {
            FnDef::Arrow(a) => Some(a.span) == arrow,
            FnDef::Func(f) => f.body.as_ref().map(|b| b.span) == body && body.is_some(),
        })
    }

    /// Reads an indexed function with what it binds: the one that is `arrow` or has `body`.
    fn indexed(&mut self, arrow: Option<Span>, body: Option<Span>, read: impl FnOnce(&mut Self)) {
        let ws = self.names.ws;
        let Some(def) = self.def_of(arrow, body) else {
            read(self);
            return;
        };
        self.scopes.push((crate::suggest::Scopes::of(ws, self.names.file, def), self.shadowed.len()));
        read(self);
        self.scopes.pop();
    }

    /// Reads what a block binds in.
    fn block(&mut self, block: &Opens<'_, '_>, read: impl FnOnce(&mut Self)) {
        let imports = &self.names.ws.files.at(self.names.file).imports;
        let depth = self.shadowed.len();
        // A parameter or local named `useCallback` hides React's, as discovery reads it (`Scopes::makes_fn`).
        let param = |n: &str| self.shadowed.iter().any(|(s, _)| s == n);
        let (ws, file) = (self.names.ws, self.names.file);
        // A name bound from a workspace call is read from what the callee returns, as discovery reads it.
        let names = self.scopes.last().map(|(s, _)| {
            let hidden = |n: &str| param(n) || s.local(n);
            let made = |e: &Expression<'_>| s.makes_fn(imports, &param, e) || s.names_fn(ws, file, &|n| self.read_from_param(n), e);
            block.names(&made, &|v| crate::suggest::bound_from_call(ws, file, &hidden, v))
        });
        let was = names.and_then(|names| self.scopes.last_mut().map(|(s, _)| s.enter(names, depth)));
        read(self);
        if let (Some(was), Some((s, _))) = (was, self.scopes.last_mut()) {
            s.leave(was);
        }
    }

    fn line(&self, at: u32) -> usize {
        self.text.get(..at as usize).map_or(1, |t| t.matches('\n').count() + 1)
    }

    /// A function made at `at`, when no call it is handed to has said so first. It is made in
    /// the function around it, not in itself: `export const main = () => {…}` starts `main`'s span.
    fn made(&mut self, at: u32, key: Option<String>) {
        if self.in_other_arg(at) {
            return;
        }
        let inside = self.spans.iter().find(|(a, b, _)| *a < at && at < *b).map(|(_, _, n)| (*n).to_owned());
        let line = self.line(at);
        match self.out.made.get(&line) {
            Some((first, _)) if *first != inside => {
                self.out.crowded.insert(line);
            }
            Some(_) => {}
            None => {
                self.out.made.insert(line, (inside, key));
            }
        }
    }
}

const fn is_fn(e: &Expression<'_>) -> bool {
    matches!(e, Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_))
}

/// Where the functions in an object or array literal start, at any depth but not inside one of
/// them: `{ checks: { before }, handler }` holds two.
fn literal_fns(e: &Expression<'_>, out: &mut Vec<u32>) {
    match e.get_inner_expression() {
        e if is_fn(e) => out.push(e.span().start),
        Expression::ObjectExpression(o) => {
            for p in &o.properties {
                match p {
                    ObjectPropertyKind::ObjectProperty(p) => literal_fns(&p.value, out),
                    ObjectPropertyKind::SpreadProperty(s) => literal_fns(&s.argument, out),
                }
            }
        }
        Expression::ArrayExpression(a) => {
            for e in &a.elements {
                match e {
                    ArrayExpressionElement::SpreadElement(s) => literal_fns(&s.argument, out),
                    e => e.as_expression().into_iter().for_each(|e| literal_fns(e, out)),
                }
            }
        }
        _ => {}
    }
}

/// A name, or a dotted path from one (`views.renderButton`, `this.renderButton`, `this.#renderButton`), with its root: what `Workspace::resolve`,
/// or for `this` the class's method, follows.
fn named_path<'e>(e: &'e Expression<'_>) -> Option<(&'e str, String)> {
    match e.without_parentheses() {
        Expression::Identifier(id) => Some((id.name.as_str(), id.name.to_string())),
        Expression::ThisExpression(_) => Some(("this", "this".to_owned())),
        Expression::StaticMemberExpression(m) => named_path(&m.object).map(|(root, path)| (root, format!("{path}.{}", m.property.name))),
        // A private member is named `#name`, as the workspace indexes a private method (`this.#renderButton`).
        Expression::PrivateFieldExpression(m) => named_path(&m.object).map(|(root, path)| (root, format!("{path}.#{}", m.field.name))),
        _ => None,
    }
}

impl<'a> Visit<'a> for Visitor<'_, '_, '_> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        // A function handed by a bare name runs (`items.map(renderRow)`); the walk does not run one handed through a
        // namespace (`items.map(views.renderRow)`), though it calls one (`views.renderButton()`). A type-only wrapper
        // hands the function too (`items.map(renderRow as …)`).
        let args = it.arguments.iter().filter_map(|a| match a.as_expression().map(Expression::get_inner_expression) {
            Some(Expression::Identifier(id)) => Some((id.name.as_str(), id.name.to_string())),
            _ => None,
        });
        // A parameter or a local of the root's name is not the workspace function it would resolve to, unless the local
        // holds that name (`const render = renderButton`).
        let inside = self.inside(it.span.start).unwrap_or_default();
        // Through a local object or module (`helpers.renderButton()`) the walk may reach any function: the lookup is blind there.
        if let Some((root, path)) = named_path(&it.callee)
            && path.contains('.')
            && !self.read_from_param(root)
            && (self.opaque.contains(&(inside.clone(), root.to_owned()))
                || !self.scopes.last().is_some_and(|(s, _)| s.local(root)) && self.opaque.contains(&(String::new(), root.to_owned())))
        {
            self.out.renders_unnamed.insert(inside.clone());
        }
        #[expect(clippy::needless_collect, reason = "the filter borrows self, and the extend below needs self.out mutably")]
        let named: Vec<String> = named_path(&it.callee)
            .into_iter()
            .chain(args)
            .filter_map(|(root, path)| match self.aliases.get(&(inside.clone(), root.to_owned())) {
                _ if self.read_from_param(root) => None,
                Some(target) => Some(path.strip_prefix(root).map_or_else(|| target.clone(), |rest| format!("{target}{rest}"))),
                None => (!self.scopes.last().is_some_and(|(s, _)| s.local(root))).then_some(path),
            })
            .collect();
        self.out.calls_named.extend(named.into_iter().map(|n| (inside.clone(), n)));
        let key = call_key_in(self.text, it);
        // A call entry point runs only its handler, the first argument it lists that is a
        // function, as the walk reads it (`flow::Run::entry_point_handler`).
        let handler = self.entry_point_handler(it);
        // A keyed call handed a function: the walk finds a site by key in any function made in
        // the call, `route({ url, handler })` included, and one a call is handed by name. A call
        // handed none, `console.log("digest")`, gives the walk nothing to run.
        let handed = if handler.is_some() {
            1
        } else {
            // A spread may always hand one (`...[h]`), as the walk reads it (`flow::Run::may_hand_fn`).
            it.arguments.iter().filter(|a| a.as_expression().is_none_or(|e| self.names.hands_fn(e))).count()
        };
        // A key belongs to the first call with it that is handed a function, made there or not
        // (`queue.consume("mail", cb)`): a later call's function keeps its line (Rule 6.16).
        // Inside an entry point's other argument, a keyed call names nothing the walk runs.
        // Its own handler is held to this registration, the nearest around it (`flow::Run::outside_other_args`).
        let was = self.other_args.len();
        let handler_arg = handler.and_then(|h| it.arguments.get(h));
        if let Some(h) = handler_arg {
            self.other_args.push((it.span, h.span()));
        }
        let key = key.filter(|_| !self.in_other_arg(handler_arg.map_or(it.span.start, |h| h.span().start)));
        let first = key.as_ref().is_some_and(|k| !self.out.keys.contains_key(k));
        if let Some(k) = key.as_ref().filter(|_| handed > 0) {
            let inside = self.inside(it.span.start).unwrap_or_default();
            self.out.keys.entry(k.clone()).or_default().insert(inside);
            let calls = self.out.calls.entry(k.clone()).or_default();
            calls.0 += 1;
            calls.1 |= self.nested > 0;
        }
        // The key names a function made here only when the call is handed no other: the walk
        // runs every function `queue.retry("audit", a, b)` is handed, so its key is neither's,
        // and a later `queue.process("audit", …)` does not get it either.
        // Nor when a call in its arguments has the same key (`queue.make("digest", f)`): the walk makes that one's
        // function first, and it claims the key.
        let own = key.filter(|k| handed == 1 && first && !argument_calls_key(self.text, &it.arguments, k, &|e| self.names.hands_fn(e)));
        for (i, e) in it.arguments.iter().enumerate().filter_map(|(i, a)| Some((i, a.as_expression()?))) {
            if handler.is_some_and(|h| h != i) {
                continue;
            }
            match e.get_inner_expression() {
                e if is_fn(e) => self.made(e.span().start, own.clone()),
                // `route({ url, handler })`: the key names the object's one function, and neither of
                // two, however deep the other (`checks: { before }`), which the walk makes first.
                Expression::ObjectExpression(_) | Expression::ArrayExpression(_) => {
                    let mut fns = Vec::new();
                    literal_fns(e, &mut fns);
                    if let [f] = fns[..] {
                        self.made(f, own.clone());
                    }
                }
                _ => {}
            }
        }
        walk::walk_call_expression(self, it);
        self.other_args.truncate(was);
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.made(it.span.start, None);
        self.indexed(Some(it.span), None, |v| walk::walk_arrow_function_expression(v, it));
    }

    fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
        self.block(&Opens::Block(it), |v| walk::walk_block_statement(v, it));
    }

    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        self.block(&Opens::For(it), |v| walk::walk_for_statement(v, it));
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        self.block(&Opens::ForIn(it), |v| walk::walk_for_in_statement(v, it));
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.block(&Opens::ForOf(it), |v| walk::walk_for_of_statement(v, it));
    }

    fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
        self.block(&Opens::Catch(it), |v| walk::walk_catch_clause(v, it));
    }

    fn visit_switch_statement(&mut self, it: &SwitchStatement<'a>) {
        self.block(&Opens::Switch(it), |v| walk::walk_switch_statement(v, it));
    }

    fn visit_statement(&mut self, it: &Statement<'a>) {
        let start = match it {
            Statement::FunctionDeclaration(func) => Some(func.span.start),
            _ => None,
        };
        self.nest(start, |v| walk::walk_statement(v, it));
    }

    // A function bound to a name, by a declarator, an assignment or an object property, runs only where it is called:
    // calls in it are nested (`bound_fn`).
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        // An alias of an alias holds what that one does (`const second = first`).
        if let (BindingPattern::BindingIdentifier(id), Some(Expression::Identifier(t))) =
            (&it.id, it.init.as_ref().map(Expression::get_inner_expression))
            && !self.read_from_param(&t.name)
            && let Some(inside) = self.inside(it.span.start)
        {
            let target = match self.aliases.get(&(inside.clone(), t.name.to_string())) {
                Some(held) => Some(held.clone()),
                None => (!self.scopes.last().is_some_and(|(s, _)| s.local(&t.name))).then(|| t.name.to_string()),
            };
            if let Some(target) = target {
                self.aliases.insert((inside, id.name.to_string()), target);
            }
        }
        if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&it.id, &it.init) {
            let value = match init.get_inner_expression() {
                Expression::AwaitExpression(a) => a.argument.get_inner_expression(),
                e => e,
            };
            // At the file's top level, under no function (`""`).
            if matches!(value, Expression::ObjectExpression(_) | Expression::ImportExpression(_)) {
                self.opaque.insert((self.inside(it.span.start).unwrap_or_default(), id.name.to_string()));
            }
        }
        let start = it.init.as_ref().and_then(|e| self.bound_fn(e));
        self.nest(start, |v| walk::walk_variable_declarator(v, it));
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        let start = self.bound_fn(&it.right);
        self.nest(start, |v| walk::walk_assignment_expression(v, it));
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        let start = self.bound_fn(&it.value);
        self.nest(start, |v| walk::walk_object_property(v, it));
    }

    // A function's parameters, read just before its body, hide what the file makes under their
    // names inside it: every function, arrow or method, declared, exported or not.
    fn visit_formal_parameters(&mut self, it: &FormalParameters<'a>) {
        walk::walk_formal_parameters(self, it);
        let types = crate::suggest::param_types(it);
        self.params = crate::suggest::params_of(it).into_iter().map(|n| (n.clone(), types.get(&n).cloned())).collect();
    }

    // A type names parameters too, as in a return type read after the function's own
    // (`(): (save: string) => void`): they hide nothing, and leave the function's for its body.
    fn visit_ts_type_annotation(&mut self, it: &TSTypeAnnotation<'a>) {
        let params = std::mem::take(&mut self.params);
        walk::walk_ts_type_annotation(self, it);
        self.params = params;
    }

    fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
        // The walk hoists the functions a body declares and finds a line site on their lines
        // (`flow::Run::hoist`), before its first statement runs; a block's or the top level's are
        // made in no function it runs, nor is one in a function no indexed one holds.
        for st in &it.statements {
            if let Statement::FunctionDeclaration(func) = st
                && func.body.is_some()
                && self.spans.iter().any(|(a, b, _)| *a < func.span.start && func.span.start < *b)
            {
                self.made(func.span.start, None);
            }
        }
        let was = self.shadowed.len();
        self.shadowed.append(&mut self.params);
        self.indexed(None, Some(it.span), |v| walk::walk_function_body(v, it));
        self.shadowed.truncate(was);
    }

    // An arrow's expression body is its body too: `({ save }) => <button onClick={save} />`.
    fn visit_arrow_function_body(&mut self, it: &ArrowFunctionBody<'a>) {
        if matches!(it, ArrowFunctionBody::FunctionBody(_)) {
            walk::walk_arrow_function_body(self, it);
            return;
        }
        let was = self.shadowed.len();
        self.shadowed.append(&mut self.params);
        walk::walk_arrow_function_body(self, it);
        self.shadowed.truncate(was);
    }

    // A function that is not indexed hides the file's names its own body binds to data, inside it
    // (`suggest::bound_by`): `const save = props.onSave` in a cell renderer. A function it
    // makes (`const save = () => …` in an IIFE) is the component's handler, as the walk runs it.
    fn visit_expression(&mut self, it: &Expression<'a>) {
        let indexed = match it {
            Expression::FunctionExpression(f) => {
                self.made(f.span.start, None);
                self.def_of(None, f.body.as_ref().map(|b| b.span)).is_some()
            }
            Expression::ArrowFunctionExpression(a) => self.def_of(Some(a.span), None).is_some(),
            _ => true,
        };
        let (was, made_was) = (self.shadowed.len(), self.made_around.len());
        if !indexed {
            let (data, fns) = crate::suggest::bound_by(it);
            self.shadowed.extend(data.into_iter().map(|n| (n, None)));
            self.made_around.extend(fns);
        }
        walk::walk_expression(self, it);
        self.shadowed.truncate(was);
        self.made_around.truncate(made_was);
    }

    fn visit_jsx_opening_element(&mut self, it: &JSXOpeningElement<'a>) {
        let inside = self.inside(it.span.start).unwrap_or_default();
        match &it.name {
            JSXElementName::Identifier(_) => {}
            // A local or a parameter of the name is what the walk renders, which no lookup names.
            JSXElementName::IdentifierReference(r)
                if !self.read_from_param(&r.name) && !self.scopes.last().is_some_and(|(s, _)| s.local(&r.name)) =>
            {
                self.out.renders.insert((inside, r.name.to_string()));
            }
            _ => {
                self.out.renders_unnamed.insert(inside);
            }
        }
        walk::walk_jsx_opening_element(self, it);
    }

    fn visit_jsx_attribute(&mut self, it: &JSXAttribute<'a>) {
        // Only a catalog entry prop's handler runs as a site (`flow::is_entry_prop`): another prop names nothing.
        let entry_prop = match &it.name {
            JSXAttributeName::Identifier(n) if crate::flow::is_entry_prop(self.names.ws.catalog, &n.name) => Some(n.name.as_str()),
            _ => None,
        };
        if entry_prop.is_some()
            && let Some(h) = crate::flow::handler_name(it)
        {
            self.out.jsx_names.insert(h.to_owned());
        }
        if let (Some(prop), Some(JSXAttributeValue::ExpressionContainer(c))) = (entry_prop, &it.value) {
            let event = prop.strip_prefix("on").unwrap_or(prop).to_owned();
            let inside = self.inside(it.span.start).unwrap_or_default();
            let line = self.line(it.span.start);
            // `onClick={(save)}` is `save`, as discovery and the walk name it (`flow::handler_name`). Behind a type-only
            // wrapper (`save as Handler`) a value is what it wraps, but the walk finds it by its line, not its name.
            let raw = c.expression.as_expression().map(Expression::without_parentheses);
            let wrapped = raw.is_some_and(|e| {
                matches!(
                    e,
                    Expression::TSAsExpression(_)
                        | Expression::TSSatisfiesExpression(_)
                        | Expression::TSNonNullExpression(_)
                        | Expression::TSTypeAssertion(_)
                )
            });
            let handed = match raw.map(Expression::get_inner_expression) {
                // A parameter of that name hides what the file makes: `Button({ save })`'s `save` is a prop,
                // unless a block's binding nearer the prop hides the parameter in turn (`read_from_param`).
                Some(Expression::Identifier(id)) if self.read_from_param(id.name.as_str()) => {
                    self.out.jsx_props.insert((inside.clone(), id.name.to_string(), event.clone()));
                    None
                }
                // A name the component binds to data (`const save = props.onSave`) is that data.
                Some(Expression::Identifier(id)) if self.scopes.last().is_some_and(|(s, _)| s.local_data(id.name.as_str())) => None,
                Some(Expression::Identifier(id)) if !wrapped => {
                    if self.made_around.iter().any(|m| m == id.name.as_str()) {
                        self.made_unindexed.insert((inside.clone(), id.name.to_string()));
                    }
                    Some(Some(id.name.to_string()))
                }
                // `handlers.remove` is named `remove`, as the walk names it; read from a parameter
                // (`actions.remove` of a prop), it is the renderer's, as discovery reads it.
                Some(Expression::StaticMemberExpression(m)) if self.root_shadowed(&m.object) => {
                    self.out.jsx_props.insert((inside.clone(), m.property.name.to_string(), event.clone()));
                    None
                }
                Some(Expression::Identifier(_) | Expression::StaticMemberExpression(_)) if wrapped => Some(None),
                Some(Expression::StaticMemberExpression(m)) => {
                    self.members.insert((line, inside.clone(), event.clone(), m.property.name.to_string()));
                    Some(Some(m.property.name.to_string()))
                }
                // A DOM event's inline handler is found by the line of its attribute.
                Some(Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)) => {
                    self.made(it.span.start, None);
                    Some(None)
                }
                // So is React's `useCallback` of one, read as the walk reads the hook (`Scopes::makes_fn`).
                Some(e @ Expression::CallExpression(_)) if self.makes_fn(e) => {
                    self.made(it.span.start, None);
                    Some(None)
                }
                // Any other call of a name the file resolves (`makeHandler()`) may return a function only a walk sees; a
                // local's or a parameter's is read where it is bound (`const useCallback = (f, d) => d`).
                Some(Expression::CallExpression(c))
                    if named_path(&c.callee).is_some_and(|(root, _)| {
                        !self.read_from_param(root) && !self.scopes.last().is_some_and(|(s, _)| s.local(root))
                    }) =>
                {
                    self.out.jsx_calls.insert((line, inside.clone(), event.clone()));
                    None
                }
                // So may a choice or a sequence (`ready ? save : undefined`, `(track(), save)`), as the walk works it out.
                Some(Expression::ConditionalExpression(_) | Expression::SequenceExpression(_)) => {
                    self.out.jsx_calls.insert((line, inside.clone(), event.clone()));
                    None
                }
                _ => None,
            };
            if let Some(name) = handed {
                if let Some(n) = &name {
                    self.out.jsx.insert((inside.clone(), n.clone(), event.clone()));
                }
                self.out.jsx_lines.insert((line, inside, event, name));
            }
        }
        walk::walk_jsx_attribute(self, it);
    }
}

/// Whether a call inside `args` that is handed a function (`hands`) has the key `key` (`queue.make("digest", f)` in
/// `queue.process("digest", …)`), as the walk makes it while evaluating them. Not one in a function that is itself an
/// argument, which runs later; but one in an IIFE or a function handed to another call is read, since the walk may run
/// those while it evaluates the arguments (Rules 1.12, 1.17).
fn argument_calls_key(text: &str, args: &[oxc_ast::ast::Argument<'_>], key: &str, hands: &dyn Fn(&Expression<'_>) -> bool) -> bool {
    struct Keys<'t> {
        text: &'t str,
        key: &'t str,
        hands: &'t dyn Fn(&Expression<'_>) -> bool,
        found: bool,
    }
    impl<'a> Visit<'a> for Keys<'_> {
        fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
            let handed = it.arguments.iter().any(|a| a.as_expression().is_none_or(|e| (self.hands)(e)));
            self.found |= handed && call_key_in(self.text, it).as_deref() == Some(self.key);
            walk::walk_call_expression(self, it);
        }
    }
    let mut keys = Keys { text, key, hands, found: false };
    for a in args.iter().filter(|a| !a.as_expression().is_some_and(|e| is_fn(e.get_inner_expression()))) {
        keys.visit_argument(a);
    }
    keys.found
}

struct Lookup<'l, 'a> {
    ws: &'l Workspace<'a>,
    places: &'l [Places],
}

impl Lookup<'_, '_> {
    fn file(&self, rel: &str) -> Option<usize> {
        self.ws.files.iter().position(|f| f.rel == rel)
    }

    /// The indexed functions the walk renders from `name` in `file`, it among them, by the components
    /// each renders, and the functions each calls or hands a call (`calls_named`), by a name that resolves to one (`Workspace::resolve`, as `flow::eval_jsx` follows
    /// them); with whether one renders a component the lookup cannot name: a name resolving to no
    /// indexed function nor an import (a package's component, which the walk does not enter).
    fn rendered(&self, file: usize, name: &str) -> (BTreeSet<(usize, String)>, bool) {
        let mut seen = BTreeSet::from([(file, name.to_owned())]);
        let mut next = vec![(file, name.to_owned())];
        let mut blind = false;
        while let Some((f, inside)) = next.pop() {
            let Some(p) = self.places.get(f) else { continue };
            blind |= p.renders_unnamed.contains(&inside);
            let rendered = p.renders.iter().filter(|(i, _)| *i == inside).map(|(_, n)| (n, true));
            let called = p.calls_named.iter().filter(|(i, _)| *i == inside).map(|(_, n)| (n, false));
            for (tag, component) in rendered.chain(called) {
                // `this.renderButton()` in a method: the class's own method, or one it inherits, as the walk calls it.
                let own = tag
                    .strip_prefix("this.")
                    .filter(|m| !m.contains('.'))
                    .zip(inside.split_once('.').map(|(class, _)| class))
                    .and_then(|(m, class)| self.ws.method(f, class, m));
                match own.or_else(|| self.ws.resolve(f, tag)) {
                    Some((t, n)) if self.ws.files.at(t).fns.contains_key(&n) => {
                        if seen.insert((t, n.clone())) {
                            next.push((t, n));
                        }
                    }
                    _ => blind |= component && !self.ws.files.at(f).imports.contains_key(tag),
                }
            }
        }
        (seen, blind)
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
            h.candidates = self.same_name(rel, name, e.site.as_deref(), e.event.as_deref());
            return h;
        };
        if self.ws.find(&e.entry).is_none() {
            h.problem = Some(format!("{rel} has no function {name}"));
            let mut c = self.same_name(rel, name, e.site.as_deref(), e.event.as_deref());
            c.extend(self.renamed_method(file, name, e.site.as_deref(), e.event.as_deref()));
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
            if at.parse::<usize>().is_err() {
                h.candidates = self.moved_key(&e.entry, name, at, e.event.as_deref());
            }
            return h;
        };
        let p = self.places.get(sf);
        // A site with an event is any component's the entry renders (`flow::eval_jsx`), in the site's file.
        let (rendered, blind) = self.rendered(file, name);
        let renders = |inside: &String| rendered.contains(&(sf, inside.clone()));
        if let (Ok(line), Some(event)) = (at.parse::<usize>(), e.event.as_deref()) {
            // A line site with an event is found by an inline handler of that event on the line; a named
            // one only by its name (`flow::site_match`).
            let attrs = || p.into_iter().flat_map(|p| &p.jsx_lines).filter(|(_, i, ev, _)| renders(i) && ev == event);
            let called = p.is_some_and(|p| p.jsx_calls.iter().any(|(l, i, ev)| *l == line && renders(i) && ev == event));
            if !attrs().any(|(l, _, _, n)| *l == line && n.is_none()) && !blind && !called {
                h.problem = Some(format!("no {event} handler is at {site}"));
                let sites: BTreeSet<(String, &str)> = attrs()
                    .map(|(l, i, _, n)| (n.as_ref().map_or_else(|| format!("{srel}:{l}"), |n| format!("{srel}:{n}")), i.as_str()))
                    .collect();
                h.candidates = sites
                    .into_iter()
                    .map(|(s, i)| Candidate { entry: e.entry.clone(), site: Some(s), why: format!("{event} in {i}") })
                    .collect();
            }
            return h;
        }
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
        // A site with an event is found only by its own prop (`flow::its_event`).
        let event = e.event.as_deref();
        let found = if event.is_some() {
            blind || p.is_some_and(|p| p.jsx.iter().any(|(i, n, _)| n == at && renders(i) && p.jsx_in(i, at, event)))
        } else {
            p.is_some_and(|p| p.keys.contains_key(at) || p.jsx_in(name, at, None)) || self.ws.files.at(sf).fns.contains_key(at)
        };
        // A schedule on a client only the walk can name may be any of the file's unnamed ones; a prop of a
        // component the entry renders, not the entry's own, may hold any function its renderer hands it.
        let prop = |event: &str| {
            p.is_some_and(|p| p.jsx_props.iter().any(|(i, n, ev)| n == at && ev == event && renders(i) && (sf, i.as_str()) != (file, name)))
        };
        let unsettled = event.map_or_else(|| at.ends_with(":schedule") && p.is_some_and(|p| p.unnamed_schedules), prop);
        if !found && !unsettled {
            h.problem = Some(format!("nothing in {srel} is handed by {at}"));
            h.candidates = event.map_or_else(|| self.same_key(sf, at), |event| self.same_prop(at, event));
        }
        h
    }

    /// The same function in another file; a key site goes with it when its call is made in that function there. A
    /// site that does not carry (a line, or a key that function does not hand) gives that function's
    /// own sites there, as `renamed_method` does: never the function without one.
    fn same_name(&self, rel: &str, name: &str, site: Option<&str>, event: Option<&str>) -> Vec<Candidate> {
        let key = site.and_then(|s| s.split_once(':')).map(|(_, k)| k).filter(|k| k.parse::<usize>().is_err());
        let mut out: Vec<Candidate> = self
            .ws
            .files
            .iter()
            .zip(self.places)
            .enumerate()
            .filter(|(_, (f, _))| f.rel != rel && f.fns.contains_key(name))
            .flat_map(|(i, (f, p))| {
                let entry = format!("{}#{name}", f.rel);
                let carried = key
                    .filter(|k| {
                        (event.is_none() && p.keys.get(*k).is_some_and(|ins| ins.contains(name)) && !p.unordered(k))
                            || p.jsx_in(name, k, event)
                    })
                    .map(|k| format!("{}:{k}", f.rel));
                match (site, carried) {
                    (Some(_), None) => event.map_or_else(|| self.made_in(i, &f.rel, name, &entry), |ev| self.props_in(i, name, ev, &entry)),
                    (_, site) => vec![Candidate { entry, site, why: format!("{name} is in {}", f.rel) }],
                }
            })
            .collect();
        out.sort();
        out
    }

    /// `Class.m` gone from a class that has one method left besides its constructor. With a
    /// site, the site goes with it when it still finds a function in that method; else that
    /// method's own sites are offered, never the whole method without one.
    fn renamed_method(&self, file: usize, name: &str, site: Option<&str>, event: Option<&str>) -> Vec<Candidate> {
        let Some((class, _)) = name.split_once('.') else { return Vec::new() };
        let f = self.ws.files.at(file);
        let prefix = format!("{class}.");
        let mut left = f.fns.keys().filter(|k| k.starts_with(&prefix) && k.as_str() != format!("{class}.constructor"));
        let (Some(only), None) = (left.next(), left.next()) else { return Vec::new() };
        let entry = format!("{}#{only}", f.rel);
        let why = format!("{only} is the one method {class} has now");
        let Some(site) = site else {
            return vec![Candidate { entry, site: None, why }];
        };
        let found = site.split_once(':').is_some_and(|(srel, at)| {
            let p = self.file(srel).and_then(|sf| self.places.get(sf));
            match (at.parse::<usize>(), event) {
                (Ok(line), Some(ev)) => {
                    p.is_some_and(|p| p.jsx_lines.iter().any(|(l, i, e, n)| *l == line && i == only && e == ev && n.is_none()))
                }
                (Ok(line), None) => p.and_then(|p| p.made.get(&line)).is_some_and(|(inside, _)| inside.as_deref() == Some(only.as_str())),
                (Err(_), Some(_)) => p.is_some_and(|p| p.jsx_in(only, at, event)),
                (Err(_), None) => p.is_some_and(|p| p.keys.get(at).is_some_and(|ins| ins.contains(only)) && !p.unordered(at)),
            }
        });
        if found {
            return vec![Candidate { entry, site: Some(site.to_owned()), why }];
        }
        event.map_or_else(|| self.made_in(file, &f.rel, only, &entry), |ev| self.props_in(file, only, ev, &entry))
    }

    /// The props of `event` in function `name`, as sites for `entry`: by the name a prop is given,
    /// else by its line.
    fn props_in(&self, file: usize, name: &str, event: &str, entry: &str) -> Vec<Candidate> {
        let Some(p) = self.places.get(file) else { return Vec::new() };
        let rel = &self.ws.files.at(file).rel;
        let sites: BTreeSet<String> = p
            .jsx_lines
            .iter()
            .filter(|(_, i, ev, _)| i == name && ev == event)
            .map(|(l, _, _, n)| n.as_ref().map_or_else(|| format!("{rel}:{l}"), |n| format!("{rel}:{n}")))
            .collect();
        sites.into_iter().map(|s| Candidate { entry: entry.to_owned(), site: Some(s), why: format!("{event} in {name}") }).collect()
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

    /// The key in the files that hand it now: only the site moved, so the entry stays as it is when the walk running it
    /// reaches the function the call is made in (`rendered`: `register()`, imported or in its own file), or the call is
    /// made at the top level of its own file or one it imports, which runs as it loads; else the function the call is
    /// made in is the entry, and beside it the entry too in its own file or one it imports, since the lookup does not
    /// follow everything the walk does (`new Worker()` runs its constructor).
    /// A site with an event is its prop's, in a component the entry renders.
    fn moved_key(&self, entry: &str, name: &str, key: &str, event: Option<&str>) -> Vec<Candidate> {
        let from = entry.split_once('#').and_then(|(rel, n)| self.file(rel).map(|f| (f, n)));
        let (reach, _) = from.map(|(f, n)| self.rendered(f, n)).unwrap_or_default();
        let imports = |i: usize| from.is_some_and(|(f, _)| f == i || self.ws.files.at(f).imports.values().any(|imp| imp.file == Some(i)));
        let mut out: Vec<Candidate> = self
            .ws
            .files
            .iter()
            .zip(self.places)
            .enumerate()
            .flat_map(|(i, (f, p))| {
                let entries: BTreeSet<String> = match event {
                    Some(_) if p.jsx_in(name, key, event) => BTreeSet::from([entry.to_owned()]),
                    None if !p.unordered(key) => p
                        .keys
                        .get(key)
                        .into_iter()
                        .flatten()
                        .flat_map(|inside| {
                            let reached = reach.contains(&(i, inside.clone())) || (inside.is_empty() && imports(i));
                            // Not followed (`new Worker()`, a component it cannot name) in a file it loads: either may be it.
                            let maybe = !reached && imports(i);
                            let owner = (!reached && !inside.is_empty()).then(|| format!("{}#{inside}", f.rel));
                            (reached || maybe).then(|| entry.to_owned()).into_iter().chain(owner)
                        })
                        .collect(),
                    _ => BTreeSet::new(),
                };
                let (site, why) = (format!("{}:{key}", f.rel), format!("{key} is handed in {}", f.rel));
                entries.into_iter().map(move |entry| Candidate { entry, site: Some(site.clone()), why: why.clone() })
            })
            .collect();
        out.sort();
        out
    }

    /// A prop of `event` given a function named `name`, in the component it is in: a site with an
    /// event is found only by its own prop (`flow::its_event`), never by a call's key.
    fn same_prop(&self, name: &str, event: &str) -> Vec<Candidate> {
        let mut out: Vec<Candidate> = self
            .ws
            .files
            .iter()
            .zip(self.places)
            .flat_map(|(f, p)| {
                p.jsx.iter().filter(|(inside, n, ev)| !inside.is_empty() && n == name && ev == event).map(|(inside, ..)| Candidate {
                    entry: format!("{}#{inside}", f.rel),
                    site: Some(format!("{}:{name}", f.rel)),
                    why: format!("{event} {name} is in {inside}"),
                })
            })
            .collect();
        out.sort();
        out
    }

    /// The key in another file, in the function its call is made in.
    fn same_key(&self, file: usize, key: &str) -> Vec<Candidate> {
        let mut out = Vec::new();
        for (i, (f, p)) in self.ws.files.iter().zip(self.places).enumerate() {
            if i == file {
                continue;
            }
            if p.unordered(key) {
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
        health_of(files, entry, site, None)
    }

    fn health_of(files: &[(&str, &str)], entry: &str, site: &str, event: Option<&str>) -> Health {
        health_with(files, &crate::builtin_catalog(), entry, site, event)
    }

    fn health_with(files: &[(&str, &str)], catalog: &Catalog, entry: &str, site: &str, event: Option<&str>) -> Health {
        let sources =
            workspace::Sources::from_files(Path::new("/src"), files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
        let e =
            Entry { entry: entry.into(), actor: "Queue".into(), event: event.map(str::to_owned), site: Some(site.into()), language: None };
        check_sources(&sources, &[("case".to_owned(), e)], catalog).remove(0)
    }

    fn sites(h: &Health) -> Vec<(&str, Option<&str>)> {
        h.candidates.iter().map(|c| (c.entry.as_str(), c.site.as_deref())).collect()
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
        // A choice hands either branch, a sequence its last expression, as the walk reads them.
        assert_eq!(given("\"digest\", true ? (job: string) => job : undefined"), None);
        assert_eq!(given("\"digest\", (config, named)"), None);
        assert_eq!(given("\"digest\", (named, config)"), Some("nothing in jobs/digest.ts is handed by digest".into()));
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

    /// A site with an event is found only by its own prop, as the walk runs it: `onMouseDown={save}`
    /// is no Click, and no function of that name stands in for the prop.
    #[test]
    fn a_dom_event_site_is_found_only_by_its_own_prop() {
        let text = "export function Toolbar() {\n  const save = () => \"saved\";\n  return <button onMouseDown={save}>x</button>;\n}\n";
        let files = [("Toolbar.tsx", text)];
        let click = health_of(&files, "Toolbar.tsx#Toolbar", "Toolbar.tsx:save", Some("Click"));
        assert_eq!(click.problem, Some("nothing in Toolbar.tsx is handed by save".into()), "{click:?}");
        let down = health_of(&files, "Toolbar.tsx#Toolbar", "Toolbar.tsx:save", Some("MouseDown"));
        assert_eq!(down.problem, None, "{down:?}");
        let named = "export function Toolbar() {\n  return <button onMouseDown={() => 1}>x</button>;\n}\nexport function save() {}\n";
        let by_fn = health_of(&[("Toolbar.tsx", named)], "Toolbar.tsx#Toolbar", "Toolbar.tsx:save", Some("Click"));
        assert!(by_fn.problem.is_some(), "{by_fn:?}");
    }

    /// Parameters a type names, as in a return type read after the function's own, hide nothing:
    /// `save` here is the component's own function.
    #[test]
    fn a_parameter_a_return_type_names_hides_nothing() {
        let text = "export function Toolbar(): JSX.Element & { onSave?: (save: string) => void } {\n  \
                    const save = () => \"saved\";\n  return <button onClick={save}>x</button>;\n}\n";
        let h = health_of(&[("Toolbar.tsx", text)], "Toolbar.tsx#Toolbar", "Toolbar.tsx:save", Some("Click"));
        assert_eq!(h.problem, None, "{h:?}");
    }

    /// An arrow's expression body is its body too: `Button`'s `save` is its prop, not the
    /// file's function.
    #[test]
    fn an_arrow_parameter_hides_a_function_in_an_expression_body() {
        let text = "function save() {}\nexport const Button = ({ save }) => <button onClick={save} />;\n";
        let h = health_of(&[("Button.tsx", text)], "Button.tsx#Button", "Button.tsx:save", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
    }

    /// A line site with an event is found by an attribute of that event on the line, as the walk
    /// finds it: an inline handler for another event is not it, and a named handler made on
    /// another line is.
    #[test]
    fn a_line_site_with_an_event_is_found_by_its_attribute() {
        let inline = "export function Toolbar() {\n  return <button onMouseDown={() => 1}>x</button>;\n}\n";
        let other = health_of(&[("Toolbar.tsx", inline)], "Toolbar.tsx#Toolbar", "Toolbar.tsx:2", Some("Click"));
        assert!(other.problem.is_some(), "{other:?}");
        let own = health_of(&[("Toolbar.tsx", inline)], "Toolbar.tsx#Toolbar", "Toolbar.tsx:2", Some("MouseDown"));
        assert_eq!(own.problem, None, "{own:?}");
        let named = "export function Toolbar() {\n  const save = () => \"saved\";\n  return <button onClick={save}>x</button>;\n}\n";
        // A named handler is found by its name only (`flow::site_match`): its attribute's line is
        // no site, and the name is offered instead.
        let h = health_of(&[("Toolbar.tsx", named)], "Toolbar.tsx#Toolbar", "Toolbar.tsx:3", Some("Click"));
        assert_eq!(h.problem, Some("no Click handler is at Toolbar.tsx:3".into()), "{h:?}");
        assert_eq!(sites(&h), [("Toolbar.tsx#Toolbar", Some("Toolbar.tsx:save"))], "{h:?}");
        let lost = health_of(&[("Toolbar.tsx", named)], "Toolbar.tsx#Toolbar", "Toolbar.tsx:9", Some("Click"));
        let sites: Vec<Option<&str>> = lost.candidates.iter().map(|c| c.site.as_deref()).collect();
        assert_eq!(sites, [Some("Toolbar.tsx:save")], "{lost:?}");
    }

    /// A function handed in an object with a key (`route({ url, handler })`) has the key site,
    /// when it is the object's one function.
    #[test]
    fn a_function_in_a_keyed_object_has_the_key_site() {
        let given = |object: &str| {
            let text = format!(
                "import Fastify from \"fastify\";\nexport function main(): void {{\n  const app = Fastify();\n  app.route({object});\n}}\n"
            );
            health(&[("routes.ts", &text)], "routes.ts#main", "routes.ts:4").key_site
        };
        assert_eq!(given("{ url: \"/jobs\", handler: async () => 1 }"), Some("routes.ts:/jobs".into()));
        assert_eq!(given("{ url: \"/jobs\", preHandler: async () => 0, handler: async () => 1 }"), None);
        // A function deeper in the object is made first, and takes the key in the walk.
        assert_eq!(given("{ url: \"/jobs\", checks: { before: async () => 0 }, handler: async () => 1 }"), None);
        assert_eq!(given("{ url: \"/jobs\", checks: [async () => 0], handler: async () => 1 }"), None);
    }

    /// A key that also names a DOM handler of the file (`onClick={save}`) is not offered: a site
    /// `App.tsx:save` would collect that handler too, as `Run::starts` refuses it (Rule 6.16).
    #[test]
    fn a_key_a_jsx_handler_also_names_is_not_offered() {
        let text = "import * as queue from \"bullish\";\nexport function App() {\n  const save = () => fetch(\"/save\");\n  \
                    queue.process(\"save\", (job: string) => job);\n  return <button onClick={save}>Save</button>;\n}\n";
        let h = health(&[("App.tsx", text)], "App.tsx#App", "App.tsx:4");
        assert_eq!((h.problem.as_deref(), h.key_site.as_deref()), (None, None), "{h:?}");
        let lost = health(&[("App.tsx", text)], "App.tsx#App", "App.tsx:40");
        assert!(sites(&lost).contains(&("App.tsx#App", Some("App.tsx:4"))), "{lost:?}");
        assert!(!sites(&lost).iter().any(|(_, s)| *s == Some("App.tsx:save")), "{lost:?}");
        // With no handler of that name, the key is offered.
        let other = text.replace("onClick={save}", "onClick={() => 1}");
        assert_eq!(health(&[("App.tsx", &other)], "App.tsx#App", "App.tsx:4").key_site.as_deref(), Some("App.tsx:save"));
    }

    /// A call holding a nested call with its own key (`queue.process("digest", queue.make("digest", f), g)`) offers
    /// no key site for its function's line: the walk gives the key to the nested call's function, made first.
    #[test]
    fn a_key_a_nested_argument_call_also_names_is_not_offered() {
        let text = "import * as queue from \"bullish\";\nexport function main() {\n  queue.process(\n    \"digest\",\n    \
                    queue.make(\"digest\", () => first()),\n    () => second(),\n  );\n}\nfunction first() {\n  fetch(\"/first\");\n}\nfunction second() {\n  fetch(\"/second\");\n}\n";
        let h = health(&[("jobs.ts", text)], "jobs.ts#main", "jobs.ts:6");
        assert_eq!((h.problem.as_deref(), h.key_site.as_deref()), (None, None), "{h:?}");
        // The key runs the nested call's function, not the line's.
        let sources = workspace::Sources::from_files(Path::new("/src"), vec![("jobs.ts".to_owned(), text.to_owned())]);
        let e =
            Entry { entry: "jobs.ts#main".into(), actor: "Queue".into(), event: None, site: Some("jobs.ts:digest".into()), language: None };
        let trace = crate::analyze_sources(&sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function))
            .map(|m| m.trace_at(crate::Level::Function).to_string());
        assert!(trace.as_ref().is_ok_and(|t| t.contains("/first") && !t.contains("/second")), "{trace:?}");
        // A nested call handed no function claims nothing, nor does one in a function the call is handed, which runs
        // later: the key is the line's, and offered.
        let offered = |text: &str, wants: &str| {
            let h = health(&[("jobs.ts", text)], "jobs.ts#main", "jobs.ts:6");
            assert_eq!((h.problem.as_deref(), h.key_site.as_deref()), (None, Some("jobs.ts:digest")), "{text}: {h:?}");
            let sources = workspace::Sources::from_files(Path::new("/src"), vec![("jobs.ts".to_owned(), text.to_owned())]);
            let trace =
                crate::analyze_sources(&sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function))
                    .map(|m| m.trace_at(crate::Level::Function).to_string());
            assert!(trace.as_ref().is_ok_and(|t| t.contains(wants)), "{text}: {trace:?}");
        };
        let unhanded = text.replace("queue.make(\"digest\", () => first())", "queue.make(\"digest\", \"x\")");
        offered(&unhanded, "/second");
        let later = text.replace(
            "    queue.make(\"digest\", () => first()),\n    () => second(),\n",
            "    \"x\",\n    () => { queue.make(\"digest\", () => first()); second(); },\n",
        );
        offered(&later, "/second");
        // But one the walk runs while it reads the arguments claims it: an IIFE, or a function handed to a callee it
        // does not know (Rules 1.12, 1.17).
        for nested in ["(() => queue.make(\"digest\", () => first()))()", "wrap(() => queue.make(\"digest\", () => first()))"] {
            let text = format!(
                "{}function wrap(f: () => unknown) {{\n  return f();\n}}\n",
                text.replace("queue.make(\"digest\", () => first())", nested)
            );
            let h = health(&[("jobs.ts", &text)], "jobs.ts#main", "jobs.ts:6");
            assert_eq!(h.key_site, None, "{nested}: {h:?}");
        }
    }

    /// A JSX site is a catalog entry prop's only: with no entry for `action`, `<form action={save}>` names nothing the
    /// walk runs, by name or by line.
    #[test]
    fn a_jsx_site_without_its_entry_prop_is_broken() {
        let named = "export function App() {\n  const save = () => fetch(\"/save\");\n  return <form action={save} />;\n}\n";
        let inline = "export function App() {\n  return <form action={() => fetch(\"/save\")} />;\n}\n";
        let entry = "[[entry_point]]\nform = \"jsx\"\nprops = \"action\"\nactor = \"User\"\n";
        let taught = crate::builtin_catalog().with(Catalog::parse(entry).unwrap());
        for (text, site) in [(named, "App.tsx:save"), (inline, "App.tsx:2")] {
            let h = health_with(&[("App.tsx", text)], &taught, "App.tsx#App", site, Some("action"));
            assert_eq!(h.problem, None, "{site}: {h:?}");
            let h = health_with(&[("App.tsx", text)], &crate::builtin_catalog(), "App.tsx#App", site, Some("action"));
            assert!(h.problem.is_some(), "{site}: {h:?}");
        }
    }

    /// A spread argument may hand a function (`queue.process("digest", ...[h])`), so its key is a site, as
    /// the walk reads it (`flow::Run::may_hand_fn`).
    #[test]
    fn a_key_handed_a_function_in_a_spread_is_found() {
        let text = "import * as queue from \"queueish\";\nexport function main(): void {\n  queue.process(\"digest\", ...[(job: string) => job]);\n}\n";
        let h = health(&[("worker.ts", text)], "worker.ts#main", "worker.ts:digest");
        assert_eq!(h.problem, None, "{h:?}");
        // Its line finds it too.
        let line = health(&[("worker.ts", text)], "worker.ts#main", "worker.ts:3");
        assert_eq!(line.problem, None, "{line:?}");
    }

    /// So is one behind a type-only wrapper (`(job => job) as Handler`), or spread into an object or array the call is
    /// handed (`{ path, ...{ handler } }`, `[...[h]]`), as the walk reads each; the walk agrees.
    #[test]
    fn a_key_handed_a_wrapped_or_spread_function_is_found() {
        for arg in [
            "\"digest\", ((job: string) => job) as Handler",
            "\"digest\", ((job: string) => job) satisfies Handler",
            "{ path: \"digest\", ...{ handler: (job: string) => job } }",
            "\"digest\", [...[(job: string) => job]]",
        ] {
            let text = format!(
                "import * as queue from \"queueish\";\ntype Handler = (job: string) => string;\nexport function main(): void {{\n  \
                 queue.process({arg});\n}}\n"
            );
            let files = [("worker.ts", text.as_str())];
            let h = health(&files, "worker.ts#main", "worker.ts:digest");
            assert_eq!(h.problem, None, "{arg}: {h:?}");
            let sources =
                workspace::Sources::from_files(Path::new("/src"), files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
            let e = Entry {
                entry: "worker.ts#main".into(),
                actor: "Queue".into(),
                event: None,
                site: Some("worker.ts:digest".into()),
                language: None,
            };
            let walked =
                crate::analyze_sources(&sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function));
            assert!(walked.is_ok(), "{arg}: the walk finds it");
        }
    }

    /// A function handed in an array (`app.get("/jobs", [h])`) takes the call's key in the walk.
    #[test]
    fn a_function_in_an_array_has_the_key_site() {
        let text = "import Fastify from \"fastify\";\nexport function main(): void {\n  const app = Fastify();\n  \
                    app.get(\"/jobs\", [async () => 1]);\n}\n";
        let h = health(&[("routes.ts", text)], "routes.ts#main", "routes.ts:4");
        assert_eq!(h.key_site.as_deref(), Some("routes.ts:/jobs"), "{h:?}");
        let saved = health(&[("routes.ts", text)], "routes.ts#main", "routes.ts:/jobs");
        assert_eq!(saved.problem, None, "{saved:?}");
    }

    /// When a call with the key sits in a function made inside the entry and run later, the
    /// walk may meet another call with that key first: the key names neither handler.
    #[test]
    fn a_key_whose_calls_run_in_an_unknown_order_is_not_offered() {
        let text = "import * as queue from \"bullish\";\nexport function main(): void {\n  function later() {\n    \
                    queue.consume(\"digest\", (job: string) => job);\n  }\n  queue.consume(\"digest\", (job: string) => job + \"!\");\n  \
                    later();\n}\n";
        let h = health(&[("jobs/main.ts", text)], "jobs/main.ts#main", "jobs/main.ts:4");
        assert_eq!((h.problem.as_deref(), h.key_site.as_deref()), (None, None), "{h:?}");
        let lost = health(&[("jobs/main.ts", text)], "jobs/main.ts#main", "jobs/main.ts:40");
        let sites: Vec<Option<&str>> = lost.candidates.iter().map(|c| c.site.as_deref()).collect();
        // `later`, declared on line 3, is made there too: the walk hoists it and runs it for that site.
        assert_eq!(sites, [Some("jobs/main.ts:3"), Some("jobs/main.ts:4"), Some("jobs/main.ts:6")], "{lost:?}");
    }

    /// So it is when that function is made by assignment, held in an object, or kept by `useCallback`: each runs
    /// only where it is called, so the key names neither handler.
    #[test]
    fn a_key_in_an_assigned_held_or_callback_function_run_later_is_not_offered() {
        for (decl, open, close, call) in [
            ("let later: () => void;", "later = () => {", "};", "later();"),
            ("void 0;", "const jobs = { later: () => {", "} };", "jobs.later();"),
            ("void 0;", "const later = useCallback(() => {", "}, []);", "later();"),
            ("let later: () => void;", "later = useCallback(() => {", "}, []);", "later();"),
            ("void 0;", "const jobs = { later: useCallback(() => {", "}, []) };", "jobs.later();"),
        ] {
            let text = format!(
                "import * as queue from \"bullish\";\nimport {{ useCallback }} from \"react\";\nexport function main(): void {{\n  {decl}\n  \
                 {open}\n    queue.consume(\"digest\", (job: string) => job);\n  {close}\n  \
                 queue.consume(\"digest\", (job: string) => job + \"!\");\n  {call}\n}}\n"
            );
            let h = health(&[("jobs/main.ts", &text)], "jobs/main.ts#main", "jobs/main.ts:6");
            assert_eq!((h.problem.as_deref(), h.key_site.as_deref()), (None, None), "{open}: {h:?}");
        }
    }

    /// Functions made on one line in different functions: the line's key is the first one's,
    /// which the walk running the other never meets, so no key is offered there, and a lost
    /// site is offered the line.
    #[test]
    fn a_line_shared_by_two_functions_offers_no_key() {
        let text = "import * as q from \"bullish\";\nfunction a() { q.process(\"x\", () => 1); } \
                    export function b() { q.process(\"y\", () => 2); }\n";
        let files = [("jobs.ts", text)];
        for entry in ["jobs.ts#a", "jobs.ts#b"] {
            let h = health(&files, entry, "jobs.ts:2");
            assert_eq!((h.problem.as_deref(), h.key_site.as_deref()), (None, None), "{h:?}");
        }
        let lost = health(&files, "jobs.ts#a", "jobs.ts:40");
        assert_eq!(sites(&lost), [("jobs.ts#a", Some("jobs.ts:2"))], "{lost:?}");
    }

    /// A moved function carries its key site only when the key's call is made in it: a key
    /// another function of that file registers is not reached by the walk running this one.
    #[test]
    fn a_moved_function_carries_only_its_own_key() {
        let new = "import * as q from \"bullish\";\nexport function main() { q.process(\"weekly\", () => 1); }\n\
                   function other() { q.process(\"digest\", () => 2); }\n";
        let h = health(&[("new.ts", new)], "old.ts#main", "old.ts:digest");
        assert_eq!(sites(&h), [("new.ts#main", Some("new.ts:weekly"))], "{h:?}");
    }

    /// A keyed registration moved to another file while its entry stayed: the same key there is
    /// offered with the entry as it is, only the site moved.
    #[test]
    fn a_key_site_whose_file_is_gone_is_found_in_another_file() {
        let main = "import { register } from \"./routes/new\";\nexport function main(): void {\n  register();\n}\n";
        let routes =
            "import * as q from \"bullish\";\nexport function register(): void {\n  q.process(\"digest\", (job: string) => job);\n}\n";
        let h = health(&[("bootstrap.ts", main), ("routes/new.ts", routes)], "bootstrap.ts#main", "routes/old.ts:digest");
        assert_eq!(h.problem.as_deref(), Some("routes/old.ts is not in the folder"));
        let c: Vec<(&str, Option<&str>)> = h.candidates.iter().map(|c| (c.entry.as_str(), c.site.as_deref())).collect();
        assert_eq!(c, [("bootstrap.ts#main", Some("routes/new.ts:digest"))], "{h:?}");
    }

    /// One in a file the entry's file does not import may never be reached by it: it is offered with the function
    /// that registers it as the entry.
    #[test]
    fn a_key_site_whose_file_is_gone_names_its_registering_function_when_the_entry_does_not_import_it() {
        let digest = "export function main(): void {}\n";
        let rebuild =
            "import * as q from \"bullish\";\nexport function start(): void {\n  q.process(\"rebuild\", (job: string) => job);\n}\n";
        let h = health(&[("jobs/digest.ts", digest), ("other/rebuild.ts", rebuild)], "jobs/digest.ts#main", "old.ts:rebuild");
        assert_eq!(h.problem.as_deref(), Some("old.ts is not in the folder"));
        assert_eq!(sites(&h), [("other/rebuild.ts#start", Some("other/rebuild.ts:rebuild"))], "{h:?}");
    }

    /// One moved into the entry's own file is reached as before: the entry stays.
    #[test]
    fn a_key_site_moved_into_the_entrys_own_file_keeps_the_entry() {
        let digest = "import * as q from \"bullish\";\nfunction start(): void {\n  q.process(\"rebuild\", (job: string) => job);\n}\n\
                      export function main(): void {\n  start();\n}\n";
        let h = health(&[("jobs/digest.ts", digest)], "jobs/digest.ts#main", "old.ts:rebuild");
        assert_eq!(sites(&h), [("jobs/digest.ts#main", Some("jobs/digest.ts:rebuild"))], "{h:?}");
    }

    /// A class the entry makes (`new Worker()`) is not followed by the lookup, though the walk runs its constructor: for a
    /// file the entry imports, both are offered.
    #[test]
    fn a_key_site_moved_into_a_class_the_entry_makes_offers_both() {
        let worker = "import * as q from \"bullish\";\nexport class Worker {\n  constructor() {\n    \
                      q.process(\"rebuild\", (job: string) => job);\n  }\n}\n";
        let main = "import { Worker } from \"./worker\";\nexport function main(): void {\n  void new Worker();\n}\n";
        let h = health(&[("jobs/worker.ts", worker), ("jobs/main.ts", main)], "jobs/main.ts#main", "old.ts:rebuild");
        assert!(h.candidates.iter().any(|c| c.entry == "jobs/main.ts#main"), "{h:?}");
    }

    /// Not alone when the entry never calls the function that registers it, in its own file or one it imports.
    #[test]
    fn a_key_site_moved_beside_an_entry_that_never_calls_it_names_its_registering_function() {
        let digest = "import * as q from \"bullish\";\nexport function start(): void {\n  q.process(\"rebuild\", (job: string) => job);\n}\n\
                      export function main(): void {}\n";
        let h = health(&[("jobs/digest.ts", digest)], "jobs/digest.ts#main", "old.ts:rebuild");
        let both = [("jobs/digest.ts#main", Some("jobs/digest.ts:rebuild")), ("jobs/digest.ts#start", Some("jobs/digest.ts:rebuild"))];
        assert_eq!(sites(&h), both, "{h:?}");
        let main = "import { start } from \"./digest\";\nexport function main(): void {\n  void start;\n}\n";
        let h = health(&[("jobs/digest.ts", digest), ("jobs/main.ts", main)], "jobs/main.ts#main", "old.ts:rebuild");
        let both = [("jobs/digest.ts#start", Some("jobs/digest.ts:rebuild")), ("jobs/main.ts#main", Some("jobs/digest.ts:rebuild"))];
        assert_eq!(sites(&h), both, "{h:?}");
    }

    /// A call entry point runs only its handler argument (Rule 6.15): a function in another
    /// argument, however deep, is no site, and the key is the handler's.
    #[test]
    fn an_entry_points_other_arguments_hand_no_site() {
        let catalog = crate::builtin_catalog().with(
            Catalog::parse(
                "[[entry_point]]\nform = \"call\"\nmodule = \"@acme/jobs\"\nfunction = \"registerAfter\"\nhandler = 2\nactor = \"Queue\"\n",
            )
            .unwrap(),
        );
        let given = |before: &str, site: &str| {
            let text = format!(
                "import {{ registerAfter }} from \"@acme/jobs\";\nfunction wrap(f: () => number) {{ return f; }}\nexport function main(): void {{\n  \
                 registerAfter(\n    \"daily\",\n    {before},\n    () => 2,\n  );\n}}\n"
            );
            health_with(&[("jobs.ts", &text)], &catalog, "jobs.ts#main", site, None)
        };
        for before in ["() => 1", "wrap(() => 1)"] {
            let broken = given(before, "jobs.ts:6");
            assert_eq!(broken.problem, Some("no function is made at jobs.ts:6".into()), "{before}: {broken:?}");
            assert_eq!(sites(&broken), [("jobs.ts#main", Some("jobs.ts:daily"))], "{before}: {broken:?}");
            let job = given(before, "jobs.ts:7");
            assert_eq!((job.problem.as_deref(), job.key_site.as_deref()), (None, Some("jobs.ts:daily")), "{before}: {job:?}");
        }
        // A keyed call inside another argument names no site by its key either.
        let inner = given("wrap(\"inner\", () => 1)", "jobs.ts:inner");
        assert!(inner.problem.is_some(), "{inner:?}");
    }

    /// A call entry point on a typed parameter (`jobs: Jobs`) is named by its type, as discovery and
    /// the walk name it: only its handler is a site.
    #[test]
    fn an_entry_point_on_a_typed_parameter_runs_only_its_handler() {
        let catalog = crate::builtin_catalog().with(
            Catalog::parse(
                "[[entry_point]]\nform = \"call\"\nmodule = \"@acme/jobs\"\nfunction = \"Jobs.registerAfter\"\nhandler = 2\nactor = \"Queue\"\n",
            )
            .unwrap(),
        );
        let text = "import type { Jobs } from \"@acme/jobs\";\nexport function main(jobs: Jobs): void {\n  jobs.registerAfter(\n    \
                    \"daily\",\n    () => 1,\n    () => 2,\n  );\n}\n";
        let before = health_with(&[("jobs.ts", text)], &catalog, "jobs.ts#main", "jobs.ts:5", None);
        assert_eq!(before.problem, Some("no function is made at jobs.ts:5".into()), "{before:?}");
        let job = health_with(&[("jobs.ts", text)], &catalog, "jobs.ts#main", "jobs.ts:6", None);
        assert_eq!((job.problem.as_deref(), job.key_site.as_deref()), (None, Some("jobs.ts:daily")), "{job:?}");
    }

    /// A JSX handler read from a parameter or prop, as a member too (`actions.remove`), is the
    /// renderer's: the walk finds nothing, whatever the component makes under that name.
    #[test]
    fn a_jsx_handler_rooted_in_a_prop_is_not_found() {
        let text = "export function Row({ actions }) {\n  const handlers = { remove: () => 1 };\n  \
                    return <button onClick={actions.remove} />;\n}\n";
        let h = health_of(&[("Row.tsx", text)], "Row.tsx#Row", "Row.tsx:remove", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
        let through = text.replace("actions.remove", "actions.get().remove");
        let h = health_of(&[("Row.tsx", &through)], "Row.tsx#Row", "Row.tsx:remove", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
        let own = text.replace("actions.remove", "handlers.remove");
        let h = health_of(&[("Row.tsx", &own)], "Row.tsx#Row", "Row.tsx:remove", Some("Click"));
        assert_eq!(h.problem, None, "{h:?}");
    }

    /// A DOM event handed a name the component binds to data, in its body or a block, is that
    /// data to the walk, whatever the file makes under the name: discovery skips it, so it is broken.
    #[test]
    fn a_dom_event_site_on_a_local_bound_to_data_is_broken() {
        let text = "function save() {}\nexport function Row(props) {\n  const save = props.onSave;\n  \
                    return <button onClick={save} />;\n}\n";
        let h = health_of(&[("Row.tsx", text)], "Row.tsx#Row", "Row.tsx:save", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
        let block = "function save() {}\nexport function Row(props) {\n  {\n    const save = props.onSave;\n    \
                     return <button onClick={save} />;\n  }\n}\n";
        let h = health_of(&[("Row.tsx", block)], "Row.tsx#Row", "Row.tsx:save", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
        // Bound to a function there, or not bound at all, it still finds the file's.
        let made = text.replace("props.onSave", "() => 1");
        let h = health_of(&[("Row.tsx", &made)], "Row.tsx#Row", "Row.tsx:save", Some("Click"));
        assert_eq!(h.problem, None, "{h:?}");
        let free = text.replace("const save = props.onSave;", "");
        let h = health_of(&[("Row.tsx", &free)], "Row.tsx#Row", "Row.tsx:save", Some("Click"));
        assert_eq!(h.problem, None, "{h:?}");
        // So in a function the component makes, which binds the name in its own body.
        let nested = "function save() {}\nexport function Row(props) {\n  const cell = () => {\n    const save = props.onSave;\n    \
                      return <button onClick={save} />;\n  };\n  return cell();\n}\n";
        let h = health_of(&[("Row.tsx", nested)], "Row.tsx#Row", "Row.tsx:save", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
    }

    /// An object's key names the last of a member path (`handlers.remove`), as the walk reads it,
    /// but no bare name: `onClick={remove}` or `queue.process("digest", remove)` is unbound there,
    /// as discovery reads it (suggest.rs `an_object_key_names_a_member_path_handler_only`).
    #[test]
    fn an_object_key_names_a_member_path_handler_only() {
        let row = |handed: &str| {
            format!(
                "export function Row() {{\n  const handlers = {{ remove: () => \"removed\" }};\n  return <button onClick={{{handed}}} />;\n}}\n"
            )
        };
        let h = health_of(&[("Row.tsx", &row("handlers.remove"))], "Row.tsx#Row", "Row.tsx:remove", Some("Click"));
        assert_eq!(h.problem, None, "{h:?}");
        let h = health_of(&[("Row.tsx", &row("remove"))], "Row.tsx#Row", "Row.tsx:remove", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
        let keyed = |handed: &str| {
            format!(
                "import * as queue from \"bullish\";\nexport function main(): void {{\n  \
                 const handlers = {{ remove: (job: string) => job }};\n  queue.process(\"digest\", {handed});\n}}\n"
            )
        };
        let h = health(&[("main.ts", &keyed("handlers.remove"))], "main.ts#main", "main.ts:digest");
        assert_eq!(h.problem, None, "{h:?}");
        let h = health(&[("main.ts", &keyed("remove"))], "main.ts#main", "main.ts:digest");
        assert!(h.problem.is_some(), "{h:?}");
    }

    /// A broken site with an event is offered only props of that name and event, never a call
    /// key of the same text.
    #[test]
    fn a_broken_event_site_is_offered_only_props() {
        let toolbar = "export function Toolbar() {\n  const other = () => 1;\n  return <button onClick={other}>x</button>;\n}\n";
        let jobs =
            "import * as queue from \"bullish\";\nexport function main(): void {\n  queue.process(\"save\", (job: string) => job);\n}\n";
        let menu = "export function Menu() {\n  const save = () => 1;\n  return <button onClick={save}>x</button>;\n}\n";
        let files = [("Toolbar.tsx", toolbar), ("jobs.ts", jobs)];
        let h = health_of(&files, "Toolbar.tsx#Toolbar", "Toolbar.tsx:save", Some("Click"));
        assert!(h.problem.is_some() && h.candidates.is_empty(), "{h:?}");
        let files = [("Toolbar.tsx", toolbar), ("jobs.ts", jobs), ("Menu.tsx", menu)];
        let h = health_of(&files, "Toolbar.tsx#Toolbar", "Toolbar.tsx:save", Some("Click"));
        assert_eq!(sites(&h), [("Menu.tsx#Menu", Some("Menu.tsx:save"))], "{h:?}");
        let h = health_of(&files, "Toolbar.tsx#Toolbar", "Toolbar.tsx:save", Some("MouseDown"));
        assert!(h.candidates.is_empty(), "{h:?}");
    }

    /// A function moved to another file with a site that does not carry: its own sites there are
    /// offered (props for an event, else the functions it makes), never the function without one.
    #[test]
    fn a_moved_function_is_offered_its_own_sites() {
        let toolbar = "export function Toolbar() {\n  const save = () => 1;\n  return <button onClick={save}>x</button>;\n}\n";
        let h = health_of(&[("ui/Toolbar.tsx", toolbar)], "Toolbar.tsx#Toolbar", "Toolbar.tsx:3", Some("Click"));
        assert_eq!(sites(&h), [("ui/Toolbar.tsx#Toolbar", Some("ui/Toolbar.tsx:save"))], "{h:?}");
        let jobs = "import * as q from \"bullish\";\nexport function main(): void {\n  q.later((job: string) => job);\n}\n";
        let h = health(&[("jobs/main.ts", jobs)], "main.ts#main", "main.ts:9");
        assert_eq!(sites(&h), [("jobs/main.ts#main", Some("jobs/main.ts:3"))], "{h:?}");
        let h = health(&[("jobs/main.ts", jobs)], "main.ts#main", "main.ts:gone");
        assert_eq!(sites(&h), [("jobs/main.ts#main", Some("jobs/main.ts:3"))], "{h:?}");
    }

    /// A method renamed while its site stayed: the site goes with the class's one method when it
    /// still finds a function there, else that method's own sites are offered, never none.
    #[test]
    fn a_renamed_method_keeps_a_site_that_still_finds_it() {
        let text = "import * as q from \"bullish\";\nexport class Worker {\n  init(): void {\n    \
                    q.process(\"digest\", (job: string) => job);\n    q.process(\"mail\", (job: string) => job);\n  }\n}\n";
        let h = health(&[("worker.ts", text)], "worker.ts#Worker.setup", "worker.ts:digest");
        assert_eq!(sites(&h), [("worker.ts#Worker.init", Some("worker.ts:digest"))], "{h:?}");
        let h = health(&[("worker.ts", text)], "worker.ts#Worker.setup", "worker.ts:4");
        assert_eq!(sites(&h), [("worker.ts#Worker.init", Some("worker.ts:4"))], "{h:?}");
        let h = health(&[("worker.ts", text)], "worker.ts#Worker.setup", "worker.ts:gone");
        assert_eq!(
            sites(&h),
            [("worker.ts#Worker.init", Some("worker.ts:digest")), ("worker.ts#Worker.init", Some("worker.ts:mail"))],
            "{h:?}"
        );
    }

    /// A renamed method's line site with an event goes with it only for an inline handler on that
    /// line: a named one is found by its name, which is offered instead.
    #[test]
    fn a_renamed_method_keeps_a_line_event_site_only_for_an_inline_handler() {
        let text = "export class Panel {\n  render() {\n    const save = () => 1;\n    \
                    return <button onClick={save}>x</button>;\n  }\n}\n";
        let h = health_of(&[("Panel.tsx", text)], "Panel.tsx#Panel.draw", "Panel.tsx:4", Some("Click"));
        assert_eq!(sites(&h), [("Panel.tsx#Panel.render", Some("Panel.tsx:save"))], "{h:?}");
        let inline = text.replace("onClick={save}", "onClick={() => 2}");
        let h = health_of(&[("Panel.tsx", &inline)], "Panel.tsx#Panel.draw", "Panel.tsx:4", Some("Click"));
        assert_eq!(sites(&h), [("Panel.tsx#Panel.render", Some("Panel.tsx:4"))], "{h:?}");
    }

    /// A function declared by name inside the entry is made on its line, as the walk hoists it: a
    /// line site there is kept, and a lost one is offered it.
    #[test]
    fn a_nested_function_declaration_is_made_on_its_line() {
        let text = "import * as queue from \"bullish\";\nexport function main(): void {\n  function handler(job: string) {\n    \
                    return job;\n  }\n  queue.process(\"digest\", handler);\n}\n";
        let h = health(&[("main.ts", text)], "main.ts#main", "main.ts:3");
        assert_eq!(h.problem, None, "{h:?}");
        let lost = health(&[("main.ts", text)], "main.ts#main", "main.ts:40");
        assert_eq!(sites(&lost), [("main.ts#main", Some("main.ts:3"))], "{lost:?}");
        let arrow = text
            .replace("export function main(): void {", "export const main = (): void => {")
            .replace("handler);\n}\n", "handler);\n};\n");
        let h = health(&[("main.ts", &arrow)], "main.ts#main", "main.ts:3");
        assert_eq!(h.problem, None, "{h:?}");
        // At the top level a declaration is made in no function: the walk hoists bodies, not the module.
        let top = "export function handler(job: string) {\n  return job;\n}\n";
        let h = health(&[("main.ts", top)], "main.ts#handler", "main.ts:1");
        assert!(h.problem.is_some(), "{h:?}");
        // The walk hoists only a body's own declarations: one in a block is never made.
        let block = "export function main(): void {\n  {\n    function handler(job: string) {\n      return job;\n    }\n  }\n}\n";
        let h = health(&[("main.ts", block)], "main.ts#main", "main.ts:3");
        assert!(h.problem.is_some(), "{h:?}");
    }

    /// A call entry point on a local with a written type (`const jobs: Jobs`), in the body or a
    /// block, is named by its type, as discovery names it: only its handler is a site.
    #[test]
    fn an_entry_point_on_a_typed_local_runs_only_its_handler() {
        let catalog = crate::builtin_catalog().with(
            Catalog::parse(
                "[[entry_point]]\nform = \"call\"\nmodule = \"@acme/jobs\"\nfunction = \"Jobs.registerAfter\"\nhandler = 2\nactor = \"Queue\"\n",
            )
            .unwrap(),
        );
        let body = "import type { Jobs } from \"@acme/jobs\";\ndeclare function makeJobs(): Jobs;\nexport function main(): void {\n  \
                    const jobs: Jobs = makeJobs();\n  jobs.registerAfter(\n    \"daily\",\n    () => 1,\n    () => 2,\n  );\n}\n";
        let block = body.replace("  const jobs: Jobs = makeJobs();\n  jobs", "  {\n  const jobs: Jobs = makeJobs();\n  jobs");
        let block = block.replace("  );\n}\n", "  );\n  }\n}\n");
        for (text, before, job) in [(body, "jobs.ts:7", "jobs.ts:8"), (block.as_str(), "jobs.ts:8", "jobs.ts:9")] {
            let h = health_with(&[("jobs.ts", text)], &catalog, "jobs.ts#main", before, None);
            assert_eq!(h.problem, Some(format!("no function is made at {before}")), "{text}: {h:?}");
            assert_eq!(sites(&h), [("jobs.ts#main", Some("jobs.ts:daily"))], "{text}: {h:?}");
            let h = health_with(&[("jobs.ts", text)], &catalog, "jobs.ts#main", job, None);
            assert_eq!((h.problem.as_deref(), h.key_site.as_deref()), (None, Some("jobs.ts:daily")), "{text}: {h:?}");
        }
    }

    /// A repeatable add on a client the lookup cannot name (a helper's parameter, named by its
    /// callers) leaves a missing `<queue>:schedule` key unsettled, not broken; a file whose
    /// repeatable adds are all named, or that has none, still is (Rule 6.17, 6.18).
    #[test]
    fn a_schedule_on_a_client_the_lookup_cannot_name_is_not_broken() {
        let main = |every: &str, own: &str| {
            format!(
                "import {{ Queue }} from \"bullmq\";\nfunction every(q: Queue) {{\n  return q.add(\"tick\", {{}}, {every});\n}}\n\
                 export async function main() {{\n  await every(new Queue(\"alpha\"));\n{own}}}\n"
            )
        };
        let helper = main("{ repeat: { every: 1000 } }", "");
        let h = health(&[("main.ts", &helper)], "main.ts#main", "main.ts:alpha:schedule");
        assert_eq!((h.problem.as_deref(), sites(&h)), (None, vec![]), "{h:?}");
        let gamma = "  await new Queue(\"gamma\").add(\"tick\", {}, { repeat: { every: 1000 } });\n";
        for text in [main("{}", ""), main("{}", gamma)] {
            let h = health(&[("main.ts", &text)], "main.ts#main", "main.ts:alpha:schedule");
            assert_eq!(h.problem.as_deref(), Some("nothing in main.ts is handed by alpha:schedule"), "{text}: {h:?}");
        }
    }

    /// A local bound to a function the component or file makes (`const onClick = save`) is that
    /// function, as the walk reads the local's closure: its DOM event site is found. A local bound
    /// to a parameter, or rebound to data, is still data (Rule 6.17).
    #[test]
    fn a_dom_event_site_on_an_alias_of_a_made_function_is_found() {
        let comp = |body: &str| {
            format!("function save() {{}}\nexport function Comp(props) {{\n{body}  return <button onClick={{onClick}} />;\n}}\n")
        };
        for body in ["  const onClick = save;\n", "  const local = () => 1;\n  const onClick = local;\n"] {
            let h = health_of(&[("Comp.tsx", &comp(body))], "Comp.tsx#Comp", "Comp.tsx:onClick", Some("Click"));
            assert_eq!(h.problem, None, "{body}: {h:?}");
        }
        for body in ["  const onClick = props;\n", "  let onClick = save;\n  onClick = null;\n"] {
            let h = health_of(&[("Comp.tsx", &comp(body))], "Comp.tsx#Comp", "Comp.tsx:onClick", Some("Click"));
            assert!(h.problem.is_some(), "{body}: {h:?}");
        }
    }

    /// A rendered component's handler read from its props (`onClick={onSave}`) may hold a function its
    /// renderer hands it (`<Child onSave={save} />`), which the walk runs and a lookup cannot name: unsettled,
    /// not broken. The entry's own props are what its actor gives, which the walk finds nothing in (Rule 6.17).
    #[test]
    fn a_rendered_components_prop_handler_is_unsettled() {
        let app = "import { Child } from \"./Child\";\nfunction save() {}\nexport function App() {\n  \
                   return <Child onSave={save} actions={{ remove: save }} />;\n}\n";
        let child = "export function Child({ onSave, actions }) {\n  \
                     return <div><a onClick={onSave} /><b onClick={actions.remove} /></div>;\n}\n";
        let files = [("App.tsx", app), ("Child.tsx", child)];
        for site in ["Child.tsx:onSave", "Child.tsx:remove"] {
            let h = health_of(&files, "App.tsx#App", site, Some("Click"));
            assert_eq!(h.problem, None, "{site}: {h:?}");
            let h = health_of(&files, "Child.tsx#Child", site, Some("Click"));
            assert!(h.problem.is_some(), "{site}: {h:?}");
        }
        // Another event's prop is not that site's.
        let h = health_of(&files, "App.tsx#App", "Child.tsx:onSave", Some("Change"));
        assert!(h.problem.is_some(), "{h:?}");
    }

    /// An alias a block makes of a function (`if (ready) { const onClick = save; … }`) is that function, as in the
    /// body: the file's, the component's, or one the block made before it. An alias of a block's data is data (Rule 6.17).
    #[test]
    fn a_dom_event_site_on_an_alias_in_a_block_is_found() {
        let comp = |body: &str| {
            format!(
                "function save() {{}}\nexport function Comp(props) {{\n  const local = () => 1;\n  if (props.ready) {{\n{body}    \
                 return <button onClick={{onClick}} />;\n  }}\n}}\n"
            )
        };
        for body in ["    const onClick = save;\n", "    const onClick = local;\n", "    const own = () => 2;\n    const onClick = own;\n"]
        {
            let h = health_of(&[("Comp.tsx", &comp(body))], "Comp.tsx#Comp", "Comp.tsx:onClick", Some("Click"));
            assert_eq!(h.problem, None, "{body}: {h:?}");
        }
        for body in ["    const save = props.x;\n    const onClick = save;\n", "    const onClick = props;\n"] {
            let h = health_of(&[("Comp.tsx", &comp(body))], "Comp.tsx#Comp", "Comp.tsx:onClick", Some("Click"));
            assert!(h.problem.is_some(), "{body}: {h:?}");
        }
    }

    /// An alias made after its function's name was rebound to data is that data, as the walk reads
    /// the name by then; one made before the rebinding is still the function (Rule 6.17).
    #[test]
    fn an_alias_of_a_name_rebound_to_data_is_data() {
        let comp = |body: &str| {
            format!("function save() {{}}\nexport function Comp(props) {{\n{body}  return <button onClick={{onClick}} />;\n}}\n")
        };
        for body in
            ["  let local = () => 1;\n  local = undefined;\n  const onClick = local;\n", "  save = undefined;\n  const onClick = save;\n"]
        {
            let h = health_of(&[("Comp.tsx", &comp(body))], "Comp.tsx#Comp", "Comp.tsx:onClick", Some("Click"));
            assert!(h.problem.is_some(), "{body}: {h:?}");
        }
        let before = "  let local = () => 1;\n  const onClick = local;\n  local = undefined;\n";
        let h = health_of(&[("Comp.tsx", &comp(before))], "Comp.tsx#Comp", "Comp.tsx:onClick", Some("Click"));
        assert_eq!(h.problem, None, "{h:?}");
    }

    /// React's `useCallback` of a function written in the attribute is that function, made on its
    /// line, as the walk reads the hook: by the name the file imports it under, or through React's
    /// default import. A local of the name hides the import (Rule 6.17).
    #[test]
    fn a_line_site_on_an_inline_use_callback_is_found() {
        let comp = |import: &str, hook: &str, local: &str| {
            format!("{import}\nexport function Comp() {{\n{local}  return <button onClick={{{hook}(() => fetch(\"/x\"), [])}} />;\n}}\n")
        };
        for (import, hook) in [
            ("import { useCallback } from \"react\";", "useCallback"),
            ("import { useCallback as useCb } from \"react\";", "useCb"),
            ("import React from \"react\";", "React.useCallback"),
        ] {
            let text = comp(import, hook, "");
            let h = health_of(&[("Comp.tsx", &text)], "Comp.tsx#Comp", "Comp.tsx:3", Some("Click"));
            assert_eq!(h.problem, None, "{text}: {h:?}");
        }
        let hidden = comp("import { useCallback } from \"react\";", "useCallback", "  const useCallback = (f, d) => d;\n");
        let h = health_of(&[("Comp.tsx", &hidden)], "Comp.tsx#Comp", "Comp.tsx:4", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
    }

    /// The walk collects a site's handler in every component the entry renders (`flow::eval_jsx`):
    /// a site in a rendered component's file is found, named or by its line. One no render from the
    /// entry reaches is broken, unless the entry renders a component the lookup cannot name (Rule 6.17).
    #[test]
    fn an_event_site_in_a_rendered_component_is_found() {
        let app = "import { Child } from \"./Child\";\nexport function App() {\n  return <main><Child /></main>;\n}\n";
        let child = "function save() {}\nexport function Child() {\n  return <div><a onClick={save} /><b onClick={() => 1} /></div>;\n}\n\
                     export function Other() {\n  return <i onClick={() => 2} />;\n}\n";
        let files = [("App.tsx", app), ("Child.tsx", child)];
        for site in ["Child.tsx:save", "Child.tsx:3"] {
            let h = health_of(&files, "App.tsx#App", site, Some("Click"));
            assert_eq!(h.problem, None, "{site}: {h:?}");
        }
        // Another component of that file, which App does not render.
        let h = health_of(&files, "App.tsx#App", "Child.tsx:6", Some("Click"));
        assert_eq!(h.problem.as_deref(), Some("no Click handler is at Child.tsx:6"), "{h:?}");
        assert_eq!(sites(&h), [("App.tsx#App", Some("Child.tsx:3")), ("App.tsx#App", Some("Child.tsx:save"))], "{h:?}");
        // A component App renders through a prop may be any: the miss is unsettled.
        let held = "export function App(props) {\n  const Shown = props.as;\n  return <Shown />;\n}\n";
        let h = health_of(&[("App.tsx", held), ("Child.tsx", child)], "App.tsx#App", "Child.tsx:6", Some("Click"));
        assert_eq!(h.problem, None, "{h:?}");
    }

    /// So does a function called through a namespace import (`views.renderButton()`), which `Workspace::resolve`
    /// follows; a parameter of the root's name is not it. One handed through it (`items.map(views.renderRow)`) the
    /// walk does not run, and the check agrees.
    #[test]
    fn an_event_site_in_a_function_called_through_a_namespace_is_found() {
        let app = "import * as views from \"./views\";\nexport function App(items: string[]) {\n  \
                   return <main>{views.renderButton()}{items.map(views.renderRow)}</main>;\n}\n\
                   export function Shadowed(views: { renderButton(): unknown }) {\n  return <main>{views.renderButton()}</main>;\n}\n";
        let views = "function save() {}\nexport function renderButton() {\n  return <button onClick={save}>Save</button>;\n}\n\
                     export function renderRow(item: string) {\n  return <li onClick={() => item}>{item}</li>;\n}\n";
        let files = [("App.tsx", app), ("views.tsx", views)];
        let h = health_of(&files, "App.tsx#App", "views.tsx:save", Some("Click"));
        assert_eq!(h.problem, None, "{h:?}");
        let h = health_of(&files, "App.tsx#App", "views.tsx:6", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
        let h = health_of(&files, "App.tsx#Shadowed", "views.tsx:save", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
        // And the walk finds each.
        let sources =
            workspace::Sources::from_files(Path::new("/src"), files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
        for (site, found) in [("views.tsx:save", true), ("views.tsx:6", false)] {
            let e = Entry {
                entry: "App.tsx#App".into(),
                actor: "User".into(),
                event: Some("Click".into()),
                site: Some(site.into()),
                language: None,
            };
            let walked =
                crate::analyze_sources(&sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function));
            assert_eq!(walked.is_ok(), found, "{site}");
        }
    }

    /// A call through a local the lookup cannot follow, an object it makes (`const helpers = { renderButton }`) or a module
    /// it imports (`const views = await import("./views")`), may reach a site the walk finds: a miss there is unsettled.
    /// A call through a plain local holding data still reaches nothing.
    #[test]
    fn an_event_site_behind_a_local_object_or_module_is_unsettled() {
        let views = "function save() {}\nexport function renderButton() {\n  return <button onClick={save}>Save</button>;\n}\n";
        for local in ["const helpers = { renderButton };", "const helpers = await import(\"./views\");"] {
            let app = format!(
                "import {{ renderButton }} from \"./views\";\nexport async function App() {{\n  {local}\n  \
                 return <main>{{helpers.renderButton()}}</main>;\n}}\n"
            );
            let h = health_of(&[("App.tsx", &app), ("views.tsx", views)], "App.tsx#App", "views.tsx:save", Some("Click"));
            assert_eq!(h.problem, None, "{local}: {h:?}");
        }
        // Bound at the file's top level too.
        let app = "import { renderButton } from \"./views\";\nconst helpers = { renderButton };\nexport function App() {\n  \
                   return <main>{helpers.renderButton()}</main>;\n}\n";
        let h = health_of(&[("App.tsx", app), ("views.tsx", views)], "App.tsx#App", "views.tsx:save", Some("Click"));
        assert_eq!(h.problem, None, "top level: {h:?}");
        let app = "export function App() {\n  const helpers = [1];\n  return <main>{helpers.join()}</main>;\n}\n";
        let h = health_of(&[("App.tsx", app), ("views.tsx", views)], "App.tsx#App", "views.tsx:save", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
    }

    /// And a method of the entry's own class called through `this` (`this.renderButton()`, a private `this.#renderButton()`
    /// too), which the walk follows to the class's method; the walk agrees.
    #[test]
    fn an_event_site_in_a_method_called_through_this_is_found() {
        for method in ["renderButton", "#renderButton"] {
            let app = format!(
                "function save() {{}}\nexport class App {{\n  render() {{\n    return <main>{{this.{method}()}}</main>;\n  }}\n  \
                 {method}() {{\n    return <button onClick={{save}}>Save</button>;\n  }}\n}}\n"
            );
            let files = [("App.tsx", app.as_str())];
            let h = health_of(&files, "App.tsx#App.render", "App.tsx:save", Some("Click"));
            assert_eq!(h.problem, None, "{method}: {h:?}");
            let sources = workspace::Sources::from_files(Path::new("/src"), vec![("App.tsx".to_owned(), app.clone())]);
            let e = Entry {
                entry: "App.tsx#App.render".into(),
                actor: "User".into(),
                event: Some("Click".into()),
                site: Some("App.tsx:save".into()),
                language: None,
            };
            let walked =
                crate::analyze_sources(&sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function));
            assert!(walked.is_ok(), "{method}: the walk finds it");
        }
    }

    /// An inline handler behind a type-only wrapper (`(() => …) as () => void`) is found by its line, as the walk reads
    /// it; one a call returns (`onClick={makeHandler()}`) may be a function only a walk sees: unsettled, never broken.
    #[test]
    fn a_wrapped_or_called_inline_handler_is_not_broken() {
        let app = "function makeHandler() {\n  return () => fetch(\"/made\");\n}\nexport function App() {\n  return <main>\n    \
                   <button onClick={(() => fetch(\"/save\")) as () => void}>Save</button>\n    \
                   <button onClick={makeHandler()}>Made</button>\n  </main>;\n}\n";
        let files = [("App.tsx", app)];
        let sources =
            workspace::Sources::from_files(Path::new("/src"), files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
        for site in ["App.tsx:6", "App.tsx:7"] {
            let h = health_of(&files, "App.tsx#App", site, Some("Click"));
            assert_eq!(h.problem, None, "{site}: {h:?}");
            let e = Entry {
                entry: "App.tsx#App".into(),
                actor: "User".into(),
                event: Some("Click".into()),
                site: Some(site.into()),
                language: None,
            };
            let walked =
                crate::analyze_sources(&sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function));
            assert!(walked.is_ok(), "{site}: the walk finds it");
        }
        // A line with no handler stays broken.
        let h = health_of(&files, "App.tsx#App", "App.tsx:5", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
    }

    /// A choice or a sequence (`onClick={(track(), save)}`, `onClick={ready ? save : undefined}`) hands what the walk works
    /// out of it, which a lookup cannot know: a line site there is unsettled, never broken.
    #[test]
    fn a_chosen_or_sequenced_handler_is_not_broken() {
        let app = "export function App({ ready }: { ready: boolean }) {\n  const save = () => fetch(\"/save\");\n  \
                   const track = () => 1;\n  return <main>\n    <button onClick={(track(), save)}>Save</button>\n    \
                   <button onClick={ready ? save : undefined}>Maybe</button>\n  </main>;\n}\n";
        let files = [("App.tsx", app)];
        for site in ["App.tsx:5", "App.tsx:6"] {
            let h = health_of(&files, "App.tsx#App", site, Some("Click"));
            assert_eq!(h.problem, None, "{site}: {h:?}");
        }
        // A line with no handler stays broken.
        let h = health_of(&files, "App.tsx#App", "App.tsx:4", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
    }

    /// A handler name behind a type-only wrapper (`onClick={save as Handler}`) is found by the attribute's line, as the
    /// walk names it (`flow::handler_name` strips parentheses only), not by the name.
    #[test]
    fn a_wrapped_handler_name_is_found_by_its_line() {
        let app = "export function App() {\n  const save = () => fetch(\"/save\");\n  const handlers = { remove: () => fetch(\"/remove\") };\n  \
                   return <main>\n    <button onClick={save as () => void}>Save</button>\n    \
                   <button onClick={handlers.remove!}>Remove</button>\n  </main>;\n}\n";
        let files = [("App.tsx", app)];
        let sources =
            workspace::Sources::from_files(Path::new("/src"), files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
        let walk = |site: &str| {
            let e = Entry {
                entry: "App.tsx#App".into(),
                actor: "User".into(),
                event: Some("Click".into()),
                site: Some(site.into()),
                language: None,
            };
            crate::analyze_sources(&sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function)).is_ok()
        };
        for site in ["App.tsx:5", "App.tsx:6"] {
            let h = health_of(&files, "App.tsx#App", site, Some("Click"));
            assert_eq!(h.problem, None, "{site}: {h:?}");
            assert!(walk(site), "{site}: the walk finds it");
        }
        for site in ["App.tsx:save", "App.tsx:remove"] {
            let h = health_of(&files, "App.tsx#App", site, Some("Click"));
            assert!(h.problem.is_some(), "{site}: {h:?}");
            assert!(!walk(site), "{site}: nor does the walk");
        }
    }

    /// So does a workspace function called through a local alias (`const render = renderButton; render()`), as the
    /// walk calls what the name holds; the walk agrees.
    #[test]
    fn an_event_site_in_a_function_called_through_an_alias_is_found() {
        let app = "function save() {}\nfunction renderButton() {\n  return <button onClick={save}>Save</button>;\n}\n\
                   export function App() {\n  const render = renderButton;\n  return <main>{render()}</main>;\n}\n";
        let files = [("App.tsx", app)];
        let h = health_of(&files, "App.tsx#App", "App.tsx:save", Some("Click"));
        assert_eq!(h.problem, None, "{h:?}");
        // Nor through an alias of an alias (`const second = first`).
        let chained = "function save() {}\nfunction renderButton() {\n  return <button onClick={save}>Save</button>;\n}\n\
                       export function App() {\n  const first = renderButton;\n  const second = first;\n  return <main>{second()}</main>;\n}\n";
        let h = health_of(&[("App.tsx", chained)], "App.tsx#App", "App.tsx:save", Some("Click"));
        assert_eq!(h.problem, None, "{h:?}");
        let chained_sources = workspace::Sources::from_files(Path::new("/src"), vec![("App.tsx".to_owned(), chained.to_owned())]);
        let e = Entry {
            entry: "App.tsx#App".into(),
            actor: "User".into(),
            event: Some("Click".into()),
            site: Some("App.tsx:save".into()),
            language: None,
        };
        let walked =
            crate::analyze_sources(&chained_sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function));
        assert!(walked.is_ok(), "the walk finds it through both");
        // A parameter of the alias's name in a function it makes is not the alias (`items.map((render) => render())`).
        let shadowed = "function save() {}\nfunction renderButton() {\n  return <button onClick={save}>Save</button>;\n}\n\
                        export function App({ items }) {\n  const render = renderButton;\n  return <main>{items.map((render) => render())}</main>;\n}\n";
        let h = health_of(&[("App.tsx", shadowed)], "App.tsx#App", "App.tsx:save", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
        let sources = workspace::Sources::from_files(Path::new("/src"), vec![("App.tsx".to_owned(), shadowed.to_owned())]);
        let e = Entry {
            entry: "App.tsx#App".into(),
            actor: "User".into(),
            event: Some("Click".into()),
            site: Some("App.tsx:save".into()),
            language: None,
        };
        let walked =
            crate::analyze_sources(&sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function));
        assert!(walked.is_err(), "nor does the walk find it");
        let sources =
            workspace::Sources::from_files(Path::new("/src"), files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
        let e = Entry {
            entry: "App.tsx#App".into(),
            actor: "User".into(),
            event: Some("Click".into()),
            site: Some("App.tsx:save".into()),
            language: None,
        };
        let walked =
            crate::analyze_sources(&sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function));
        assert!(walked.is_ok(), "the walk finds it");
    }

    /// The walk collects a site's handler in a workspace function the entry calls, or hands to a
    /// call, by a name that resolves to it (`renderButton()`, `items.map(renderRow)`): such a site is
    /// found, in that file or another. One no call or render reaches stays broken (Rule 6.17).
    #[test]
    fn an_event_site_in_a_function_the_entry_calls_is_found() {
        let app = "import { renderRow } from \"./rows\";\nfunction save() {}\nfunction renderButton() {\n  \
                   return <button onClick={save}>Save</button>;\n}\nfunction unused() {\n  return <i onClick={() => 2} />;\n}\n\
                   export function App(items: string[]) {\n  return <main>{renderButton()}{items.map(renderRow)}</main>;\n}\n";
        let rows = "export function renderRow(item: string) {\n  return <li onClick={() => item}>{item}</li>;\n}\n";
        let files = [("App.tsx", app), ("rows.tsx", rows)];
        for site in ["App.tsx:save", "rows.tsx:2"] {
            let h = health_of(&files, "App.tsx#App", site, Some("Click"));
            assert_eq!(h.problem, None, "{site}: {h:?}");
        }
        // A named handler's line is no site, as the walk reads it: its name is offered, from the function it is in.
        let h = health_of(&files, "App.tsx#App", "App.tsx:4", Some("Click"));
        assert_eq!(h.problem.as_deref(), Some("no Click handler is at App.tsx:4"), "{h:?}");
        assert!(h.candidates.iter().any(|c| c.site.as_deref() == Some("App.tsx:save") && c.why == "Click in renderButton"), "{h:?}");
        let h = health_of(&files, "App.tsx#App", "App.tsx:7", Some("Click"));
        assert_eq!(h.problem.as_deref(), Some("no Click handler is at App.tsx:7"), "{h:?}");
        let h = health_of(&files, "App.tsx#App", "App.tsx:remove", Some("Click"));
        assert!(h.problem.is_some(), "{h:?}");
        // And the walk finds each.
        let sources =
            workspace::Sources::from_files(Path::new("/src"), files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
        for site in ["App.tsx:save", "rows.tsx:2"] {
            let e = Entry {
                entry: "App.tsx#App".into(),
                actor: "User".into(),
                event: Some("Click".into()),
                site: Some(site.into()),
                language: None,
            };
            crate::analyze_sources(&sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function))
                .unwrap_or_else(|e| panic!("{site}: {e}"));
        }
    }

    /// A function handed behind a type-only wrapper runs as one handed bare (`items.map(renderRow as …)`), as the walk reads it.
    #[test]
    fn an_event_site_in_a_function_handed_behind_a_cast_is_found() {
        let app = "import { renderRow } from \"./rows\";\nexport function App(items: string[]) {\n  \
                   return <main>{items.map(renderRow as (item: string) => JSX.Element)}</main>;\n}\n";
        let rows = "export function renderRow(item: string) {\n  return <li onClick={() => item}>{item}</li>;\n}\n";
        let files = [("App.tsx", app), ("rows.tsx", rows)];
        let h = health_of(&files, "App.tsx#App", "rows.tsx:2", Some("Click"));
        assert_eq!(h.problem, None, "{h:?}");
        let sources =
            workspace::Sources::from_files(Path::new("/src"), files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
        let e = Entry {
            entry: "App.tsx#App".into(),
            actor: "User".into(),
            event: Some("Click".into()),
            site: Some("rows.tsx:2".into()),
            language: None,
        };
        let walked =
            crate::analyze_sources(&sources, Path::new("/src"), &e, &crate::Options::new(crate::Tier::One, crate::Level::Function));
        assert!(walked.is_ok(), "the walk finds it: {:?}", walked.err());
    }
}
