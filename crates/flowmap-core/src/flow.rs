//! Stages 3 to 6 for one entry: walks the call tree in execution order, tracking which datum
//! each value is (Rule 2), and records exchanges (Rule 1), store reads and writes (Rule 3),
//! creations with their dependencies (Rule 4), in-place updates carried back to every caller
//! that passed the datum in (Rule 5), deliveries to actors (Rule 6) and React's
//! components, hooks and callback props (Rule 7). Event handlers met on the way become their
//! own use cases. Then writes the trace.

use oxc_ast::ast::*;
use oxc_span::GetSpan;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use crate::trace::{EMPTY_SET, Trace};
use crate::tsgo::{Tsgo, utf16_offset};
use crate::workspace::{FnDef, MUTATORS, WRAPPERS, Workspace};
use crate::{AnalyzeError, Entry, Level};

type D = usize;

/// Boundary catalog sinks (Rule 6): `(module, export, payload argument)`.
const SINKS: [(&str, &str, usize); 1] = [("browser-fs-access", "fileSave", 0)];

/// Array methods whose callback receives the elements.
const ELEMENT_CALLBACKS: [&str; 9] = [
    "map",
    "forEach",
    "filter",
    "find",
    "findIndex",
    "some",
    "every",
    "flatMap",
    "findLast",
];

/// Declared type, as far as Tier 1 can read it from written annotations.
#[derive(Clone, Default, Debug)]
struct Ty {
    optional: bool,
    members: BTreeMap<String, Ty>,
}

fn ty_of(t: &TSType) -> Ty {
    match t {
        TSType::TSUnionType(u) => {
            let mut out = Ty::default();
            for m in &u.types {
                match m {
                    TSType::TSUndefinedKeyword(_) | TSType::TSNullKeyword(_) => out.optional = true,
                    other => {
                        let inner = ty_of(other);
                        out.members.extend(inner.members);
                    }
                }
            }
            out
        }
        TSType::TSParenthesizedType(p) => ty_of(&p.type_annotation),
        TSType::TSTypeLiteral(lit) => {
            let mut out = Ty::default();
            for m in &lit.members {
                if let TSSignature::TSPropertySignature(p) = m
                    && let Some(k) = key_name(&p.key)
                {
                    let mut mt = p
                        .type_annotation
                        .as_ref()
                        .map(|a| ty_of(&a.type_annotation))
                        .unwrap_or_default();
                    mt.optional |= p.optional;
                    out.members.insert(k, mt);
                }
            }
            out
        }
        _ => Ty::default(),
    }
}

fn ann_ty(a: &Option<oxc_allocator::Box<TSTypeAnnotation>>) -> Ty {
    a.as_ref()
        .map(|a| ty_of(&a.type_annotation))
        .unwrap_or_default()
}

fn key_name(k: &PropertyKey) -> Option<String> {
    match k {
        PropertyKey::StaticIdentifier(i) => Some(i.name.to_string()),
        PropertyKey::StringLiteral(s) => s.value.as_str().map(str::to_string),
        _ => None,
    }
}

fn is_event_prop(name: &str) -> bool {
    name.len() > 2
        && name.starts_with("on")
        && name[2..].starts_with(|c: char| c.is_ascii_uppercase())
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Origin {
    Site(usize, u32),
    Part(D, String),
    Entry(usize, String),
    Store(String),
    Event(String),
}

#[derive(Default)]
struct Datum {
    /// Name from the first binding along the flow (Rule 2.2, 2.3).
    name: Option<String>,
    /// Source text of a literal; names it when nothing binds it (Rule 2.4).
    literal: Option<String>,
    /// `Some((parent, is_element))` for projections (Rule 4.4).
    part_of: Option<(D, bool)>,
    /// Box that created it; `None` when an actor gave it or a store holds it.
    created_in: Option<String>,
    /// Use case in which it was created.
    case: usize,
    deps: BTreeSet<D>,
    optional: bool,
    /// Declared type, from the first annotation that describes it.
    ty: Ty,
    /// Each box's own name for it, first binding per box (Rule 2.8).
    locals: Vec<(String, String)>,
    /// The store box holding it, for store data and their parts (Rule 3).
    store: Option<String>,
    /// The constant value of a literal, for slicing (Rule 8.2).
    constant: Option<String>,
    /// The result of a call no tier could resolve: nothing created it (Rule 9.3).
    opaque: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bind {
    Var,
    Param,
    Key,
}

/// A store access path: store box, root field, properties below it.
type Chain = (String, String, Vec<String>);

#[derive(Clone)]
enum Val {
    Data(BTreeSet<D>),
    /// An object literal not yet stored anywhere: expands when passed as an argument (Rule 2.5).
    Group(Vec<(String, Val)>, usize, u32),
    /// A workspace function.
    Func(usize, String),
    /// A function expression, by index into `Run::closures`.
    Closure(usize),
    /// React state read through its variable (Rule 7.3).
    StoreRef(Chain),
    /// React state setter (Rule 7.3).
    Setter(Chain),
    Unknown,
}

impl Val {
    fn one(d: D) -> Val {
        Val::Data(BTreeSet::from([d]))
    }
    fn data(&self) -> BTreeSet<D> {
        match self {
            Val::Data(ds) => ds.clone(),
            Val::Group(items, ..) => items.iter().flat_map(|(_, v)| v.data()).collect(),
            _ => BTreeSet::new(),
        }
    }
}

/// A function expression with the variables it closes over. It belongs to the box that
/// encloses it (spec: "Paths").
struct Closure<'a> {
    def: FnDef<'a>,
    file: usize,
    box_id: String,
    env: HashMap<String, Val>,
}

/// Something callable, ready to enter.
struct Target<'a> {
    def: FnDef<'a>,
    file: usize,
    box_id: String,
    env: HashMap<String, Val>,
}

#[derive(Clone)]
struct Handler {
    closure: usize,
    prop: String,
    site: String,
}

struct Frame {
    file: usize,
    box_id: String,
    /// Class of a method's box, for `this` (Rule 3.1).
    class: Option<String>,
    locals: HashMap<String, Val>,
    ret: Vec<Val>,
    /// Box-level data: given, got back, read (Rule 4.1, Rule 9 "In").
    inset: BTreeSet<D>,
    /// Data this box (or a callee it passed them to) updated, with what was written in.
    updated: BTreeMap<D, BTreeSet<D>>,
    /// Data this box (or a callee) delivered to an actor (Rule 6.3).
    delivered: BTreeSet<D>,
}

impl Frame {
    fn new(file: usize, box_id: String) -> Frame {
        let fname = box_id.split_once('#').map_or("", |(_, n)| n);
        let class = fname.split_once('.').map(|(c, _)| c.to_string());
        Frame {
            file,
            box_id,
            class,
            locals: HashMap::new(),
            ret: Vec::new(),
            inset: BTreeSet::new(),
            updated: BTreeMap::new(),
            delivered: BTreeSet::new(),
        }
    }

    /// The function part of the box id: `List` in `List.tsx#List`.
    fn fn_name(&self) -> &str {
        self.box_id.split_once('#').map_or("", |(_, n)| n)
    }
}

struct Exchange {
    asker: String,
    answerer: String,
    given: BTreeSet<D>,
    got: BTreeSet<D>,
    case: usize,
}

struct Run<'w, 'a> {
    ws: &'w Workspace<'a>,
    /// Absolute path of the workspace root, for Tier 2 queries.
    root: &'w Path,
    tsgo: Option<&'w mut Tsgo>,
    /// Data used as callees: functions, not data (Rule 1.2).
    called: BTreeSet<D>,
    /// `(box, kind and detail)`.
    gaps: BTreeSet<(String, String)>,
    data: Vec<Datum>,
    intern: HashMap<Origin, D>,
    closures: Vec<Closure<'a>>,
    exchanges: Vec<Exchange>,
    stack: Vec<String>,
    inline_depth: usize,
    case: usize,
    actors: Vec<String>,
    handlers: Vec<Handler>,
    handler_sites: HashSet<String>,
    reads: BTreeMap<String, BTreeSet<D>>,
    updates: BTreeMap<(String, D), BTreeSet<D>>,
    store_updates: BTreeMap<(String, D), BTreeSet<D>>,
    delivers: BTreeMap<String, BTreeSet<D>>,
}

const MAX_DEPTH: usize = 64;
const MAX_INLINE: usize = 32;
const MAX_HANDLERS: usize = 256;

