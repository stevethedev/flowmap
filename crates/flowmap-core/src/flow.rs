//! Stages 4 to 6 for one use case: walks the call tree from the entry in execution order,
//! tracking which datum each value is (Rule 2), and records exchanges (Rule 1), store reads
//! and writes (Rule 3), creations with their dependencies (Rule 4) and in-place updates,
//! carried back to every caller that passed the datum in (Rule 5). Then writes the trace.

use oxc_ast::ast::*;
use oxc_span::GetSpan;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::trace::{EMPTY_SET, Trace};
use crate::workspace::{FnDef, MUTATORS, Workspace};
use crate::{AnalyzeError, Entry};

type D = usize;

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

#[derive(Clone, PartialEq, Eq, Hash)]
enum Origin {
    Site(usize, u32),
    Part(D, String),
    Entry(usize),
    Store(String),
}

#[derive(Default)]
struct Datum {
    /// Name from the first binding along the flow (Rule 2.2, 2.3).
    name: Option<String>,
    /// Source text of a literal; names it when nothing binds it (Rule 2.4).
    literal: Option<String>,
    /// `Some((parent, is_element))` for projections (Rule 4.4).
    part_of: Option<(D, bool)>,
    /// Box that created it; `None` when an actor gave it.
    created_in: Option<String>,
    deps: BTreeSet<D>,
    optional: bool,
    /// Declared type, from the first annotation that describes it.
    ty: Ty,
    /// Each box's own name for it, first binding per box (Rule 2.8).
    locals: Vec<(String, String)>,
    /// The store box holding it, for store data and their parts (Rule 3).
    store: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bind {
    Var,
    Param,
    Key,
}

#[derive(Clone)]
enum Val {
    Data(BTreeSet<D>),
    /// An object literal not yet stored anywhere: expands when passed as an argument (Rule 2.5).
    Group(Vec<(String, Val)>, usize, u32),
    Func(usize, String),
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
        }
    }
}

/// A store access path: store box, root field, properties below it.
type Chain = (String, String, Vec<String>);

struct Exchange {
    asker: String,
    answerer: String,
    given: BTreeSet<D>,
    got: BTreeSet<D>,
}

struct Run<'w, 'a> {
    ws: &'w Workspace<'a>,
    data: Vec<Datum>,
    intern: HashMap<Origin, D>,
    exchanges: Vec<Exchange>,
    stack: Vec<String>,
    reads: BTreeMap<String, BTreeSet<D>>,
    updates: BTreeMap<(String, D), BTreeSet<D>>,
    store_updates: BTreeMap<(String, D), BTreeSet<D>>,
}

const MAX_DEPTH: usize = 64;

pub fn run(ws: &Workspace, entry: &Entry) -> Result<Trace, AnalyzeError> {
    let (file, def) = ws
        .find(&entry.entry)
        .ok_or(AnalyzeError::EntryNotFound(entry.entry.clone()))?;
    let mut r = Run {
        ws,
        data: Vec::new(),
        intern: HashMap::new(),
        exchanges: Vec::new(),
        stack: vec![entry.entry.clone()],
        reads: BTreeMap::new(),
        updates: BTreeMap::new(),
        store_updates: BTreeMap::new(),
    };
    let actor_box = format!("actor:{}", entry.actor);
    let mut frame = Frame::new(file, entry.entry.clone());
    // The actor gives the entry's parameters (Rule 1.8).
    let mut given = BTreeSet::new();
    for (i, p) in def.params().items.iter().enumerate() {
        let ty = ann_ty(&p.type_annotation);
        let d = r.datum(Origin::Entry(i));
        r.data[d].optional = p.optional || ty.optional;
        given.insert(d);
        r.bind_pattern(&mut frame, &p.pattern, Val::one(d), &ty, Bind::Param);
    }
    frame.inset.extend(&given);
    r.exec_body(&mut frame, def);
    let mut got: BTreeSet<D> = frame.ret.iter().flat_map(Val::data).collect();
    for (d, from) in std::mem::take(&mut frame.updated) {
        r.updates
            .entry((entry.entry.clone(), d))
            .or_default()
            .extend(from);
        if given.contains(&d) {
            got.insert(d);
        }
    }
    r.exchanges.push(Exchange {
        asker: actor_box,
        answerer: entry.entry.clone(),
        given,
        got,
    });
    Ok(r.trace(entry))
}

