//! A tiny language that proves Flowmap's language interface (design: Languages). Only tests use it.
//!
//! A `.toy` file holds functions, one statement a line; `//` starts a comment:
//!
//! ```text
//! fn decide id              a function and its parameters
//! make job from id          a datum the function creates, from others
//! call store.toy#save job   a call to another function, handed data; it gets back what that returns
//! send Queue:delivery job   data handed to an actor, to the queue named after the colon
//! return job                what the function returns
//! runs-from delivery        the queue a stage runs from: its use case consumes it
//! ```
//!
//! The frontend reads the files and never runs them, like every language's, and builds its [`Model`] from
//! [`Parts`]: nothing here knows TypeScript.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use flowmap_model::catalog::Catalog;
use flowmap_model::health::Health;
use flowmap_model::lang::{Done, Files, Kept, Language, Session, Settings, entry_file};
use flowmap_model::model::{D, Datum, Exchange, Model, Names, Parts};
use flowmap_model::suggestion::{Suggestion, slug};
use flowmap_model::{AnalyzeError, Entry};

/// Calls deeper than this are cut off: the walk is not reused, so a recursive toy would not end.
const MAX_DEPTH: usize = 32;

/// The toy language: `.toy` files.
#[derive(Clone, Copy, Debug, Default)]
pub struct Toy;

/// One statement, with its line.
#[derive(Clone, Debug)]
enum Stmt {
    Make(String, Vec<String>),
    Call(String, Vec<String>),
    Send(String, Option<String>, Vec<String>),
    Return(Vec<String>),
    RunsFrom(String),
}

#[derive(Clone, Debug)]
struct Function {
    file: String,
    line: usize,
    params: Vec<String>,
    body: Vec<(usize, Stmt)>,
}

impl Function {
    fn runs_from(&self) -> Option<&str> {
        self.body.iter().find_map(|(_, s)| if let Stmt::RunsFrom(q) = s { Some(q.as_str()) } else { None })
    }
}

/// Every function of `files`, by box id `file#name`.
fn parse(files: &Files) -> Result<BTreeMap<String, Function>, AnalyzeError> {
    let bad = |rel: &str, n: usize, why: &str| AnalyzeError::BadEntry(format!("{rel}:{n}").into(), why.to_owned());
    let mut out = BTreeMap::new();
    for (rel, text) in files.as_slice().iter().filter(|(rel, _)| Toy.keeps(rel) == Kept::Source) {
        let mut current: Option<(String, Function)> = None;
        for (n, line) in text.lines().enumerate().map(|(i, l)| (i + 1, l.split_once("//").map_or(l, |(code, _)| code))) {
            let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
            let Some((head, rest)) = words.split_first() else { continue };
            if head == "fn" {
                let Some((name, params)) = rest.split_first() else { return Err(bad(rel, n, "a function needs a name")) };
                if let Some((id, f)) = current
                    .replace((format!("{rel}#{name}"), Function { file: rel.clone(), line: n, params: params.to_vec(), body: Vec::new() }))
                {
                    out.insert(id, f);
                }
                continue;
            }
            let Some((_, f)) = current.as_mut() else { return Err(bad(rel, n, "a statement outside a function")) };
            let stmt = match (head.as_str(), rest) {
                ("make", [x, from, deps @ ..]) if from == "from" => Stmt::Make(x.clone(), deps.to_vec()),
                ("make", [x]) => Stmt::Make(x.clone(), Vec::new()),
                ("call", [callee, args @ ..]) => Stmt::Call(callee.clone(), args.to_vec()),
                ("send", [to, args @ ..]) => match to.split_once(':') {
                    Some((actor, target)) => Stmt::Send(actor.to_owned(), Some(target.to_owned()), args.to_vec()),
                    None => Stmt::Send(to.clone(), None, args.to_vec()),
                },
                ("return", values) => Stmt::Return(values.to_vec()),
                ("runs-from", [queue]) => Stmt::RunsFrom(queue.clone()),
                _ => return Err(bad(rel, n, &format!("not a statement: {}", words.join(" ")))),
            };
            f.body.push((n, stmt));
        }
        if let Some((id, f)) = current {
            out.insert(id, f);
        }
    }
    Ok(out)
}