pub fn run<'w>(
    ws: &'w Workspace,
    entry: &Entry,
    root: &'w Path,
    tsgo: Option<&'w mut Tsgo>,
    level: Level,
) -> Result<Trace, AnalyzeError> {
    let (file, def) = ws
        .find(&entry.entry)
        .ok_or(AnalyzeError::EntryNotFound(entry.entry.clone()))?;
    let mut r = Run {
        ws,
        root,
        tsgo,
        called: BTreeSet::new(),
        gaps: BTreeSet::new(),
        data: Vec::new(),
        intern: HashMap::new(),
        closures: Vec::new(),
        exchanges: Vec::new(),
        stack: vec![entry.entry.clone()],
        inline_depth: 0,
        case: 0,
        actors: vec![format!("actor {} : entry {}", entry.actor, entry.entry)],
        handlers: Vec::new(),
        handler_sites: HashSet::new(),
        reads: BTreeMap::new(),
        updates: BTreeMap::new(),
        store_updates: BTreeMap::new(),
        delivers: BTreeMap::new(),
    };
    let mut frame = Frame::new(file, entry.entry.clone());
    let mut given = BTreeSet::new();
    if let Some(event) = &entry.event {
        // An event actor gives the event (Rule 6.1).
        let d = r.event_datum(&entry.entry, event);
        given.insert(d);
        if let Some(p) = def.params().items.first() {
            r.bind_pattern(
                &mut frame,
                &p.pattern,
                Val::one(d),
                &Ty::default(),
                Bind::Param,
            );
        }
    } else {
        // The actor gives the entry's parameters (Rule 1.8); a destructured props object
        // gives its properties.
        for (i, p) in def.params().items.iter().enumerate() {
            let ty = ann_ty(&p.type_annotation);
            if let BindingPattern::ObjectPattern(obj) = &p.pattern {
                for prop in &obj.properties {
                    let Some(k) = key_name(&prop.key) else {
                        continue;
                    };
                    let mty = ty.members.get(&k).cloned().unwrap_or_default();
                    let d = r.datum(Origin::Entry(i, k.clone()));
                    r.data[d].optional = mty.optional;
                    r.data[d].ty = mty.clone();
                    given.insert(d);
                    r.bind_pattern(&mut frame, &prop.value, Val::one(d), &mty, Bind::Param);
                }
                continue;
            }
            let d = r.datum(Origin::Entry(i, String::new()));
            r.data[d].optional = p.optional || ty.optional;
            given.insert(d);
            r.bind_pattern(&mut frame, &p.pattern, Val::one(d), &ty, Bind::Param);
        }
    }
    frame.inset.extend(&given);
    r.exec_body(&mut frame, def);
    let mut got: BTreeSet<D> = if entry.event.is_some() {
        BTreeSet::new()
    } else {
        frame.ret.iter().flat_map(Val::data).collect()
    };
    for (d, from) in std::mem::take(&mut frame.updated) {
        r.updates
            .entry((entry.entry.clone(), d))
            .or_default()
            .extend(from);
        if given.contains(&d) {
            got.insert(d);
        }
    }
    got.extend(&frame.delivered);
    r.exchanges.push(Exchange {
        asker: format!("actor:{}", entry.actor),
        answerer: entry.entry.clone(),
        given,
        got,
        case: 0,
    });
    let mut i = 0;
    while i < r.handlers.len() && i < MAX_HANDLERS {
        let h = r.handlers[i].clone();
        i += 1;
        r.run_handler(&h);
    }
    Ok(r.trace(level))
}