impl<'a> Run<'_, 'a> {
    fn datum(&mut self, origin: Origin) -> D {
        if let Some(d) = self.intern.get(&origin) {
            return *d;
        }
        let d = self.data.len();
        self.data.push(Datum::default());
        self.intern.insert(origin, d);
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

    /// The access path of `e` when it reads a store: `this.field.a.b` in a method, or a
    /// module store binding `name.a.b` (Rule 3).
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
        self.exchanges.push(Exchange {
            asker: frame.box_id.clone(),
            answerer: chain.0.clone(),
            given: BTreeSet::new(),
            got: BTreeSet::from([d]),
        });
        self.reads
            .entry(frame.box_id.clone())
            .or_default()
            .insert(d);
        frame.inset.insert(d);
        Val::one(d)
    }

    fn store_write(&mut self, frame: &Frame, store: &str, d: D, written: BTreeSet<D>) {
        self.exchanges.push(Exchange {
            asker: frame.box_id.clone(),
            answerer: store.to_string(),
            given: written.clone(),
            got: BTreeSet::new(),
        });
        self.store_updates
            .entry((store.to_string(), d))
            .or_default()
            .extend(written);
    }

    /// `ds` are changed in place with `from` written in (Rule 5.2).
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

    fn exec(&mut self, frame: &mut Frame, stmt: &Statement) {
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
            Statement::IfStatement(i) => {
                self.eval(frame, &i.test);
                self.exec(frame, &i.consequent);
                if let Some(alt) = &i.alternate {
                    self.exec(frame, alt);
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

    fn declare(&mut self, frame: &mut Frame, v: &VariableDeclaration) {
        for d in &v.declarations {
            let val = match &d.init {
                Some(init) => self.eval(frame, init),
                None => Val::Unknown,
            };
            let val = self.materialize(frame, val);
            let ty = ann_ty(&d.type_annotation);
            self.bind_pattern(frame, &d.id, val, &ty, Bind::Var);
        }
    }

    fn literal(&mut self, frame: &Frame, span: oxc_span::Span) -> Val {
        let text = &self.ws.files[frame.file].text[span.start as usize..span.end as usize];
        let d = self.fresh(frame, span.start, BTreeSet::new());
        self.data[d].literal.get_or_insert_with(|| text.to_string());
        Val::one(d)
    }

    fn eval(&mut self, frame: &mut Frame, e: &Expression) -> Val {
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
                if let Some(v) = frame.locals.get(name) {
                    return v.clone();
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
            Expression::AssignmentExpression(a) => {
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
                                let add: Vec<D> =
                                    right.data().into_iter().filter(|x| *x != d).collect();
                                self.data[d].deps.extend(add);
                            }
                        }
                    }
                }
                right
            }
            _ => Val::Unknown,
        }
    }

    fn eval_args(&mut self, frame: &mut Frame, args: &[Argument]) -> Vec<Val> {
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

    fn call(&mut self, frame: &mut Frame, c: &CallExpression) -> Val {
        let callee = match &c.callee {
            Expression::Identifier(id) => match frame.locals.get(id.name.as_str()) {
                Some(Val::Func(f, n)) => Some((*f, n.clone())),
                Some(_) => None,
                None => self.ws.resolve(frame.file, id.name.as_str()),
            },
            Expression::StaticMemberExpression(m)
                if matches!(m.object, Expression::ThisExpression(_)) =>
            {
                frame.class.as_ref().and_then(|class| {
                    let n = format!("{class}.{}", m.property.name);
                    self.ws.files[frame.file]
                        .fns
                        .contains_key(&n)
                        .then_some((frame.file, n))
                })
            }
            _ => None,
        };
        if callee.is_none()
            && let Expression::StaticMemberExpression(m) = &c.callee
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
        let receiver = match &c.callee {
            Expression::StaticMemberExpression(m) if callee.is_none() => {
                self.eval(frame, &m.object).data()
            }
            _ => BTreeSet::new(),
        };
        let args = self.eval_args(frame, &c.arguments);
        match callee {
            Some((file, name)) => self.call_ws(frame, file, &name, args),
            None => {
                // Outside the workspace and in no catalog: the asker creates the result (Rule 1.6).
                let mut deps = receiver;
                deps.extend(args.iter().flat_map(Val::data));
                Val::one(self.fresh(frame, c.span.start, deps))
            }
        }
    }

    fn call_ws(&mut self, frame: &mut Frame, file: usize, name: &str, args: Vec<Val>) -> Val {
        let box_id = self.ws.box_id(file, name);
        if self.stack.contains(&box_id) || self.stack.len() >= MAX_DEPTH {
            return Val::Unknown;
        }
        let Some(&def) = self.ws.files[file].fns.get(name) else {
            return Val::Unknown;
        };
        let given: BTreeSet<D> = args.iter().flat_map(Val::data).collect();
        let mut callee = Frame::new(file, box_id.clone());
        for (i, p) in def.params().items.iter().enumerate() {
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
        self.stack.push(box_id.clone());
        self.exec_body(&mut callee, def);
        self.stack.pop();
        let mut got: BTreeSet<D> = callee.ret.iter().flat_map(Val::data).collect();
        // An update is part of the result for every caller that passed the datum in (Rule 5.4).
        for (d, from) in std::mem::take(&mut callee.updated) {
            self.updates
                .entry((box_id.clone(), d))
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
        frame.inset.extend(&got);
        self.exchanges.push(Exchange {
            asker: frame.box_id.clone(),
            answerer: box_id,
            given,
            got: got.clone(),
        });
        Val::Data(got)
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
        let labels: BTreeSet<String> = ds.iter().map(|d| self.label(*d)).collect();
        if labels.is_empty() {
            EMPTY_SET.to_string()
        } else {
            format!("{{{}}}", labels.into_iter().collect::<Vec<_>>().join(", "))
        }
    }

    /// Dependencies of a creation, traced through locals to box-level data (Rule 4.1).
    fn resolve(
        &self,
        dep: D,
        owner: D,
        crosses: &BTreeSet<D>,
        seen: &mut BTreeSet<D>,
        out: &mut BTreeSet<D>,
    ) {
        if dep == owner || !seen.insert(dep) {
            return;
        }
        let datum = &self.data[dep];
        if let Some((parent, true)) = datum.part_of
            && !crosses.contains(&dep)
        {
            return self.resolve(parent, owner, crosses, seen, out);
        }
        let unnamed_constant = datum.literal.is_some() && datum.name.is_none();
        if unnamed_constant {
            return;
        }
        let local = datum.part_of.is_none()
            && datum.created_in == self.data[owner].created_in
            && !crosses.contains(&dep);
        if local {
            for d in datum.deps.clone() {
                self.resolve(d, owner, crosses, seen, out);
            }
            return;
        }
        out.insert(dep);
    }

    fn trace(&self, entry: &Entry) -> Trace {
        let mut lines = vec![format!("actor {} : entry {}", entry.actor, entry.entry)];
        let mut crosses = BTreeSet::new();
        for x in &self.exchanges {
            crosses.extend(&x.given);
            crosses.extend(&x.got);
            lines.push(format!(
                "exchange {} -> {} : {} -> {}",
                x.asker,
                x.answerer,
                self.set(&x.given),
                self.set(&x.got)
            ));
        }
        let mut shown = crosses.clone();
        for (d, datum) in self.data.iter().enumerate() {
            let Some(b) = &datum.created_in else { continue };
            if !crosses.contains(&d) || datum.part_of.is_some() {
                continue;
            }
            if datum.literal.is_some() && datum.name.is_none() {
                continue;
            }
            let mut from = BTreeSet::new();
            let mut seen = BTreeSet::new();
            for dep in &datum.deps {
                self.resolve(*dep, d, &crosses, &mut seen, &mut from);
            }
            shown.extend(&from);
            let line = if from.is_empty() {
                format!("annotate {b} : creates {}", self.set(&BTreeSet::from([d])))
            } else {
                format!(
                    "annotate {b} : creates {} from {}",
                    self.set(&BTreeSet::from([d])),
                    self.set(&from)
                )
            };
            lines.push(line);
        }
        for (b, ds) in &self.reads {
            shown.extend(ds);
            lines.push(format!("annotate {b} : reads {}", self.set(ds)));
        }
        for ((b, d), from) in self.updates.iter().chain(&self.store_updates) {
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
            if datum.locals.iter().any(|(_, l)| l != name) {
                let mut pairs: Vec<String> = datum
                    .locals
                    .iter()
                    .map(|(b, l)| format!("{b}={l}"))
                    .collect();
                pairs.sort();
                lines.push(format!("name {name} : {}", pairs.join(" ")));
            }
        }
        let text = lines.join("\n");
        Trace::parse(&text)
            .expect("analyzer wrote an invalid trace line")
            .canonical()
    }
}
