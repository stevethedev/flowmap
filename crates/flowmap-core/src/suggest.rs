//! Use cases a project probably has, found by reading the code (spec: Rule 6.13). Nothing
//! is run, and nothing is analyzed yet: a suggestion is an entry the person can add to
//! `.flowmap/use-cases.toml` and then open.
//!
//! - A route registration, `x.route({ url, handler })` or `x.get("/path", …, handler)`, is a
//!   Client use case whose entry is the function that registers it and whose site is the
//!   route's key, which does not move when lines change (Rule 6.10).
//! - A queue stage, a `handle` or `process` method whose first parameter is a job, is a
//!   Queue use case.
//! - A stage event handler, `worker.on("filter:completed", handler)`, is a Queue use case
//!   whose site is the event's name: what runs when that stage's job ends.

use crate::workspace::{FnDef, Workspace};
use crate::{AnalyzeError, Entry, workspace};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// A key for `use-cases.toml`: letters, digits and `-`.
    pub id: String,
    pub title: String,
    pub entry: Entry,
    /// `file:line` of what was found, for sorting and for the person to look at.
    pub at: String,
}

impl Suggestion {
    /// The suggestion as a `use-cases.toml` table, its source folder `source` relative to
    /// the project.
    pub fn to_toml(&self, source: &str) -> String {
        let q = |s: &str| toml::Value::String(s.to_string()).to_string();
        let mut out = format!(
            "[{}]\ntitle = {}\nsource = {}\nentry = {}\nactor = {}\n",
            q(&self.id),
            q(&self.title),
            q(source),
            q(&self.entry.entry),
            q(&self.entry.actor)
        );
        if let Some(site) = &self.entry.site {
            out.push_str(&format!("site = {}\n", q(site)));
        }
        out
    }
}

const ROUTE_METHODS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "options", "all",
];

/// The use cases found under `src`, in file and line order.
pub fn suggest(src: &Path) -> Result<Vec<Suggestion>, AnalyzeError> {
    let sources = workspace::Sources::load(src)?;
    let allocs: Vec<oxc_allocator::Allocator> =
        sources.texts.iter().map(|_| Default::default()).collect();
    let mut broken = Vec::new();
    let programs = workspace::parse(&sources, &allocs, &mut broken);
    let catalog = crate::catalog::Catalog::builtin();
    let ws = Workspace::index(&sources, &programs, &catalog);
    Ok(find(&ws))
}