impl<'a> Run<'_, 'a> {
    fn datum(&mut self, origin: Origin) -> D {
        if let Some(d) = self.intern.get(&origin) {
            return *d;
        }
        let d = self.data.len();
        self.data.push(Datum {
            case: self.case,
            ..Datum::default()
        });
        self.intern.insert(origin, d);
        d
    }

    fn opaque(&mut self, frame: &Frame, start: u32) -> D {
        let d = self.datum(Origin::Site(frame.file, start));
        self.data[d].opaque = true;
        d
    }

    fn event_datum(&mut self, site: &str, event: &str) -> D {
        let d = self.datum(Origin::Event(site.to_string()));
        self.data[d].name.get_or_insert_with(|| event.to_string());
        d
    }

    /// A value made in `frame`'s box at `start`, from `deps`.
    fn fresh(&mut self, frame: &Frame, start: u32, deps: BTreeSet<D>) -> D {
        let d = self.datum(Origin::Site(frame.file, start));
        let datum = &mut self.data[d];
        datum.created_in.get_or_insert_with(|| frame.box_id.clone());
        datum.deps.extend(deps.into_iter().filter(|x| *x != d));
        d
    }

    fn part(&mut self, parent: D, key: &str, elem: bool, ty: &Ty) -> D {
        let d = self.datum(Origin::Part(parent, key.to_string()));
        self.data[d].part_of = Some((parent, elem));
        self.data[d].optional |= ty.optional;
        if self.data[d].ty.members.is_empty() {
            self.data[d].ty = ty.clone();
        }
        d
    }

    fn line_of(&self, file: usize, start: u32) -> String {
        let f = &self.ws.files[file];
        let line = f.text[..start as usize].matches('\n').count() + 1;
        format!("{}:{line}", f.rel)
    }

    // ----- stores (Rule 3) -----

    /// The access path of `e` when it reads a store: `this.field.a.b` in a method, or a
    /// module store binding `name.a.b`.
    fn store_chain(&self, frame: &Frame, e: &Expression) -> Option<Chain> {
        let file = &self.ws.files[frame.file];
        match e {
            Expression::Identifier(id) => {
                let n = id.name.as_str();
                (!frame.locals.contains_key(n) && file.stores.contains(n))
                    .then(|| (format!("store:{}#{n}", file.rel), n.to_string(), Vec::new()))
            }
            Expression::StaticMemberExpression(m) => {
                let p = m.property.name.to_string();
                if let Expression::ThisExpression(_) = &m.object {
                    let class = frame.class.as_ref()?;
                    if file.fns.contains_key(&format!("{class}.{p}")) {
                        return None;
                    }
                    return Some((format!("store:{}#{class}.{p}", file.rel), p, Vec::new()));
                }
                let (b, r, mut props) = self.store_chain(frame, &m.object)?;
                props.push(p);
                Some((b, r, props))
            }
            _ => None,
        }
    }

    /// The datum at the end of a store path, named by its last property (Rule 3.3).
    fn store_datum(&mut self, chain: &Chain) -> D {
        let (store, root, props) = chain;
        let mut d = self.datum(Origin::Store(store.clone()));
        self.data[d].name.get_or_insert_with(|| root.clone());
        self.data[d].store = Some(store.clone());
        for p in props {
            d = self.part(d, p, false, &Ty::default());
            self.data[d].name.get_or_insert_with(|| p.clone());
            self.data[d].store = Some(store.clone());
        }
        d
    }

    fn store_read(&mut self, frame: &mut Frame, chain: &Chain, local: Option<&str>) -> Val {
        let d = self.store_datum(chain);
        if let Some(l) = local {
            self.bind(d, Bind::Var, &frame.box_id.clone(), l);
        }
        self.exchange(
            &frame.box_id,
            &chain.0,
            BTreeSet::new(),
            BTreeSet::from([d]),
        );
        self.reads
            .entry(frame.box_id.clone())
            .or_default()
            .insert(d);
        frame.inset.insert(d);
        Val::one(d)
    }

    fn store_write(&mut self, frame: &Frame, store: &str, d: D, written: BTreeSet<D>) {
        self.exchange(&frame.box_id, store, written.clone(), BTreeSet::new());
        self.store_updates
            .entry((store.to_string(), d))
            .or_default()
            .extend(written);
    }

    fn exchange(&mut self, asker: &str, answerer: &str, given: BTreeSet<D>, got: BTreeSet<D>) {
        self.exchanges.push(Exchange {
            asker: asker.to_string(),
            answerer: answerer.to_string(),
            given,
            got,
            case: self.case,
        });
    }

    // ----- mutation (Rule 5) -----

    /// `ds` are changed in place with `from` written in.
    fn mutate(&mut self, frame: &mut Frame, ds: BTreeSet<D>, from: BTreeSet<D>) {
        for d in ds {
            if let Some(store) = self.data[d].store.clone() {
                self.store_write(frame, &store, d, from.clone());
            } else if self.data[d].created_in.as_deref() == Some(frame.box_id.as_str()) {
                // Changing what this box created is part of creating it (Rule 4.3).
                let add: Vec<D> = from.iter().copied().filter(|x| *x != d).collect();
                self.data[d].deps.extend(add);
            } else {
                let r = self.resolve_in(frame, &from);
                frame.updated.entry(d).or_default().extend(r);
            }
        }
    }

    /// Traces data to the box-level data of `frame`: given, got back or read (Rule 4.1).
    fn resolve_in(&self, frame: &Frame, ys: &BTreeSet<D>) -> BTreeSet<D> {
        let mut out = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for y in ys {
            self.res_in(frame, *y, &mut seen, &mut out);
        }
        out
    }

    fn res_in(&self, frame: &Frame, y: D, seen: &mut BTreeSet<D>, out: &mut BTreeSet<D>) {
        if !seen.insert(y) {
            return;
        }
        if frame.inset.contains(&y) {
            out.insert(y);
            return;
        }
        let datum = &self.data[y];
        if let Some((parent, _)) = datum.part_of {
            return self.res_in(frame, parent, seen, out);
        }
        if datum.literal.is_some() && datum.name.is_none() {
            return;
        }
        if datum.created_in.as_deref() == Some(frame.box_id.as_str()) {
            for d in datum.deps.clone() {
                self.res_in(frame, d, seen, out);
            }
            return;
        }
        out.insert(y);
    }

    // ----- binding (Rule 2) -----

    fn bind(&mut self, d: D, kind: Bind, box_id: &str, local: &str) {
        let datum = &mut self.data[d];
        match kind {
            // A key names only a value nothing has named yet (Rule 2.5).
            Bind::Key if datum.name.is_some() => return,
            // A literal keeps its source text when only a parameter binds it (Rule 2.4).
            Bind::Param if datum.literal.is_some() && datum.name.is_none() => return,
            _ => {}
        }
        if datum.name.is_none() {
            datum.name = Some(local.to_string());
        }
        if !datum.locals.iter().any(|(b, _)| b == box_id) {
            datum.locals.push((box_id.to_string(), local.to_string()));
        }
    }

    /// Records `prefix.key` local names for the items of a group bound to a parameter.
    fn bind_group_locals(&mut self, items: &[(String, Val)], box_id: &str, prefix: &str) {
        for (k, v) in items {
            let local = format!("{prefix}.{k}");
            match v {
                Val::Data(ds) => {
                    for d in ds.clone() {
                        self.bind(d, Bind::Param, box_id, &local);
                    }
                }
                Val::Group(inner, ..) => self.bind_group_locals(&inner.clone(), box_id, &local),
                _ => {}
            }
        }
    }

    /// Turns an object literal that is being stored or returned into one datum.
    fn materialize(&mut self, frame: &Frame, v: Val) -> Val {
        match v {
            Val::Group(_, file, start) if file == frame.file => {
                let deps = v.data();
                Val::one(self.fresh(frame, start, deps))
            }
            Val::Group(..) => {
                let deps = v.data();
                let d = self.datum(Origin::Site(frame.file, u32::MAX - self.data.len() as u32));
                self.data[d].created_in = Some(frame.box_id.clone());
                self.data[d].deps = deps;
                Val::one(d)
            }
            other => other,
        }
    }

    fn bind_pattern(
        &mut self,
        frame: &mut Frame,
        pat: &BindingPattern,
        v: Val,
        ty: &Ty,
        kind: Bind,
    ) {
        match pat {
            BindingPattern::BindingIdentifier(id) => {
                let name = id.name.as_str();
                match &v {
                    Val::Data(ds) => {
                        for d in ds.clone() {
                            self.bind(d, kind, &frame.box_id.clone(), name);
                            if self.data[d].ty.members.is_empty() {
                                self.data[d].ty.members = ty.members.clone();
                            }
                        }
                    }
                    Val::Group(items, ..) if kind == Bind::Param => {
                        self.bind_group_locals(&items.clone(), &frame.box_id.clone(), name);
                    }
                    _ => {}
                }
                frame.locals.insert(name.to_string(), v);
            }
            BindingPattern::ObjectPattern(obj) => {
                for prop in &obj.properties {
                    let Some(k) = key_name(&prop.key) else {
                        continue;
                    };
                    let declared = |r: &Self, ds: &BTreeSet<D>| {
                        ty.members.get(&k).cloned().or_else(|| {
                            ds.iter()
                                .find_map(|d| r.data[*d].ty.members.get(&k).cloned())
                        })
                    };
                    let mty = declared(self, &v.data()).unwrap_or_default();
                    let sub = match &v {
                        Val::Group(items, ..) => items
                            .iter()
                            .find(|(ik, _)| *ik == k)
                            .map(|(_, iv)| iv.clone())
                            .unwrap_or(Val::Unknown),
                        Val::Data(ds) => {
                            Val::Data(ds.iter().map(|p| self.part(*p, &k, false, &mty)).collect())
                        }
                        _ => Val::Unknown,
                    };
                    self.bind_pattern(frame, &prop.value, sub, &mty, kind);
                }
            }
            BindingPattern::AssignmentPattern(a) => self.bind_pattern(frame, &a.left, v, ty, kind),
            BindingPattern::ArrayPattern(_) => {}
        }
    }

    // ----- statements -----

    fn exec_body(&mut self, frame: &mut Frame, def: FnDef<'a>) {
        match def {
            FnDef::Func(f) => {
                if let Some(body) = &f.body {
                    for s in &body.statements {
                        self.exec(frame, s);
                    }
                }
            }
            FnDef::Arrow(a) => match &a.body {
                ArrowFunctionBody::FunctionBody(body) => {
                    for s in &body.statements {
                        self.exec(frame, s);
                    }
                }
                other => {
                    if let Some(e) = other.as_expression() {
                        let v = self.eval(frame, e);
                        let v = self.materialize(frame, v);
                        frame.ret.push(v);
                    }
                }
            },
        }
    }

    fn exec(&mut self, frame: &mut Frame, stmt: &'a Statement<'a>) {
        match stmt {
            Statement::VariableDeclaration(v) => self.declare(frame, v),
            Statement::ExpressionStatement(e) => {
                self.eval(frame, &e.expression);
            }
            Statement::ReturnStatement(r) => {
                if let Some(arg) = &r.argument {
                    let v = self.eval(frame, arg);
                    let v = self.materialize(frame, v);
                    frame.ret.push(v);
                }
            }
            Statement::BlockStatement(b) => {
                for s in &b.body {
                    self.exec(frame, s);
                }
            }
            // A branch that constants rule out is pruned (Rule 8.2).
            Statement::IfStatement(i) => match self.decide(frame, &i.test) {
                Some(true) => self.exec(frame, &i.consequent),
                Some(false) => {
                    if let Some(alt) = &i.alternate {
                        self.exec(frame, alt);
                    }
                }
                None => {
                    self.eval(frame, &i.test);
                    self.exec(frame, &i.consequent);
                    if let Some(alt) = &i.alternate {
                        self.exec(frame, alt);
                    }
                }
            },
            Statement::SwitchStatement(sw) => {
                let value = self.constant(frame, &sw.discriminant);
                if value.is_none() {
                    self.eval(frame, &sw.discriminant);
                }
                let mut running = false;
                for case in &sw.cases {
                    let matches = match (&value, &case.test) {
                        (None, _) => true,
                        (Some(_), None) => {
                            !running
                                && !sw.cases.iter().any(|c| {
                                    c.test.as_ref().and_then(|t| self.constant(frame, t)) == value
                                })
                        }
                        (Some(v), Some(t)) => self.constant(frame, t).as_ref() == Some(v),
                    };
                    running |= matches;
                    if !running {
                        continue;
                    }
                    for s in &case.consequent {
                        if matches!(s, Statement::BreakStatement(_)) && value.is_some() {
                            running = false;
                            break;
                        }
                        self.exec(frame, s);
                    }
                    if value.is_none() {
                        running = false;
                    }
                }
            }
            Statement::ForOfStatement(f) => {
                let coll = self.eval(frame, &f.right).data();
                let elems: BTreeSet<D> = coll
                    .iter()
                    .map(|c| self.part(*c, "[]", true, &Ty::default()))
                    .collect();
                if let ForStatementLeft::VariableDeclaration(decl) = &f.left
                    && let Some(d) = decl.declarations.first()
                {
                    self.bind_pattern(frame, &d.id, Val::Data(elems), &Ty::default(), Bind::Var);
                }
                self.exec(frame, &f.body);
            }
            Statement::ForStatement(f) => self.exec(frame, &f.body),
            Statement::WhileStatement(w) => self.exec(frame, &w.body),
            Statement::DoWhileStatement(w) => self.exec(frame, &w.body),
            Statement::TryStatement(t) => {
                for s in &t.block.body {
                    self.exec(frame, s);
                }
            }
            _ => {}
        }
    }

    fn declare(&mut self, frame: &mut Frame, v: &'a VariableDeclaration<'a>) {
        for d in &v.declarations {
            // `const [s, setS] = useState(init)` is a store (Rule 7.3).
            if let (BindingPattern::ArrayPattern(arr), Some(Expression::CallExpression(c))) =
                (&d.id, &d.init)
                && matches!(
                    self.hook_name(frame, &c.callee).as_deref(),
                    Some("useState" | "useReducer")
                )
            {
                self.eval_args(frame, &c.arguments);
                let names: Vec<Option<&str>> = arr
                    .elements
                    .iter()
                    .map(|e| match e {
                        Some(BindingPattern::BindingIdentifier(id)) => Some(id.name.as_str()),
                        _ => None,
                    })
                    .collect();
                if let Some(Some(state)) = names.first() {
                    let chain = (
                        format!(
                            "store:{}#{}.{state}",
                            self.ws.files[frame.file].rel,
                            frame.fn_name()
                        ),
                        state.to_string(),
                        Vec::new(),
                    );
                    frame
                        .locals
                        .insert(state.to_string(), Val::StoreRef(chain.clone()));
                    if let Some(Some(setter)) = names.get(1) {
                        frame.locals.insert(setter.to_string(), Val::Setter(chain));
                    }
                }
                continue;
            }
            let val = match &d.init {
                Some(init) => self.eval(frame, init),
                None => Val::Unknown,
            };
            let val = self.materialize(frame, val);
            let ty = ann_ty(&d.type_annotation);
            self.bind_pattern(frame, &d.id, val, &ty, Bind::Var);
        }
    }

    // ----- expressions -----

    fn literal(&mut self, frame: &Frame, span: oxc_span::Span) -> Val {
        let text = &self.ws.files[frame.file].text[span.start as usize..span.end as usize];
        let d = self.fresh(frame, span.start, BTreeSet::new());
        self.data[d].literal.get_or_insert_with(|| text.to_string());
        let unquoted = text
            .strip_prefix(['"', '\'', '`'])
            .and_then(|t| t.strip_suffix(['"', '\'', '`']))
            .unwrap_or(text);
        self.data[d]
            .constant
            .get_or_insert_with(|| unquoted.to_string());
        Val::one(d)
    }

    /// The constant value of `e`, when the forward pass knows it (Rule 8.2).
    fn constant(&self, frame: &Frame, e: &Expression) -> Option<String> {
        match e {
            Expression::StringLiteral(s) => s.value.as_str().map(str::to_string),
            Expression::NumericLiteral(n) => Some(n.value.to_string()),
            Expression::BooleanLiteral(b) => Some(b.value.to_string()),
            Expression::NullLiteral(_) => Some("null".into()),
            Expression::ParenthesizedExpression(p) => self.constant(frame, &p.expression),
            Expression::Identifier(id) => match frame.locals.get(id.name.as_str()) {
                Some(Val::Data(ds)) if ds.len() == 1 => ds
                    .iter()
                    .next()
                    .and_then(|d| self.data[*d].constant.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether constants decide `test`: `===`, `!==`, `==`, `!=`, `!`, literal booleans.
    fn decide(&self, frame: &Frame, test: &Expression) -> Option<bool> {
        match test {
            Expression::BooleanLiteral(b) => Some(b.value),
            Expression::ParenthesizedExpression(p) => self.decide(frame, &p.expression),
            Expression::UnaryExpression(u) if u.operator == UnaryOperator::LogicalNot => {
                self.decide(frame, &u.argument).map(|b| !b)
            }
            Expression::BinaryExpression(b) => {
                let eq = match b.operator {
                    BinaryOperator::StrictEquality | BinaryOperator::Equality => true,
                    BinaryOperator::StrictInequality | BinaryOperator::Inequality => false,
                    _ => return None,
                };
                let l = self.constant(frame, &b.left)?;
                let r = self.constant(frame, &b.right)?;
                Some((l == r) == eq)
            }
            Expression::Identifier(_) => match self.constant(frame, test)?.as_str() {
                "true" => Some(true),
                "false" | "null" | "0" | "" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    fn closure(&mut self, frame: &Frame, def: FnDef<'a>) -> Val {
        self.closures.push(Closure {
            def,
            file: frame.file,
            box_id: frame.box_id.clone(),
            env: frame.locals.clone(),
        });
        Val::Closure(self.closures.len() - 1)
    }

    fn eval(&mut self, frame: &mut Frame, e: &'a Expression<'a>) -> Val {
        match e {
            Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::BigIntLiteral(_)
            | Expression::RegExpLiteral(_) => self.literal(frame, e.span()),
            Expression::TemplateLiteral(t) => {
                if t.expressions.is_empty() {
                    return self.literal(frame, t.span);
                }
                let deps = t
                    .expressions
                    .iter()
                    .flat_map(|x| self.eval(frame, x).data())
                    .collect();
                Val::one(self.fresh(frame, t.span.start, deps))
            }
            Expression::Identifier(id) => {
                let name = id.name.as_str();
                match frame.locals.get(name) {
                    Some(Val::StoreRef(chain)) => {
                        let chain = chain.clone();
                        return self.store_read(frame, &chain, Some(name));
                    }
                    Some(v) => return v.clone(),
                    None => {}
                }
                if let Some(chain) = self.store_chain(frame, e) {
                    return self.store_read(frame, &chain, Some(name));
                }
                match self.ws.resolve(frame.file, name) {
                    Some((f, n)) => Val::Func(f, n),
                    None => Val::Unknown,
                }
            }
            Expression::StaticMemberExpression(_) if self.store_chain(frame, e).is_some() => {
                let chain = self.store_chain(frame, e).unwrap_or_default();
                self.store_read(frame, &chain, None)
            }
            Expression::StaticMemberExpression(m) => match self.eval(frame, &m.object) {
                Val::Group(items, ..) => items
                    .into_iter()
                    .find(|(k, _)| k == m.property.name.as_str())
                    .map_or(Val::Unknown, |(_, v)| v),
                // An inline projection is its parent (Rule 4.4).
                d @ Val::Data(_) => d,
                _ => Val::Unknown,
            },
            Expression::ComputedMemberExpression(m) => {
                self.eval(frame, &m.expression);
                match self.eval(frame, &m.object) {
                    d @ Val::Data(_) => d,
                    _ => Val::Unknown,
                }
            }
            Expression::CallExpression(c) => self.call(frame, c),
            Expression::NewExpression(n) => {
                let deps = self
                    .eval_args(frame, &n.arguments)
                    .iter()
                    .flat_map(Val::data)
                    .collect();
                Val::one(self.fresh(frame, n.span.start, deps))
            }
            Expression::ArrowFunctionExpression(a) => self.closure(frame, FnDef::Arrow(a)),
            Expression::FunctionExpression(f) => self.closure(frame, FnDef::Func(f)),
            Expression::JSXElement(el) => self.eval_jsx(frame, el),
            Expression::JSXFragment(fr) => {
                let deps = self.eval_children(frame, &fr.children);
                let d = self.fresh(frame, fr.span.start, deps);
                self.data[d].name.get_or_insert_with(|| "<>".into());
                Val::one(d)
            }
            Expression::ObjectExpression(o) => {
                let mut items = Vec::new();
                for p in &o.properties {
                    match p {
                        ObjectPropertyKind::ObjectProperty(p) => {
                            let Some(k) = key_name(&p.key) else { continue };
                            let v = self.eval(frame, &p.value);
                            for d in v.data() {
                                self.bind(d, Bind::Key, &frame.box_id.clone(), &k);
                            }
                            items.push((k, v));
                        }
                        ObjectPropertyKind::SpreadProperty(s) => {
                            match self.eval(frame, &s.argument) {
                                Val::Group(inner, ..) => items.extend(inner),
                                v => items.push(("...".into(), v)),
                            }
                        }
                    }
                }
                Val::Group(items, frame.file, o.span.start)
            }
            Expression::ArrayExpression(a) => {
                let mut deps = BTreeSet::new();
                for el in &a.elements {
                    match el {
                        ArrayExpressionElement::SpreadElement(s) => {
                            deps.extend(self.eval(frame, &s.argument).data())
                        }
                        ArrayExpressionElement::Elision(_) => {}
                        other => {
                            if let Some(x) = other.as_expression() {
                                deps.extend(self.eval(frame, x).data());
                            }
                        }
                    }
                }
                Val::one(self.fresh(frame, a.span.start, deps))
            }
            Expression::BinaryExpression(b) => {
                let mut deps = self.eval(frame, &b.left).data();
                deps.extend(self.eval(frame, &b.right).data());
                Val::one(self.fresh(frame, b.span.start, deps))
            }
            Expression::LogicalExpression(b) => {
                let mut deps = self.eval(frame, &b.left).data();
                deps.extend(self.eval(frame, &b.right).data());
                Val::one(self.fresh(frame, b.span.start, deps))
            }
            Expression::ConditionalExpression(c) if self.decide(frame, &c.test).is_some() => {
                if self.decide(frame, &c.test) == Some(true) {
                    self.eval(frame, &c.consequent)
                } else {
                    self.eval(frame, &c.alternate)
                }
            }
            Expression::ConditionalExpression(c) => {
                let mut deps = self.eval(frame, &c.test).data();
                deps.extend(self.eval(frame, &c.consequent).data());
                deps.extend(self.eval(frame, &c.alternate).data());
                Val::one(self.fresh(frame, c.span.start, deps))
            }
            Expression::UnaryExpression(u) => {
                let deps = self.eval(frame, &u.argument).data();
                Val::one(self.fresh(frame, u.span.start, deps))
            }
            Expression::AwaitExpression(a) => self.eval(frame, &a.argument),
            Expression::ParenthesizedExpression(p) => self.eval(frame, &p.expression),
            Expression::TSAsExpression(t) => self.eval(frame, &t.expression),
            Expression::TSSatisfiesExpression(t) => self.eval(frame, &t.expression),
            Expression::TSNonNullExpression(t) => self.eval(frame, &t.expression),
            Expression::TSTypeAssertion(t) => self.eval(frame, &t.expression),
            Expression::SequenceExpression(s) => {
                let mut last = Val::Unknown;
                for x in &s.expressions {
                    last = self.eval(frame, x);
                }
                last
            }
            Expression::AssignmentExpression(a) => self.assign(frame, a),
            _ => Val::Unknown,
        }
    }

    fn assign(&mut self, frame: &mut Frame, a: &'a AssignmentExpression<'a>) -> Val {
        let right = self.eval(frame, &a.right);
        let right = self.materialize(frame, right);
        let file = &self.ws.files[frame.file];
        if let AssignmentTarget::AssignmentTargetIdentifier(id) = &a.left
            && !frame.locals.contains_key(id.name.as_str())
            && file.stores.contains(id.name.as_str())
        {
            let chain = (
                format!("store:{}#{}", file.rel, id.name),
                id.name.to_string(),
                Vec::new(),
            );
            let d = self.store_datum(&chain);
            self.store_write(frame, &chain.0, d, right.data());
        } else if let AssignmentTarget::StaticMemberExpression(m) = &a.left {
            if let Some((store, root, mut props)) = self.store_chain(frame, &m.object) {
                props.push(m.property.name.to_string());
                let chain = (store, root, props);
                let d = self.store_datum(&chain);
                self.store_write(frame, &chain.0, d, right.data());
            } else {
                let target = self.eval(frame, &m.object).data();
                self.mutate(frame, target, right.data());
            }
        } else if let AssignmentTarget::AssignmentTargetIdentifier(id) = &a.left {
            let name = id.name.as_str();
            if a.operator == AssignmentOperator::Assign {
                for d in right.data() {
                    self.bind(d, Bind::Var, &frame.box_id.clone(), name);
                }
                frame.locals.insert(name.to_string(), right.clone());
            } else if let Some(cur) = frame.locals.get(name) {
                // An accumulator stays one creation (Rule 4.3).
                for d in cur.data() {
                    if self.data[d].created_in.as_deref() == Some(frame.box_id.as_str()) {
                        let add: Vec<D> = right.data().into_iter().filter(|x| *x != d).collect();
                        self.data[d].deps.extend(add);
                    }
                }
            }
        }
        right
    }

    fn eval_args(&mut self, frame: &mut Frame, args: &'a [Argument<'a>]) -> Vec<Val> {
        args.iter()
            .map(|a| match a {
                Argument::SpreadElement(s) => self.eval(frame, &s.argument),
                other => match other.as_expression() {
                    Some(x) => self.eval(frame, x),
                    None => Val::Unknown,
                },
            })
            .collect()
    }

    // ----- JSX (Rules 6.4, 7.4) -----

    fn eval_children(&mut self, frame: &mut Frame, children: &'a [JSXChild<'a>]) -> BTreeSet<D> {
        let mut deps = BTreeSet::new();
        for c in children {
            let v = match c {
                JSXChild::Element(el) => self.eval_jsx(frame, el),
                JSXChild::Fragment(fr) => Val::Data(self.eval_children(frame, &fr.children)),
                JSXChild::ExpressionContainer(x) => match x.expression.as_expression() {
                    Some(e) => self.eval(frame, e),
                    None => Val::Unknown,
                },
                JSXChild::Spread(s) => self.eval(frame, &s.expression),
                JSXChild::Text(_) => Val::Unknown,
            };
            deps.extend(v.data());
        }
        deps
    }

    fn eval_jsx(&mut self, frame: &mut Frame, el: &'a JSXElement<'a>) -> Val {
        let open = &el.opening_element;
        let (tag, component) = match &open.name {
            JSXElementName::Identifier(id) => (id.name.to_string(), None),
            JSXElementName::IdentifierReference(r) => {
                let name = r.name.as_str();
                let target = match frame.locals.get(name) {
                    Some(Val::Func(f, n)) => Some(Val::Func(*f, n.clone())),
                    Some(Val::Closure(c)) => Some(Val::Closure(*c)),
                    _ => self
                        .ws
                        .resolve(frame.file, name)
                        .map(|(f, n)| Val::Func(f, n)),
                };
                (name.to_string(), target)
            }
            _ => ("?".to_string(), None),
        };
        let mut items: Vec<(String, Val)> = Vec::new();
        for attr in &open.attributes {
            match attr {
                JSXAttributeItem::Attribute(a) => {
                    let JSXAttributeName::Identifier(n) = &a.name else {
                        continue;
                    };
                    let name = n.name.to_string();
                    let v = match &a.value {
                        Some(JSXAttributeValue::StringLiteral(s)) => self.literal(frame, s.span),
                        Some(JSXAttributeValue::ExpressionContainer(x)) => {
                            match x.expression.as_expression() {
                                Some(e) => self.eval(frame, e),
                                None => Val::Unknown,
                            }
                        }
                        Some(JSXAttributeValue::Element(inner)) => self.eval_jsx(frame, inner),
                        Some(JSXAttributeValue::Fragment(fr)) => {
                            Val::Data(self.eval_children(frame, &fr.children))
                        }
                        None => Val::Unknown,
                    };
                    // A DOM event prop on an element is a User entry (Rule 6.1, 6.2).
                    if component.is_none()
                        && is_event_prop(&name)
                        && let Val::Closure(c) = v
                    {
                        let site = self.line_of(frame.file, a.span.start);
                        if self.handler_sites.insert(site.clone()) {
                            self.handlers.push(Handler {
                                closure: c,
                                prop: name.clone(),
                                site,
                            });
                        }
                    }
                    items.push((name, v));
                }
                JSXAttributeItem::SpreadAttribute(s) => match self.eval(frame, &s.argument) {
                    Val::Group(inner, ..) => items.extend(inner),
                    v => items.push(("...".into(), v)),
                },
            }
        }
        let kids = self.eval_children(frame, &el.children);
        match component.and_then(|c| self.target(c)) {
            Some(t) => {
                if !kids.is_empty() {
                    items.push(("children".into(), Val::Data(kids)));
                }
                let props = Val::Group(items, frame.file, el.span.start);
                self.invoke(frame, t, vec![props])
            }
            None => {
                let mut deps: BTreeSet<D> = items.iter().flat_map(|(_, v)| v.data()).collect();
                deps.extend(kids);
                let d = self.fresh(frame, el.span.start, deps);
                self.data[d].name.get_or_insert_with(|| format!("<{tag}>"));
                Val::one(d)
            }
        }
    }

    // ----- calls -----

    /// The name of a React hook or wrapper when `callee` is one imported from `react`.
    fn hook_name(&self, frame: &Frame, callee: &Expression) -> Option<String> {
        let file = &self.ws.files[frame.file];
        match callee {
            Expression::Identifier(id) if !frame.locals.contains_key(id.name.as_str()) => file
                .imports
                .get(id.name.as_str())
                .filter(|i| i.module == "react")
                .map(|i| i.name.clone()),
            Expression::StaticMemberExpression(m) => match &m.object {
                Expression::Identifier(o)
                    if file
                        .imports
                        .get(o.name.as_str())
                        .is_some_and(|i| i.module == "react") =>
                {
                    Some(m.property.name.to_string())
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// The boundary-catalog sink `callee` names, with its payload argument (Rule 6.3).
    fn sink(&self, frame: &Frame, callee: &Expression) -> Option<usize> {
        let Expression::Identifier(id) = callee else {
            return None;
        };
        if frame.locals.contains_key(id.name.as_str()) {
            return None;
        }
        let imp = self.ws.files[frame.file].imports.get(id.name.as_str())?;
        SINKS
            .iter()
            .find(|(m, n, _)| imp.file.is_none() && *m == imp.module && *n == imp.name)
            .map(|(_, _, p)| *p)
    }

    fn target(&self, v: Val) -> Option<Target<'a>> {
        match v {
            Val::Func(file, name) => {
                let def = *self.ws.files[file].fns.get(&name)?;
                Some(Target {
                    def,
                    file,
                    box_id: self.ws.box_id(file, &name),
                    env: HashMap::new(),
                })
            }
            Val::Closure(c) => {
                let cl = &self.closures[c];
                Some(Target {
                    def: cl.def,
                    file: cl.file,
                    box_id: cl.box_id.clone(),
                    env: cl.env.clone(),
                })
            }
            _ => None,
        }
    }

    fn call(&mut self, frame: &mut Frame, c: &'a CallExpression<'a>) -> Val {
        if let Some(hook) = self.hook_name(frame, &c.callee) {
            let args = self.eval_args(frame, &c.arguments);
            let first = args.into_iter().next().unwrap_or(Val::Unknown);
            return match hook.as_str() {
                // `useMemo(f)` is the value `f` returns, made in the component (Rule 7.2).
                "useMemo" => match self.target(first) {
                    Some(t) => self.invoke(frame, t, Vec::new()),
                    None => Val::Unknown,
                },
                "useCallback" => first,
                h if WRAPPERS.contains(&h) => first,
                _ => Val::Unknown,
            };
        }
        if let Some(payload) = self.sink(frame, &c.callee) {
            let args = self.eval_args(frame, &c.arguments);
            let delivered = args.get(payload).map(Val::data).unwrap_or_default();
            frame.delivered.extend(&delivered);
            if !delivered.is_empty() {
                self.delivers
                    .entry(frame.box_id.clone())
                    .or_default()
                    .extend(delivered);
            }
            return Val::one(self.fresh(frame, c.span.start, BTreeSet::new()));
        }
        // A local that holds no function the walk knows: Tier 2 asks the checker for the
        // declaration behind its type (Rule 7.5); otherwise a gap (Rule 9).
        if let Expression::Identifier(id) = &c.callee
            && let Some(v) = frame.locals.get(id.name.as_str()).cloned()
            && !matches!(v, Val::Setter(_) | Val::Func(..) | Val::Closure(_))
        {
            self.called.extend(v.data());
            let args = self.eval_args(frame, &c.arguments);
            if let Some(t) = self
                .resolve_tier2(frame, id.span.start)
                .and_then(|f| self.target(f))
            {
                return self.invoke(frame, t, args);
            }
            let site = self.line_of(frame.file, id.span.start);
            self.gaps.insert((
                frame.box_id.clone(),
                format!("unresolved-call {} {site}", id.name),
            ));
            // Its result is unknown, not made by anyone (Rule 9.3).
            return Val::one(self.opaque(frame, c.span.start));
        }
        // A callee chosen at run time (Rule 9.4).
        if let Expression::ComputedMemberExpression(m) = &c.callee
            && !matches!(
                m.expression,
                Expression::StringLiteral(_) | Expression::NumericLiteral(_)
            )
        {
            self.eval(frame, &m.object);
            self.eval(frame, &m.expression);
            self.eval_args(frame, &c.arguments);
            let text = &self.ws.files[frame.file].text[c.span.start as usize..c.span.end as usize];
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let site = self.line_of(frame.file, c.span.start);
            self.gaps.insert((
                frame.box_id.clone(),
                format!("dynamic-dispatch {site} {text}"),
            ));
            return Val::one(self.opaque(frame, c.span.start));
        }
        let callee: Option<Val> = match &c.callee {
            Expression::Identifier(id) => match frame.locals.get(id.name.as_str()) {
                Some(v) => Some(v.clone()),
                None => self
                    .ws
                    .resolve(frame.file, id.name.as_str())
                    .map(|(f, n)| Val::Func(f, n)),
            },
            Expression::StaticMemberExpression(m)
                if matches!(m.object, Expression::ThisExpression(_)) =>
            {
                frame.class.as_ref().and_then(|class| {
                    let n = format!("{class}.{}", m.property.name);
                    self.ws.files[frame.file]
                        .fns
                        .contains_key(&n)
                        .then_some(Val::Func(frame.file, n))
                })
            }
            _ => None,
        };
        if let Some(Val::Setter(chain)) = &callee {
            let args = self.eval_args(frame, &c.arguments);
            let written: BTreeSet<D> = args.iter().flat_map(Val::data).collect();
            let d = self.store_datum(chain);
            self.store_write(frame, &chain.0, d, written);
            return Val::Unknown;
        }
        if let Some(t) = callee.and_then(|v| self.target(v)) {
            let args = self.eval_args(frame, &c.arguments);
            return self.invoke(frame, t, args);
        }
        let method = match &c.callee {
            Expression::StaticMemberExpression(m) => Some(m),
            _ => None,
        };
        if let Some(m) = method
            && MUTATORS.contains(&m.property.name.as_str())
        {
            let args = self.eval_args(frame, &c.arguments);
            let written: BTreeSet<D> = args.iter().flat_map(Val::data).collect();
            if let Some(chain) = self.store_chain(frame, &m.object) {
                let d = self.store_datum(&chain);
                self.store_write(frame, &chain.0, d, written);
                return Val::Unknown;
            }
            let target = self.eval(frame, &m.object).data();
            self.mutate(frame, target.clone(), written);
            return Val::Data(target);
        }
        let receiver = match method {
            Some(m) => self.eval(frame, &m.object).data(),
            None => BTreeSet::new(),
        };
        let args = self.eval_args(frame, &c.arguments);
        // Outside the workspace and in no catalog: the asker creates the result (Rule 1.6).
        let mut deps = receiver.clone();
        deps.extend(args.iter().flat_map(Val::data));
        let result = self.fresh(frame, c.span.start, deps);
        // A callback passed to it runs here: an array method hands it the elements, anything
        // else the call's own result (`canvas.toBlob((blob) => …)`).
        let elementwise =
            method.is_some_and(|m| ELEMENT_CALLBACKS.contains(&m.property.name.as_str()));
        for a in &args {
            let Some(t) = self.target(a.clone()) else {
                continue;
            };
            let arg = if elementwise {
                Val::Data(
                    receiver
                        .iter()
                        .map(|r| self.part(*r, "[]", true, &Ty::default()))
                        .collect(),
                )
            } else {
                Val::one(result)
            };
            let out = self.invoke(frame, t, vec![arg]).data();
            let out: Vec<D> = out.into_iter().filter(|d| *d != result).collect();
            self.data[result].deps.extend(out);
        }
        Val::one(result)
    }

    /// Tier 2: the workspace function behind the type of the value at `start`, when the
    /// checker names exactly one.
    fn resolve_tier2(&mut self, frame: &Frame, start: u32) -> Option<Val> {
        let tsgo = self.tsgo.as_mut()?;
        let file = &self.ws.files[frame.file];
        let pos = utf16_offset(file.text, start as usize);
        let decls = tsgo
            .callee_declarations(&self.root.join(&file.rel), pos)
            .ok()?;
        let mut found = None;
        for d in decls {
            let rel = d
                .path
                .strip_prefix(self.root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            let idx = self.ws.files.iter().position(|f| f.rel == rel)?;
            let suffix = format!(".{}", d.name);
            let mut names = self.ws.files[idx]
                .fns
                .keys()
                .filter(|k| **k == d.name || k.ends_with(&suffix));
            let name = names.next()?.clone();
            if names.next().is_some() || found.replace(Val::Func(idx, name)).is_some() {
                return None;
            }
        }
        found
    }

    /// Enters a function. A function of another box is an exchange (Rule 1); a closure of
    /// this box runs inline and its effects stay in this box.
    fn invoke(&mut self, frame: &mut Frame, t: Target<'a>, args: Vec<Val>) -> Val {
        let inline = t.box_id == frame.box_id;
        if inline && self.inline_depth >= MAX_INLINE {
            return Val::Unknown;
        }
        if !inline && (self.stack.contains(&t.box_id) || self.stack.len() >= MAX_DEPTH) {
            return Val::Unknown;
        }
        let given: BTreeSet<D> = args.iter().flat_map(Val::data).collect();
        let mut callee = Frame::new(t.file, t.box_id.clone());
        callee.locals = t.env;
        for (i, p) in t.def.params().items.iter().enumerate() {
            let v = args.get(i).cloned().unwrap_or(Val::Unknown);
            self.bind_pattern(
                &mut callee,
                &p.pattern,
                v,
                &ann_ty(&p.type_annotation),
                Bind::Param,
            );
        }
        callee.inset.extend(&given);
        if inline {
            callee.inset.extend(&frame.inset);
            self.inline_depth += 1;
        } else {
            self.stack.push(t.box_id.clone());
        }
        self.exec_body(&mut callee, t.def);
        if inline {
            self.inline_depth -= 1;
        } else {
            self.stack.pop();
        }
        let result = match callee.ret.as_slice() {
            [single @ (Val::Closure(_) | Val::Func(..) | Val::Group(..))] => single.clone(),
            rets => Val::Data(rets.iter().flat_map(Val::data).collect()),
        };
        if inline {
            for (d, from) in callee.updated {
                frame.updated.entry(d).or_default().extend(from);
            }
            frame.inset.extend(callee.inset);
            frame.delivered.extend(callee.delivered);
            return result;
        }
        let mut got = result.data();
        // An update is part of the result for every caller that passed the datum in (Rule 5.4).
        for (d, from) in std::mem::take(&mut callee.updated) {
            self.updates
                .entry((t.box_id.clone(), d))
                .or_default()
                .extend(from.iter().copied());
            if given.contains(&d) {
                got.insert(d);
            }
            if self.data[d].created_in.as_deref() != Some(frame.box_id.as_str()) {
                let r = self.resolve_in(frame, &from);
                frame.updated.entry(d).or_default().extend(r);
            }
        }
        // Delivered data are got back all the way up to the use case's actor (Rule 6.3).
        got.extend(&callee.delivered);
        frame.delivered.extend(&callee.delivered);
        self.exchange(&frame.box_id, &t.box_id, given, got.clone());
        frame.inset.extend(&got);
        result
    }

    /// Runs one event handler as its own use case, actor User (Rule 6.2).
    fn run_handler(&mut self, h: &Handler) {
        self.case += 1;
        let Some(t) = self.target(Val::Closure(h.closure)) else {
            return;
        };
        let event = &h.prop[2..];
        let ev = self.event_datum(&h.site, event);
        self.actors
            .push(format!("actor User : dom-event {} {}", h.prop, h.site));
        let mut frame = Frame::new(t.file, t.box_id.clone());
        frame.locals = t.env;
        if let Some(p) = t.def.params().items.first() {
            self.bind_pattern(
                &mut frame,
                &p.pattern,
                Val::one(ev),
                &Ty::default(),
                Bind::Param,
            );
        }
        frame.inset.insert(ev);
        self.stack = vec![t.box_id.clone()];
        self.exec_body(&mut frame, t.def);
        for (d, from) in std::mem::take(&mut frame.updated) {
            self.updates
                .entry((t.box_id.clone(), d))
                .or_default()
                .extend(from);
        }
        let got = frame.delivered.clone();
        self.exchange("actor:User", &t.box_id, BTreeSet::from([ev]), got);
    }

    // ----- writing the trace -----

    fn label(&self, d: D) -> String {
        let datum = &self.data[d];
        let base = datum
            .name
            .clone()
            .or_else(|| datum.literal.clone())
            .unwrap_or_else(|| "?".into());
        if datum.optional {
            format!("{base}?")
        } else {
            base
        }
    }

    fn set(&self, ds: &BTreeSet<D>) -> String {
        let labels: BTreeSet<String> = ds
            .iter()
            .filter(|d| !self.called.contains(d))
            .map(|d| self.label(*d))
            .collect();
        if labels.is_empty() {
            EMPTY_SET.to_string()
        } else {
            format!("{{{}}}", labels.into_iter().collect::<Vec<_>>().join(", "))
        }
    }

    /// The box containing `b` at `level` (Rule 10.1): a file holds its functions and stores,
    /// a folder its files. Actors stay themselves.
    fn container(b: &str, level: Level) -> String {
        if level == Level::Function || b.starts_with("actor:") {
            return b.to_string();
        }
        let file = b.strip_prefix("store:").unwrap_or(b);
        let file = file.split_once('#').map_or(file, |(f, _)| f);
        match level {
            Level::File => file.to_string(),
            _ => match file.rsplit_once('/') {
                Some((dir, _)) => format!("{dir}/"),
                None => "./".to_string(),
            },
        }
    }

    /// Dependencies of a creation, traced through data local to `cont` to box-level data
    /// (Rule 4.1). A loop element is traced to its collection unless it crosses an exchange
    /// in the use case where the creation happened (Rule 4.4).
    #[allow(clippy::too_many_arguments)]
    fn resolve(
        &self,
        dep: D,
        owner: D,
        cont: &str,
        level: Level,
        ctx: &Shown,
        seen: &mut BTreeSet<D>,
        out: &mut BTreeSet<D>,
    ) {
        if dep == owner || !seen.insert(dep) || self.called.contains(&dep) {
            return;
        }
        let datum = &self.data[dep];
        let case = self.data[owner].case;
        if let Some((parent, true)) = datum.part_of
            && !ctx.by_case.get(case).is_some_and(|c| c.contains(&dep))
        {
            return self.resolve(parent, owner, cont, level, ctx, seen, out);
        }
        if datum.literal.is_some() && datum.name.is_none() {
            return;
        }
        let local = datum.part_of.is_none()
            && datum
                .created_in
                .as_deref()
                .is_some_and(|b| Self::container(b, level) == cont)
            && !ctx.any.contains(&dep);
        if local {
            for d in datum.deps.clone() {
                self.resolve(d, owner, cont, level, ctx, seen, out);
            }
            return;
        }
        out.insert(dep);
    }

    /// Rule 8.4: the data on the lineage of the use cases' outputs (what actors get back,
    /// deliveries, store writes), and which exchanges carry them or lead to a box that does.
    fn lineage(&self) -> (BTreeSet<D>, Vec<bool>) {
        let mut todo: Vec<D> = Vec::new();
        for x in &self.exchanges {
            if x.asker.starts_with("actor:") {
                todo.extend(&x.got);
            }
        }
        for ds in self.delivers.values() {
            todo.extend(ds);
        }
        for ((_, d), from) in &self.store_updates {
            todo.push(*d);
            todo.extend(from);
        }
        let mut made_from: HashMap<D, Vec<D>> = HashMap::new();
        for ((_, d), from) in self.updates.iter().chain(&self.store_updates) {
            made_from.entry(*d).or_default().extend(from);
        }
        let mut lin = BTreeSet::new();
        while let Some(d) = todo.pop() {
            if !lin.insert(d) {
                continue;
            }
            let datum = &self.data[d];
            todo.extend(&datum.deps);
            if let Some((parent, _)) = datum.part_of {
                todo.push(parent);
            }
            if let Some(from) = made_from.get(&d) {
                todo.extend(from);
            }
        }
        let carries = |x: &Exchange| {
            x.given
                .iter()
                .chain(&x.got)
                .any(|d| lin.contains(d) && !self.called.contains(d))
        };
        let mut kept: Vec<bool> = self
            .exchanges
            .iter()
            .map(|x| {
                x.asker.starts_with("actor:")
                    || (x.answerer.starts_with("store:") && !x.given.is_empty())
                    || carries(x)
            })
            .collect();
        // A call leading to a box that does kept work is kept too.
        let mut busy: HashSet<String> = self.delivers.keys().cloned().collect();
        for (d, datum) in self.data.iter().enumerate() {
            if let Some(b) = &datum.created_in
                && lin.contains(&d)
            {
                busy.insert(b.clone());
            }
        }
        for (b, _) in self.updates.keys() {
            busy.insert(b.clone());
        }
        loop {
            for (i, x) in self.exchanges.iter().enumerate() {
                if kept[i] {
                    busy.insert(x.asker.clone());
                }
            }
            let mut changed = false;
            for (i, x) in self.exchanges.iter().enumerate() {
                if !kept[i] && busy.contains(&x.answerer) {
                    kept[i] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        (lin, kept)
    }

    /// Rule 9.1: for each function box, Out ⊆ In ∪ Reads ∪ Creates ∪ Updates.
    fn balance(&self, kept: &[bool]) -> BTreeSet<(String, String)> {
        let mut ins: BTreeMap<&str, BTreeSet<D>> = BTreeMap::new();
        let mut outs: BTreeMap<&str, BTreeSet<D>> = BTreeMap::new();
        for (x, _) in self.exchanges.iter().zip(kept).filter(|(_, k)| **k) {
            ins.entry(&x.answerer).or_default().extend(&x.given);
            ins.entry(&x.asker).or_default().extend(&x.got);
            outs.entry(&x.asker).or_default().extend(&x.given);
            outs.entry(&x.answerer).or_default().extend(&x.got);
        }
        for (b, ds) in &self.delivers {
            outs.entry(b).or_default().extend(ds);
        }
        let mut gaps = BTreeSet::new();
        for (b, out) in &outs {
            if b.starts_with("actor:") || b.starts_with("store:") {
                continue;
            }
            let empty = BTreeSet::new();
            let inset = ins.get(b).unwrap_or(&empty);
            let reads = self.reads.get(*b).unwrap_or(&empty);
            let covered = |d: D| {
                let mut cur = Some(d);
                while let Some(c) = cur {
                    let datum = &self.data[c];
                    if inset.contains(&c)
                        || reads.contains(&c)
                        || datum.created_in.as_deref() == Some(*b)
                        || self.updates.contains_key(&(b.to_string(), c))
                        || (datum.literal.is_some() && datum.name.is_none())
                    {
                        return true;
                    }
                    cur = datum.part_of.map(|(p, _)| p);
                }
                false
            };
            let missing: BTreeSet<D> = out
                .iter()
                .copied()
                .filter(|d| !self.called.contains(d) && !covered(*d))
                .collect();
            if !missing.is_empty() {
                gaps.insert((b.to_string(), format!("unbalanced {}", self.set(&missing))));
            }
        }
        gaps
    }

    fn trace(&self, level: Level) -> Trace {
        let c = |b: &str| Self::container(b, level);
        let (lin, kept) = self.lineage();
        let mut lines = self.actors.clone();
        let mut ctx = Shown::default();
        for (x, _) in self.exchanges.iter().zip(&kept).filter(|(_, k)| **k) {
            let (asker, answerer) = (c(&x.asker), c(&x.answerer));
            if asker == answerer {
                continue;
            }
            if ctx.by_case.len() <= x.case {
                ctx.by_case.resize(x.case + 1, BTreeSet::new());
            }
            for d in x
                .given
                .iter()
                .chain(&x.got)
                .filter(|d| !self.called.contains(d))
            {
                ctx.by_case[x.case].insert(*d);
                ctx.any.insert(*d);
            }
            lines.push(format!(
                "exchange {asker} -> {answerer} : {} -> {}",
                self.set(&x.given),
                self.set(&x.got)
            ));
        }
        for ds in self.delivers.values() {
            ctx.any.extend(ds);
        }
        // A datum whose part crosses counts as crossing for its own creation (Rule 4.2).
        for d in ctx.any.clone() {
            let mut p = self.data[d].part_of;
            while let Some((parent, _)) = p {
                ctx.any.insert(parent);
                p = self.data[parent].part_of;
            }
        }
        let mut shown: BTreeSet<D> = ctx.by_case.iter().flatten().copied().collect();
        for (d, datum) in self.data.iter().enumerate() {
            let Some(b) = &datum.created_in else { continue };
            if !ctx.any.contains(&d)
                || !lin.contains(&d)
                || datum.part_of.is_some()
                || datum.opaque
                || self.called.contains(&d)
                || (datum.literal.is_some() && datum.name.is_none())
            {
                continue;
            }
            let cont = c(b);
            let mut deps = datum.deps.clone();
            if level != Level::Function {
                // Created and updated inside one closed box: one creation (Rule 10.4).
                for ((ub, ud), from) in &self.updates {
                    if *ud == d && c(ub) == cont {
                        deps.extend(from);
                    }
                }
            }
            let mut from = BTreeSet::new();
            let mut seen = BTreeSet::new();
            for dep in &deps {
                self.resolve(*dep, d, &cont, level, &ctx, &mut seen, &mut from);
            }
            shown.insert(d);
            shown.extend(&from);
            let one = self.set(&BTreeSet::from([d]));
            lines.push(if from.is_empty() {
                format!("annotate {cont} : creates {one}")
            } else {
                format!("annotate {cont} : creates {one} from {}", self.set(&from))
            });
        }
        let mut reads: BTreeMap<String, BTreeSet<D>> = BTreeMap::new();
        for (b, ds) in &self.reads {
            let cont = c(b);
            for d in ds {
                let inside = self.data[*d].store.as_deref().is_some_and(|s| c(s) == cont);
                if lin.contains(d) && !inside {
                    reads.entry(cont.clone()).or_default().insert(*d);
                }
            }
        }
        for (b, ds) in &reads {
            shown.extend(ds);
            lines.push(format!("annotate {b} : reads {}", self.set(ds)));
        }
        let mut delivers: BTreeMap<String, BTreeSet<D>> = BTreeMap::new();
        for (b, ds) in &self.delivers {
            delivers.entry(c(b)).or_default().extend(ds);
        }
        for (b, ds) in &delivers {
            shown.extend(ds);
            lines.push(format!("annotate {b} : delivers {}", self.set(ds)));
        }
        let mut updates: BTreeMap<(String, D), BTreeSet<D>> = BTreeMap::new();
        for ((b, d), from) in self.updates.iter().chain(&self.store_updates) {
            let cont = c(b);
            if !lin.contains(d) {
                continue;
            }
            let created_here = self.data[*d].created_in.as_deref().map(&c) == Some(cont.clone());
            if level != Level::Function && created_here {
                continue;
            }
            let entry = updates.entry((cont.clone(), *d)).or_default();
            if level == Level::Function {
                entry.extend(from);
            } else {
                let mut seen = BTreeSet::new();
                for f in from {
                    self.resolve(*f, *d, &cont, level, &ctx, &mut seen, entry);
                }
            }
        }
        for ((b, d), from) in &updates {
            shown.insert(*d);
            shown.extend(from);
            lines.push(format!(
                "annotate {b} : updates {} from {}",
                self.set(&BTreeSet::from([*d])),
                self.set(from)
            ));
        }
        for d in &shown {
            let datum = &self.data[*d];
            if let Some((parent, _)) = datum.part_of {
                lines.push(format!(
                    "part {} of {}",
                    self.label(*d).trim_end_matches('?'),
                    self.label(parent).trim_end_matches('?')
                ));
            }
            let Some(name) = &datum.name else { continue };
            if level == Level::Function && datum.locals.iter().any(|(_, l)| l != name) {
                let mut pairs: Vec<String> = datum
                    .locals
                    .iter()
                    .map(|(b, l)| format!("{b}={l}"))
                    .collect();
                pairs.sort();
                lines.push(format!("name {name} : {}", pairs.join(" ")));
            }
        }
        let gaps: BTreeSet<String> = self
            .gaps
            .iter()
            .chain(&self.balance(&kept))
            .map(|(b, rest)| format!("gap {} : {rest}", c(b)))
            .collect();
        lines.extend(gaps);
        let text = lines.join("\n");
        Trace::parse(&text)
            .expect("analyzer wrote an invalid trace line")
            .canonical()
    }
}

/// Which data cross an exchange: in each use case, and in any (with the parents of parts).
#[derive(Default)]
struct Shown {
    by_case: Vec<BTreeSet<D>>,
    any: BTreeSet<D>,
}