/// One use case's walk: what it found so far.
struct Walk<'f> {
    fns: &'f BTreeMap<String, Function>,
    parts: Parts,
}

impl Walk<'_> {
    fn datum(&mut self, name: &str, created_in: Option<&str>, deps: BTreeSet<D>, at: String) -> D {
        self.parts.data.push(Datum {
            name: Some(name.to_owned()),
            created_in: created_in.map(str::to_owned),
            deps,
            site: Some(at.clone()),
            at: Some(at),
            ..Datum::default()
        });
        self.parts.data.len() - 1
    }

    fn exchange(asker: &str, answerer: &str, given: BTreeSet<D>, got: BTreeSet<D>, line: String) -> Exchange {
        Exchange {
            asker: asker.to_owned(),
            answerer: answerer.to_owned(),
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
            line: Some(line),
        }
    }

    /// Runs the function `id` with `env` its parameters' data; what it returns comes back.
    fn run(&mut self, id: &str, mut env: BTreeMap<String, D>, depth: usize) -> Result<BTreeSet<D>, AnalyzeError> {
        let f = self.fns.get(id).ok_or_else(|| AnalyzeError::EntryNotFound(id.to_owned()))?;
        if depth > MAX_DEPTH {
            self.parts.gaps.insert((id.to_owned(), format!("depth-limit calls deeper than {MAX_DEPTH}")));
            return Ok(BTreeSet::new());
        }
        self.parts.code.insert(id.to_owned(), format!("{}:{}", f.file, f.line));
        let mut returned = BTreeSet::new();
        for (n, stmt) in &f.body {
            let at = format!("{}:{n}", f.file);
            let lookup = |env: &BTreeMap<String, D>, names: &[String]| -> Result<BTreeSet<D>, AnalyzeError> {
                names.iter().map(|x| env.get(x).copied().ok_or_else(|| AnalyzeError::EntryNotFound(format!("{x} at {at}")))).collect()
            };
            match stmt {
                Stmt::Make(x, deps) => {
                    let deps = lookup(&env, deps)?;
                    let d = self.datum(x, Some(id), deps, at.clone());
                    env.insert(x.clone(), d);
                }
                Stmt::Call(callee, args) => {
                    let given = lookup(&env, args)?;
                    let target = self.fns.get(callee).ok_or_else(|| AnalyzeError::EntryNotFound(format!("{callee} at {at}")))?;
                    let mut inner = BTreeMap::new();
                    for (param, arg) in target.params.iter().zip(args) {
                        if let Some(&d) = env.get(arg) {
                            inner.insert(param.clone(), d);
                            if param != arg
                                && let Some(datum) = self.parts.data.get_mut(d)
                            {
                                datum.locals.push((callee.clone(), param.clone()));
                            }
                        }
                    }
                    let got = self.run(callee, inner, depth + 1)?;
                    for &d in &got {
                        if let Some(name) = self.parts.data.get(d).and_then(|x| x.name.clone()) {
                            env.insert(name, d);
                        }
                    }
                    let x = Self::exchange(id, callee, given, got, at.clone());
                    self.parts.exchanges.push(x);
                }
                Stmt::Send(actor, target, args) => {
                    let given = lookup(&env, args)?;
                    let line = format!("actor {actor} : receives send");
                    if !self.parts.actors.contains(&line) {
                        self.parts.actors.push(line);
                    }
                    self.parts.sink_inputs.extend(given.iter().copied());
                    self.parts.delivers.entry(id.to_owned()).or_default().extend(given.iter().copied());
                    let mut x = Self::exchange(id, &format!("actor:{actor}"), given, BTreeSet::new(), at.clone());
                    x.function = Some("send".to_owned());
                    x.target.clone_from(target);
                    self.parts.exchanges.push(x);
                }
                Stmt::Return(values) => returned.extend(lookup(&env, values)?),
                Stmt::RunsFrom(queue) => self.parts.consumes = Some(queue.clone()),
            }
        }
        Ok(returned)
    }
}

