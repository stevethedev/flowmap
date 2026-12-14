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
use oxc_ast::ast::{ArrowFunctionExpression, CallExpression, Expression, JSXAttribute, JSXAttributeValue, JSXExpression};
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
    let sources = workspace::Sources::load(src)?;
    let allocs: Vec<oxc_allocator::Allocator> = sources.texts.iter().map(|_| oxc_allocator::Allocator::default()).collect();
    let mut broken = Vec::new();
    let programs = workspace::parse(&sources, &allocs, &mut broken);
    let ws = Workspace::index(&sources, &programs, catalog);
    let places: Vec<Places> = ws.files.iter().zip(&programs).enumerate().map(|(i, (f, p))| Places::of(&ws, i, f, p)).collect();
    let lookup = Lookup { ws: &ws, places: &places };
    Ok(cases.iter().map(|(id, e)| lookup.health(id, e)).collect())
}

/// Where functions are made and handed in one file.
#[derive(Default)]
struct Places {
    /// By line: the function made there, the indexed function it is made in, and the key of
    /// the call it is handed to.
    made: BTreeMap<usize, (Option<String>, Option<String>)>,
    /// By key: the indexed functions a call with that key is made in.
    keys: BTreeMap<String, BTreeSet<String>>,
    /// Names and members a JSX attribute is given: `onClick={exportDrawing}`.
    jsx: BTreeSet<String>,
}

impl Places {
    fn of(ws: &Workspace<'_>, file: usize, f: &File<'_>, program: &oxc_ast::ast::Program<'_>) -> Self {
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
        let mut v = Visitor { text: f.text, spans, out: Self::default() };
        v.visit_program(program);
        // A DOM event is named by a function the file makes, not by a prop it was handed.
        let made = crate::suggest::made_fns(f, program);
        v.out.jsx.retain(|n| made.contains(n));
        // A repeatable job is found by `<queue>:schedule` in the function that adds it.
        for (start, queue) in crate::suggest::Schedules::of(ws, file, program) {
            let inside = v.inside(start).unwrap_or_default();
            v.out.keys.entry(format!("{queue}:schedule")).or_default().insert(inside);
        }
        v.out
    }
}

struct Visitor<'t> {
    text: &'t str,
    spans: Vec<(u32, u32, &'t str)>,
    out: Places,
}

impl Visitor<'_> {
    fn inside(&self, at: u32) -> Option<String> {
        self.spans.iter().find(|(a, b, _)| *a <= at && at < *b).map(|(_, _, n)| (*n).to_owned())
    }

    fn line(&self, at: u32) -> usize {
        self.text.get(..at as usize).map_or(1, |t| t.matches('\n').count() + 1)
    }

    /// A function made at `at`, when no call it is handed to has said so first.
    fn made(&mut self, at: u32, key: Option<String>) {
        let inside = self.inside(at);
        self.out.made.entry(self.line(at)).or_insert((inside, key));
    }
}

const fn is_fn(e: &Expression<'_>) -> bool {
    matches!(e, Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_))
}

impl<'a> Visit<'a> for Visitor<'_> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let key = call_key_in(self.text, it);
        // Any keyed call: the walk finds a site by key in any function made in the call,
        // `route({ url, handler })` included, and one a call is handed by name.
        if let Some(k) = &key {
            let inside = self.inside(it.span.start).unwrap_or_default();
            self.out.keys.entry(k.clone()).or_default().insert(inside);
        }
        for a in &it.arguments {
            if let Some(e) = a.as_expression().filter(|e| is_fn(e)) {
                self.made(e.span().start, key.clone());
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
                    self.out.jsx.insert(id.name.to_string());
                }
                // `handlers.remove` is named `remove`, as the walk names it.
                JSXExpression::StaticMemberExpression(m) => {
                    self.out.jsx.insert(m.property.name.to_string());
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
                Some((_, Some(k))) if p.and_then(|p| p.keys.get(k)).is_some_and(|ins| ins.len() == 1) => {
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
        let found = p.is_some_and(|p| p.keys.contains_key(at) || p.jsx.contains(at)) || self.ws.files.at(sf).fns.contains_key(at);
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
                site: key.filter(|k| p.keys.contains_key(*k) || p.jsx.contains(*k)).map(|k| format!("{}:{k}", f.rel)),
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
                Some(k) if p.keys.get(k).is_some_and(|ins| ins.len() == 1) => format!("{rel}:{k}"),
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