fn find(ws: &Workspace) -> Vec<Suggestion> {
    // By site: the innermost function that registers a route is its entry.
    let mut found: BTreeMap<(String, u32), (u32, Suggestion)> = BTreeMap::new();
    for f in ws.files.iter().filter(|f| !is_test(&f.rel)) {
        for (name, def) in &f.fns {
            let span = def_span(def);
            if let Some(s) = stage(f, name, def) {
                found.insert((f.rel.clone(), span.0), (span.1 - span.0, s));
            }
            let mut routes = Routes {
                file: f,
                out: Vec::new(),
            };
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
                let keep = found
                    .get(&(f.rel.clone(), start))
                    .is_none_or(|(s, _)| size < *s);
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
        || rel
            .split('/')
            .any(|d| matches!(d, "test" | "tests" | "__tests__" | "e2e" | "testing"))
}

fn def_span(def: &FnDef) -> (u32, u32) {
    match def {
        FnDef::Func(f) => (f.span.start, f.span.end),
        FnDef::Arrow(a) => (a.span.start, a.span.end),
    }
}

fn line(text: &str, start: u32) -> usize {
    text.get(..start as usize)
        .map_or(1, |t| t.matches('\n').count() + 1)
}

/// `Stage.handle(job)`: a method named handle or process whose first parameter is called
/// job or has a type whose name ends in Job.
fn stage(f: &workspace::File, name: &str, def: &FnDef) -> Option<Suggestion> {
    let (class, method) = name.rsplit_once('.')?;
    if !matches!(method, "handle" | "process") || class.contains('.') {
        return None;
    }
    let p = def.params().items.first()?;
    let named_job = matches!(&p.pattern, BindingPattern::BindingIdentifier(id) if id.name == "job");
    let typed_job = p.type_annotation.as_ref().is_some_and(|t| {
        let s = t.span;
        f.text
            .get(s.start as usize..s.end as usize)
            .is_some_and(|t| t.split('<').next().unwrap_or(t).trim_end().ends_with("Job"))
    });
    if !named_job && !typed_job {
        return None;
    }
    let start = def_span(def).0;
    Some(Suggestion {
        id: slug(class),
        title: class.to_string(),
        entry: Entry {
            entry: format!("{}#{name}", f.rel),
            actor: "Queue".into(),
            event: None,
            site: None,
        },
        at: format!("{}:{}", f.rel, line(f.text, start)),
    })
}

/// `create-enrichment-review` from `CreateEnrichmentReview`, `SUBMIT_ROUTE` or `/users/:id`.
fn slug(s: &str) -> String {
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
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "use-case".into()
    } else {
        out
    }
}

struct Routes<'f, 'a> {
    file: &'f workspace::File<'a>,
    /// Where the handler starts, a title, the route's key and the actor that calls it.
    out: Vec<(u32, String, String, &'static str)>,
}

impl Routes<'_, '_> {
    fn text(&self, e: &Expression) -> Option<String> {
        match e.without_parentheses() {
            Expression::StringLiteral(s) => s.value.as_str().map(str::to_string),
            Expression::Identifier(id) => Some(id.name.to_string()),
            Expression::StaticMemberExpression(m) => self
                .file
                .text
                .get(m.span.start as usize..m.span.end as usize)
                .map(str::to_string),
            _ => None,
        }
    }
}

fn function_start(e: &Expression) -> Option<u32> {
    match e.without_parentheses() {
        Expression::ArrowFunctionExpression(a) => Some(a.span.start),
        Expression::FunctionExpression(f) => Some(f.span.start),
        _ => None,
    }
}

impl<'a> Visit<'a> for Routes<'_, 'a> {
    fn visit_call_expression(&mut self, c: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(m) = &c.callee {
            let method = m.property.name.as_str();
            let args: Vec<&Expression> = c
                .arguments
                .iter()
                .filter_map(|a| a.as_expression())
                .collect();
            if method == "route"
                && let Some(Expression::ObjectExpression(o)) =
                    args.first().map(|a| a.without_parentheses())
            {
                let prop = |k: &str| {
                    o.properties.iter().find_map(|p| match p {
                        ObjectPropertyKind::ObjectProperty(p)
                            if crate::flow::key_text(&p.key).as_deref() == Some(k) =>
                        {
                            Some(&p.value)
                        }
                        _ => None,
                    })
                };
                let key = prop("url")
                    .or_else(|| prop("path"))
                    .and_then(|v| self.text(v));
                let handler = prop("handler").and_then(function_start);
                if let (Some(key), Some(start)) = (key, handler) {
                    let verb = prop("method")
                        .and_then(|v| self.text(v))
                        .filter(|v| !v.contains('.'))
                        .unwrap_or_else(|| "route".into());
                    self.out
                        .push((start, format!("{verb} {key}"), key, "Client"));
                }
            } else if ROUTE_METHODS.contains(&method)
                && args.len() >= 2
                && let Some(key) = self.text(args[0])
                // A string key must look like a path: `cache.get("x", () => …)` is not a route.
                && (!matches!(args[0].without_parentheses(), Expression::StringLiteral(_)) || key.starts_with('/'))
                && let Some(start) = args.last().and_then(|a| function_start(a))
            {
                self.out.push((
                    start,
                    format!("{} {key}", method.to_uppercase()),
                    key,
                    "Client",
                ));
            } else if method == "on"
                && args.len() == 2
                && let Expression::StringLiteral(ev) = args[0].without_parentheses()
                && let Some(key) = ev.value.as_str()
                && let Some((stage, what)) = key.rsplit_once(':')
                && matches!(what, "completed" | "failed")
                && !stage.is_empty()
            {
                // The handler may be made here or elsewhere: `handlers.filterCompleted`.
                let start = function_start(args[1]).unwrap_or(args[1].span().start);
                self.out
                    .push((start, format!("{stage} {what}"), key.to_string(), "Queue"));
            }
        }
        walk::walk_call_expression(self, c);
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
        assert_eq!(
            slug("EnrichmentHubspotDeliveryStage"),
            "enrichment-hubspot-delivery-stage"
        );
        assert_eq!(
            slug("SUBMIT_ENRICHMENT_DECISION_ROUTE"),
            "submit-enrichment-decision-route"
        );
        assert_eq!(slug("/users/:id"), "users-id");
        assert_eq!(slug("$$"), "use-case");
    }
}