/// The model of `entry` in `fns`, with `names` given.
fn model(fns: &BTreeMap<String, Function>, entry: &Entry, names: &Names) -> Result<Model, AnalyzeError> {
    let f = fns.get(&entry.entry).ok_or_else(|| AnalyzeError::EntryNotFound(entry.entry.clone()))?;
    let mut walk = Walk { fns, parts: Parts::default() };
    walk.parts.actors.push(format!("actor {} : entry {}", entry.actor, entry.entry));
    let at = format!("{}:{}", f.file, f.line);
    let mut env = BTreeMap::new();
    let mut given = BTreeSet::new();
    for p in &f.params {
        let d = walk.datum(p, None, BTreeSet::new(), at.clone());
        env.insert(p.clone(), d);
        given.insert(d);
    }
    let got = walk.run(&entry.entry, env, 0)?;
    let first = Walk::exchange(&format!("actor:{}", entry.actor), &entry.entry, given, got, at);
    walk.parts.exchanges.insert(0, first);
    let mut m = Model::new(walk.parts);
    m.rename(names);
    Ok(m)
}

impl Language for Toy {
    fn id(&self) -> &'static str {
        "toy"
    }

    fn keeps(&self, rel: &str) -> Kept {
        if Path::new(rel).extension().is_some_and(|x| x == "toy") { Kept::Source } else { Kept::No }
    }

    fn enters(&self, name: &str) -> bool {
        !name.starts_with('.')
    }

    fn watches(&self, path: &Path) -> bool {
        path.extension().is_some_and(|x| x == "toy")
    }

    fn skipped_dir(&self, name: &str) -> bool {
        !self.enters(name)
    }

    fn builtin_catalog(&self) -> &'static str {
        ""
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
        model(&parse(files)?, entry, &settings.names)
    }

    fn analyze_each(
        &self,
        src: &Path,
        cases: &[(Entry, Names)],
        _catalog: &Catalog,
        stop: &AtomicBool,
        done: &Done<'_>,
    ) -> Result<(), AnalyzeError> {
        let fns = parse(&Files::load(src, self)?);
        for (i, (entry, names)) in cases.iter().enumerate() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            done(i, fns.as_ref().map_err(|e| AnalyzeError::BadEntry(src.into(), e.to_string())).and_then(|fns| model(fns, entry, names)));
        }
        Ok(())
    }

    fn suggest(&self, src: &Path, _catalog: &Catalog) -> Result<Vec<Suggestion>, AnalyzeError> {
        let fns = parse(&Files::load(src, self)?)?;
        Ok(fns
            .iter()
            .filter_map(|(id, f)| {
                let queue = f.runs_from()?;
                let entry = Entry { entry: id.clone(), actor: "Queue".into(), event: None, site: None, language: None };
                Some(Suggestion { id: slug(queue), title: queue.to_owned(), entry, at: format!("{}:{}", f.file, f.line), package: None })
            })
            .collect())
    }

    fn check(&self, src: &Path, cases: &[(String, Entry)], _catalog: &Catalog) -> Result<Vec<Health>, AnalyzeError> {
        let fns = parse(&Files::load(src, self)?)?;
        Ok(cases
            .iter()
            .map(|(id, e)| Health {
                id: id.clone(),
                entry: e.entry.clone(),
                site: e.site.clone(),
                problem: (!fns.contains_key(&e.entry)).then(|| format!("no function {} in {}", e.entry, entry_file(e))),
                candidates: Vec::new(),
                key_site: None,
            })
            .collect())
    }
}
