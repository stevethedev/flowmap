//! The walk through a use case (Rules 1, 2 and 4). From the entry function, each call to a workspace function
//! is an exchange and is entered with its parameters bound to what the caller gave. Each value keeps the datum
//! it came from, named by its first binding, and a box's own names for it are recorded. Destructuring makes
//! parts, a loop's element is a part of its collection, and a call that leaves the workspace makes its result
//! from what it is given (Rule 1.6). Nothing runs: the syntax tree is read, and macros are never expanded.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use flowmap_model::model::{D, Datum, Exchange, Parts};
use proc_macro2::Span;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{BinOp, Block, Expr, FnArg, ImplItem, Item, Member, Pat, Signature, Stmt, Token, TraitItem, UnOp};

use crate::facts::{self, FnFact, line_of, name_of};
use crate::resolve::{Callee, Index, ModKey};

/// Calls deeper than this are cut off with a `depth-limit` gap (Rule 9), until walks are summarized (Rule 5.1).
const MAX_DEPTH: usize = 24;

/// At most this many function bodies are walked for one use case: without summaries a function is walked once
/// for each call path that reaches it.
const MAX_WALKS: usize = 20_000;

/// Methods that hand back the value they are called on, the same datum (Rule 2.1).
const SAME: [&str; 19] = [
    "as_deref",
    "as_mut",
    "as_ref",
    "as_slice",
    "as_str",
    "borrow",
    "borrow_mut",
    "clone",
    "cloned",
    "copied",
    "deref",
    "expect",
    "into",
    "into_iter",
    "iter",
    "iter_mut",
    "to_owned",
    "unwrap",
    "unwrap_or_default",
];

/// Calls that wrap their argument and hand it back: the same datum (Rule 2.1).
const WRAPPERS: [&str; 3] = ["Some", "Ok", "Err"];

/// Types whose methods and constructors hold one value: `Box::new(x)` is `x`, a `Box<Order>` is an `Order`.
const HOLDERS: [&str; 9] = ["Arc", "Box", "Cell", "Cow", "Mutex", "Pin", "Rc", "RefCell", "RwLock"];

/// What an expression evaluates to: its data, the type it was written or found with, and, for a struct, what
/// each field holds.
#[derive(Clone, Debug, Default)]
pub(crate) struct Value {
    pub(crate) data: BTreeSet<D>,
    pub(crate) ty: Option<String>,
    fields: BTreeMap<String, Self>,
}

impl Value {
    fn of(d: D) -> Self {
        Self { data: BTreeSet::from([d]), ..Self::default() }
    }

    pub(crate) fn typed(d: D, ty: Option<String>) -> Self {
        Self { ty, ..Self::of(d) }
    }

    /// Either this or `other`: the data of both, the type both agree on.
    fn or(mut self, other: Self) -> Self {
        self.data.extend(other.data);
        if self.ty != other.ty {
            self.ty = self.ty.or(other.ty);
        }
        for (k, v) in other.fields {
            let merged = match self.fields.remove(&k) {
                Some(mine) => mine.or(v),
                None => v,
            };
            self.fields.insert(k, merged);
        }
        self
    }
}

/// One function running: its box, where its names are read from, and what its locals hold.
struct Frame {
    id: String,
    file: String,
    module: ModKey,
    owner: Option<String>,
    /// The function's type parameters: a value of one of these types may be any type.
    generics: BTreeSet<String>,
    env: BTreeMap<String, Value>,
    /// What its `return`s hand back.
    returned: Value,
}

/// One use case's walk: what it found so far.
pub(crate) struct Walk<'w> {
    index: &'w Index<'w>,
    texts: BTreeMap<&'w str, &'w str>,
    parsed: BTreeMap<String, Option<Rc<syn::File>>>,
    /// A number for each file, for telling calls apart (Rule 1.19).
    file_ids: BTreeMap<String, usize>,
    /// Each part made, by its parent and key: one datum however often it is taken apart.
    made_parts: BTreeMap<(D, String), D>,
    /// The boxes running, outermost first.
    stack: Vec<String>,
    walks: usize,
    pub(crate) parts: Parts,
}

impl<'w> Walk<'w> {
    pub(crate) fn new(index: &'w Index<'w>, texts: BTreeMap<&'w str, &'w str>) -> Self {
        Self {
            index,
            texts,
            parsed: BTreeMap::new(),
            file_ids: BTreeMap::new(),
            made_parts: BTreeMap::new(),
            stack: Vec::new(),
            walks: 0,
            parts: Parts::default(),
        }
    }

    /// Runs the entry `callee` with `env` its parameters; what it hands back.
    pub(crate) fn enter(&mut self, callee: &Callee<'w>, env: BTreeMap<String, Value>) -> Value {
        let Some(file) = self.parse(callee.file) else { return Value::default() };
        let Some((sig, block)) = find(&file.items, &callee.fact.scope, callee.fact) else { return Value::default() };
        let mut frame = Self::frame(callee, sig);
        frame.env = env;
        self.body(frame, block)
    }

    /// A new datum: an entry's parameter, which the actor gives.
    pub(crate) fn given(&mut self, datum: Datum) -> D {
        self.parts.data.push(datum);
        self.parts.data.len() - 1
    }

    fn frame(callee: &Callee<'w>, sig: &Signature) -> Frame {
        Frame {
            id: callee.id.clone(),
            file: callee.file.to_owned(),
            module: callee.module.clone(),
            owner: callee.fact.owner.clone(),
            generics: sig.generics.type_params().map(|p| name_of(&p.ident)).collect(),
            env: BTreeMap::new(),
            returned: Value::default(),
        }
    }

    fn body(&mut self, mut frame: Frame, block: &Block) -> Value {
        self.parts.code.entry(frame.id.clone()).or_insert_with(|| format!("{}:{}", frame.file, line_of(block.span())));
        self.stack.push(frame.id.clone());
        self.walks += 1;
        let tail = self.block(&mut frame, block);
        self.stack.pop();
        frame.returned.or(tail)
    }

    fn parse(&mut self, file: &str) -> Option<Rc<syn::File>> {
        if let Some(parsed) = self.parsed.get(file) {
            return parsed.clone();
        }
        let parsed = self.texts.get(file).and_then(|text| syn::parse_file(text).ok()).map(Rc::new);
        self.parsed.insert(file.to_owned(), parsed.clone());
        parsed
    }

    /// The call `callee`, made in `frame` with `args` (a method's receiver first): an exchange (Rule 1.1), and
    /// the callee walked unless it is already running (Rule 1.12) or the walk is too deep.
    fn call(&mut self, frame: &Frame, callee: &Callee<'w>, args: Vec<Value>, span: Span) -> Value {
        let given: BTreeSet<D> = args.iter().flat_map(|a| a.data.iter().copied()).collect();
        let got = if self.stack.contains(&callee.id) {
            Value::default()
        } else if self.stack.len() >= MAX_DEPTH || self.walks >= MAX_WALKS {
            self.parts.gaps.insert((frame.id.clone(), format!("depth-limit {} not entered", callee.id)));
            Value::default()
        } else {
            self.run(callee, args)
        };
        self.exchange(frame, &callee.id, given, got.data.clone(), span);
        let owner = callee.fact.owner.as_deref();
        let ty = callee.fact.ret.as_deref().map(|t| written(t, owner)).or(got.ty);
        Value { ty, ..got }
    }

    fn run(&mut self, callee: &Callee<'w>, args: Vec<Value>) -> Value {
        let Some(file) = self.parse(callee.file) else { return Value::default() };
        let Some((sig, block)) = find(&file.items, &callee.fact.scope, callee.fact) else { return Value::default() };
        let mut frame = Self::frame(callee, sig);
        for (input, arg) in sig.inputs.iter().zip(args) {
            match input {
                FnArg::Receiver(_) => {
                    let ty = arg.ty.clone().or_else(|| frame.owner.clone());
                    self.bind(&mut frame, "self", Value { ty, ..arg }, false);
                }
                FnArg::Typed(p) => {
                    let ty = Some(written(&facts::ty(&p.ty), frame.owner.as_deref()));
                    self.pattern(&mut frame, &p.pat, Value { ty, ..arg });
                }
            }
        }
        self.body(frame, block)
    }

    fn exchange(&mut self, frame: &Frame, answerer: &str, given: BTreeSet<D>, got: BTreeSet<D>, span: Span) {
        let site = (self.file_id(&frame.file), offset(span));
        self.parts.exchanges.push(Exchange {
            asker: frame.id.clone(),
            answerer: answerer.to_owned(),
            given,
            got,
            case: 0,
            when: None,
            written: None,
            site: Some(site),
            function: None,
            target: None,
            at: Some(site),
            line: Some(format!("{}:{}", frame.file, line_of(span))),
        });
    }

    fn file_id(&mut self, file: &str) -> usize {
        let next = self.file_ids.len();
        *self.file_ids.entry(file.to_owned()).or_insert(next)
    }

    /// A datum the frame's box makes at `span` from `deps`.
    fn made(&mut self, frame: &Frame, deps: BTreeSet<D>, span: Span, hint: Option<String>) -> D {
        self.parts.data.push(Datum {
            created_in: Some(frame.id.clone()),
            deps,
            at: Some(format!("{}:{}", frame.file, line_of(span))),
            site: Some(format!("{}:{}", frame.file, offset(span))),
            hint,
            ..Datum::default()
        });
        self.parts.data.len() - 1
    }

    /// A datum made from `data`, or nothing when there are none.
    fn made_from(&mut self, frame: &Frame, data: BTreeSet<D>, span: Span) -> Value {
        if data.is_empty() { Value::default() } else { Value::of(self.made(frame, data, span, None)) }
    }

    /// A literal, named by its source text until something binds it (Rule 2.4).
    fn literal(&mut self, frame: &Frame, span: Span) -> D {
        let text = self.texts.get(frame.file.as_str()).and_then(|t| t.get(span.byte_range())).map(str::to_owned);
        let d = self.made(frame, BTreeSet::new(), span, None);
        if let Some(datum) = self.parts.data.get_mut(d) {
            datum.literal.clone_from(&text);
            datum.constant = text;
        }
        d
    }

    /// The part `key` of `parent` (Rule 4.4): an element when `element`, else a field.
    fn part(&mut self, parent: D, key: &str, element: bool, optional: bool) -> D {
        if let Some(&d) = self.made_parts.get(&(parent, key.to_owned())) {
            return d;
        }
        let (at, site) = self.parts.data.get(parent).map(|p| (p.at.clone(), p.site.clone())).unwrap_or_default();
        self.parts.data.push(Datum {
            part_of: Some((parent, element)),
            part_key: Some(key.to_owned()),
            optional,
            at,
            site: site.map(|s| format!("{s}.{key}")),
            ..Datum::default()
        });
        let d = self.parts.data.len() - 1;
        self.made_parts.insert((parent, key.to_owned()), d);
        d
    }

    /// `name` holds `value` in the frame's box: each datum's first name there (Rule 2.8), and its name when it has
    /// none (Rule 2.2) unless `names` is false. A struct's fields are called `name.field` there.
    fn bind(&mut self, frame: &mut Frame, name: &str, value: Value, names: bool) {
        for (key, v) in &value.fields {
            for &d in &v.data {
                self.local(frame, d, &format!("{name}.{key}"), false);
            }
        }
        for &d in &value.data {
            self.local(frame, d, name, names);
        }
        frame.env.insert(name.to_owned(), value);
    }

    fn local(&mut self, frame: &Frame, d: D, local: &str, names: bool) {
        let Some(datum) = self.parts.data.get_mut(d) else { return };
        if names && datum.name.is_none() {
            datum.name = Some(local.to_owned());
        }
        if !datum.locals.iter().any(|(b, _)| *b == frame.id) {
            datum.locals.push((frame.id.clone(), local.to_owned()));
        }
    }

    /// Binds what a pattern takes apart: a struct's fields and a tuple's elements are parts, a slice's are
    /// elements, and `Some(x)`, `Ok(x)` and `Err(x)` are the value itself.
    fn pattern(&mut self, frame: &mut Frame, pattern: &Pat, value: Value) {
        match pattern {
            Pat::Ident(p) => {
                if let Some((_, sub)) = &p.subpat {
                    self.pattern(frame, sub, value.clone());
                }
                self.bind(frame, &name_of(&p.ident), value, true);
            }
            Pat::Type(t) => {
                let ty = Some(written(&facts::ty(&t.ty), frame.owner.as_deref()));
                self.pattern(frame, &t.pat, Value { ty, ..value });
            }
            Pat::Reference(r) => self.pattern(frame, &r.pat, value),
            Pat::Guard(g) => {
                self.pattern(frame, &g.pat, value);
                self.expr(frame, &g.guard);
            }
            Pat::Paren(p) => self.pattern(frame, &p.pat, value),
            Pat::Or(o) => {
                if let Some(first) = o.cases.first() {
                    self.pattern(frame, first, value);
                }
            }
            Pat::Struct(s) => {
                for field in &s.fields {
                    let part = self.field(frame, &value, &member(&field.member));
                    self.pattern(frame, &field.pat, part);
                }
            }
            Pat::TupleStruct(t) => {
                let wraps = t.path.segments.last().is_some_and(|s| WRAPPERS.contains(&name_of(&s.ident).as_str()));
                for (i, elem) in t.elems.iter().enumerate() {
                    let part = if wraps {
                        Value { ty: value.ty.as_deref().and_then(inner), ..value.clone() }
                    } else {
                        self.field(frame, &value, &i.to_string())
                    };
                    self.pattern(frame, elem, part);
                }
            }
            Pat::Tuple(t) => {
                for (i, elem) in t.elems.iter().enumerate() {
                    let part = self.field(frame, &value, &i.to_string());
                    self.pattern(frame, elem, part);
                }
            }
            Pat::Slice(s) => {
                let each = self.element(&value);
                for elem in s.elems.iter().filter(|p| !matches!(p, Pat::Rest(_))) {
                    self.pattern(frame, elem, each.clone());
                }
            }
            _ => {}
        }
    }

    /// The field `key` of `value`: what a struct literal put there, else a part of each of its data.
    fn field(&mut self, frame: &Frame, value: &Value, key: &str) -> Value {
        if let Some(v) = value.fields.get(key) {
            return v.clone();
        }
        let ty = self.field_type(frame, value.ty.as_deref(), key);
        let optional = ty.as_deref().is_some_and(is_optional);
        let data = value.data.iter().map(|&d| self.part(d, key, false, optional)).collect();
        Value { data, ty, fields: BTreeMap::new() }
    }

    /// What iterating `value` gives: an element of each of its data.
    fn element(&mut self, value: &Value) -> Value {
        let data = value.data.iter().map(|&d| self.part(d, "[]", true, false)).collect();
        Value { data, ty: value.ty.as_deref().and_then(element_type), fields: BTreeMap::new() }
    }

    /// The written type of the field `key` of a struct of type `ty`.
    fn field_type(&self, frame: &Frame, ty: Option<&str>, key: &str) -> Option<String> {
        let t = self.index.type_named(&type_name(ty?)?, frame.module.krate)?;
        t.fields.iter().find(|(k, _)| k == key).map(|(_, ty)| ty.clone())
    }

    fn block(&mut self, frame: &mut Frame, block: &Block) -> Value {
        let mut tail = Value::default();
        let last = block.stmts.len().saturating_sub(1);
        for (i, stmt) in block.stmts.iter().enumerate() {
            let value = match stmt {
                Stmt::Local(l) => {
                    self.let_stmt(frame, l);
                    Value::default()
                }
                Stmt::Expr(e, semi) => {
                    let v = self.expr(frame, e);
                    if semi.is_none() { v } else { Value::default() }
                }
                Stmt::Macro(m) => {
                    let v = self.macro_call(frame, &m.mac);
                    if m.semi_token.is_none() { v } else { Value::default() }
                }
                Stmt::Item(_) => Value::default(),
            };
            if i == last {
                tail = value;
            }
        }
        tail
    }

    /// `let pat = init;`: a choice bound to a name is one datum made from all of it (Rule 2.14).
    fn let_stmt(&mut self, frame: &mut Frame, l: &syn::Local) {
        let Some(init) = &l.init else { return };
        let mut value = self.expr(frame, &init.expr);
        if let Some((_, otherwise)) = &init.diverge {
            self.expr(frame, otherwise);
        }
        if matches!(*init.expr, Expr::If(_) | Expr::Match(_)) && value.data.len() > 1 {
            let d = self.made(frame, value.data.clone(), init.expr.span(), None);
            value = Value::typed(d, value.ty);
        }
        self.pattern(frame, &l.pat, value);
    }

    fn expr(&mut self, frame: &mut Frame, e: &Expr) -> Value {
        match e {
            Expr::Lit(l) => Value::of(self.literal(frame, l.lit.span())),
            Expr::Path(p) => match p.path.get_ident() {
                Some(ident) => frame.env.get(&name_of(ident)).cloned().unwrap_or_default(),
                None => Value::default(),
            },
            Expr::Call(c) => self.call_expr(frame, c),
            Expr::MethodCall(m) => self.method_call(frame, m),
            Expr::Field(f) => {
                let base = self.expr(frame, &f.base);
                self.access(frame, &base, &member(&f.member))
            }
            // A struct the box makes is one datum, made from its fields; reading a field of it is the struct
            // (Rule 4.4). Only a struct handed straight to a call is what it holds (Rule 2.5).
            Expr::Struct(s) => {
                let v = self.struct_lit(frame, s, false);
                let d = self.made(frame, v.data, s.span(), v.ty.clone());
                Value::typed(d, v.ty)
            }
            Expr::Reference(r) => self.expr(frame, &r.expr),
            Expr::Paren(p) => self.expr(frame, &p.expr),
            Expr::Group(g) => self.expr(frame, &g.expr),
            Expr::RawAddr(r) => self.expr(frame, &r.expr),
            Expr::Cast(c) => self.expr(frame, &c.expr),
            // `?` hands on the success; the error path is Rule 2.9's, still to come.
            Expr::Try(t) => self.expr(frame, &t.expr),
            Expr::Await(a) => self.expr(frame, &a.base),
            Expr::Unary(u) => {
                let v = self.expr(frame, &u.expr);
                if matches!(u.op, UnOp::Deref(_)) { v } else { self.made_from(frame, v.data, u.span()) }
            }
            Expr::Binary(b) => self.binary(frame, b),
            Expr::Assign(a) => {
                let v = self.expr(frame, &a.right);
                self.assign(frame, &a.left, v);
                Value::default()
            }
            Expr::Block(b) => self.block(frame, &b.block),
            Expr::Unsafe(u) => self.block(frame, &u.block),
            Expr::Const(c) => self.block(frame, &c.block),
            Expr::Async(a) => self.block(frame, &a.block),
            Expr::TryBlock(t) => self.block(frame, &t.block),
            Expr::If(i) => self.if_expr(frame, i),
            Expr::Match(m) => {
                let scrutinee = self.expr(frame, &m.expr);
                m.arms.iter().fold(Value::default(), |all, arm| {
                    self.pattern(frame, &arm.pat, scrutinee.clone());
                    let v = self.expr(frame, &arm.body);
                    all.or(v)
                })
            }
            Expr::Let(l) => {
                let v = self.expr(frame, &l.expr);
                self.pattern(frame, &l.pat, v);
                Value::default()
            }
            _ => self.other_expr(frame, e),
        }
    }

    /// Loops, jumps, collections and macros.
    fn other_expr(&mut self, frame: &mut Frame, e: &Expr) -> Value {
        match e {
            Expr::ForLoop(f) => {
                let collection = self.expr(frame, &f.expr);
                let each = self.element(&collection);
                self.pattern(frame, &f.pat, each);
                self.block(frame, &f.body);
            }
            Expr::While(w) => {
                self.expr(frame, &w.cond);
                self.block(frame, &w.body);
            }
            Expr::Loop(l) => {
                self.block(frame, &l.body);
            }
            Expr::Return(r) => {
                if let Some(x) = &r.expr {
                    let v = self.expr(frame, x);
                    frame.returned = std::mem::take(&mut frame.returned).or(v);
                }
            }
            Expr::Break(b) => {
                if let Some(x) = &b.expr {
                    self.expr(frame, x);
                }
            }
            Expr::Tuple(t) => return self.made_from_all(frame, t.elems.iter(), t.span()),
            Expr::Array(a) => return self.made_from_all(frame, a.elems.iter(), a.span()),
            Expr::Repeat(r) => {
                let v = self.expr(frame, &r.expr);
                return self.made_from(frame, v.data, r.span());
            }
            // An inline access is its parent (Rule 4.4).
            Expr::Index(i) => {
                let v = self.expr(frame, &i.expr);
                self.expr(frame, &i.index);
                return Value { ty: v.ty.as_deref().and_then(element_type), ..v };
            }
            Expr::Range(r) => {
                return self.made_from_all(frame, r.start.iter().chain(&r.end).map(|e| &**e), r.span());
            }
            Expr::Macro(m) => return self.macro_call(frame, &m.mac),
            _ => {}
        }
        Value::default()
    }

    fn made_from_all<'e>(&mut self, frame: &mut Frame, parts: impl Iterator<Item = &'e Expr>, span: Span) -> Value {
        let data = parts.flat_map(|e| self.expr(frame, e).data).collect();
        self.made_from(frame, data, span)
    }

    fn if_expr(&mut self, frame: &mut Frame, i: &syn::ExprIf) -> Value {
        self.expr(frame, &i.cond);
        let then = self.block(frame, &i.then_branch);
        match &i.else_branch {
            Some((_, otherwise)) => {
                let v = self.expr(frame, otherwise);
                then.or(v)
            }
            None => then,
        }
    }

    fn binary(&mut self, frame: &mut Frame, b: &syn::ExprBinary) -> Value {
        let compound = matches!(
            b.op,
            BinOp::AddAssign(_)
                | BinOp::SubAssign(_)
                | BinOp::MulAssign(_)
                | BinOp::DivAssign(_)
                | BinOp::RemAssign(_)
                | BinOp::BitXorAssign(_)
                | BinOp::BitAndAssign(_)
                | BinOp::BitOrAssign(_)
                | BinOp::ShlAssign(_)
                | BinOp::ShrAssign(_)
        );
        let right = self.expr(frame, &b.right);
        if compound {
            self.assign(frame, &b.left, right);
            return Value::default();
        }
        let left = self.expr(frame, &b.left);
        self.made_from(frame, left.data.into_iter().chain(right.data).collect(), b.span())
    }

    /// `target = value` or `target += value`. A local the box made is one creation however often it is
    /// reassigned (Rule 4.3): it is made from `value` too. Another local now holds `value`. Writing to what the
    /// box did not make is Rule 5's, still to come.
    fn assign(&mut self, frame: &mut Frame, target: &Expr, value: Value) {
        let base = match target {
            Expr::Path(p) => p.path.get_ident().map(name_of),
            Expr::Field(f) => root_name(&f.base),
            Expr::Unary(u) => root_name(&u.expr),
            Expr::Index(i) => root_name(&i.expr),
            _ => None,
        };
        let Some(name) = base else { return };
        let held = frame.env.get(&name).map(|v| v.data.clone()).unwrap_or_default();
        let own = !held.is_empty()
            && held
                .iter()
                .all(|&d| self.parts.data.get(d).is_some_and(|x| x.part_of.is_none() && x.created_in.as_deref() == Some(&frame.id)));
        if own {
            for d in held {
                if let Some(datum) = self.parts.data.get_mut(d) {
                    datum.deps.extend(value.data.iter().copied().filter(|x| *x != d));
                }
            }
        } else if matches!(target, Expr::Path(_)) {
            self.bind(frame, &name, value, true);
        }
    }

    /// `base.key`: what a struct literal put in the field, else the value itself, typed by the field.
    fn access(&self, frame: &Frame, base: &Value, key: &str) -> Value {
        if let Some(v) = base.fields.get(key) {
            return v.clone();
        }
        Value { data: base.data.clone(), ty: self.field_type(frame, base.ty.as_deref(), key), fields: BTreeMap::new() }
    }

    /// A struct literal's fields; `by_key` names each new value by its field (Rule 2.5).
    fn struct_lit(&mut self, frame: &mut Frame, s: &syn::ExprStruct, by_key: bool) -> Value {
        let ty = s.path.segments.last().map(|seg| written(&name_of(&seg.ident), frame.owner.as_deref()));
        let mut out = Value { ty, ..Value::default() };
        for fv in &s.fields {
            let key = member(&fv.member);
            let v = self.expr(frame, &fv.expr);
            if by_key {
                for &d in &v.data {
                    self.local(frame, d, &key, true);
                }
            }
            out.data.extend(v.data.iter().copied());
            out.fields.insert(key, v);
        }
        if let Some(rest) = &s.rest {
            let r = self.expr(frame, rest);
            out.data.extend(r.data);
        }
        out
    }

    /// An argument: a struct literal handed to a call is what it holds (Rule 2.5).
    fn arg(&mut self, frame: &mut Frame, e: &Expr) -> Value {
        match e {
            Expr::Struct(s) => self.struct_lit(frame, s, true),
            Expr::Closure(_) => Value::default(),
            _ => self.expr(frame, e),
        }
    }

    fn call_expr(&mut self, frame: &mut Frame, c: &syn::ExprCall) -> Value {
        let args: Vec<Value> = c.args.iter().map(|a| self.arg(frame, a)).collect();
        let closures: Vec<&syn::ExprClosure> = closures(c.args.iter());
        let Expr::Path(p) = &*c.func else {
            let f = self.expr(frame, &c.func);
            return self.outside(frame, Some(&f), args, &closures, "call", c.span());
        };
        let segments: Vec<String> = p.path.segments.iter().map(|s| name_of(&s.ident)).collect();
        let last = segments.last().cloned().unwrap_or_default();
        let holder = matches!(segments.as_slice(), [ty, new] if HOLDERS.contains(&ty.as_str()) && new == "new");
        if p.qself.is_none() && (WRAPPERS.contains(&last.as_str()) || holder) {
            return args.into_iter().fold(Value::default(), Value::or);
        }
        let local = p.path.get_ident().is_some_and(|i| frame.env.contains_key(&name_of(i)));
        if !local && p.qself.is_none() {
            if let Some(callee) = self.index.function(&frame.module, frame.owner.as_deref(), &segments) {
                return self.call(frame, &callee, args, c.span());
            }
            // A tuple struct's constructor: the box makes the value (Rule 1.7).
            if self.index.is_type(&frame.module, frame.owner.as_deref(), &segments) {
                let data = args.iter().flat_map(|a| a.data.iter().copied()).collect();
                let ty = Some(written(&last, frame.owner.as_deref()));
                let d = self.made(frame, data, c.span(), ty.clone());
                return Value::typed(d, ty);
            }
        }
        self.outside(frame, None, args, &closures, &last, c.span())
    }

    fn method_call(&mut self, frame: &mut Frame, m: &syn::ExprMethodCall) -> Value {
        let receiver = self.expr(frame, &m.receiver);
        let args: Vec<Value> = m.args.iter().map(|a| self.arg(frame, a)).collect();
        let closures: Vec<&syn::ExprClosure> = closures(m.args.iter());
        let name = name_of(&m.method);
        let near = frame.module.krate;
        let ty = receiver.ty.as_deref().and_then(type_name);
        if let Some(t) = &ty
            && let Some(callee) = self.index.method(t, near, &name)
        {
            return self.call(frame, &callee, std::iter::once(receiver).chain(args).collect(), m.span());
        }
        if SAME.contains(&name.as_str()) && closures.is_empty() {
            let unwraps = matches!(name.as_str(), "unwrap" | "expect" | "unwrap_or_default");
            let ty = if unwraps { receiver.ty.as_deref().and_then(inner) } else { receiver.ty.clone() };
            return Value { ty, ..receiver };
        }
        // A trait object, an `impl Trait` or a type parameter may be any type with the method.
        let any_type = receiver.ty.as_deref().is_some_and(|t| {
            let t = strip(t);
            t.starts_with("dyn ")
                || t.starts_with("impl ")
                || ty.as_ref().is_some_and(|n| frame.generics.contains(n) || self.index.is_trait(n, near))
        });
        if any_type && self.index.has_method(&name) {
            let what = self.text(frame, m.receiver.span()).unwrap_or_default();
            self.parts.gaps.insert((frame.id.clone(), format!("dynamic-dispatch {what}.{name}")));
        }
        self.outside(frame, Some(&receiver), args, &closures, &name, m.span())
    }

    /// A call that leaves the workspace: the box makes its result from what it hands the call (Rule 1.6). Each
    /// closure it is given runs, with an element of the receiver as its argument (Rule 1.17).
    fn outside(
        &mut self,
        frame: &mut Frame,
        receiver: Option<&Value>,
        args: Vec<Value>,
        closures: &[&syn::ExprClosure],
        name: &str,
        span: Span,
    ) -> Value {
        let mut deps: BTreeSet<D> = receiver.iter().flat_map(|r| r.data.iter().copied()).collect();
        deps.extend(args.into_iter().flat_map(|a| a.data));
        for c in closures {
            let each = receiver.map(|r| self.element(r)).unwrap_or_default();
            deps.extend(self.closure(frame, c, &each).data);
        }
        Value::of(self.made(frame, deps, span, Some(format!("{name}()"))))
    }

    /// Runs a closure where it is written, in the box that encloses it, with each parameter bound to `each`.
    fn closure(&mut self, frame: &mut Frame, c: &syn::ExprClosure, each: &Value) -> Value {
        for p in &c.inputs {
            self.pattern(frame, p, each.clone());
        }
        let outer = std::mem::take(&mut frame.returned);
        let v = self.expr(frame, &c.body);
        let inner = std::mem::replace(&mut frame.returned, outer);
        v.or(inner)
    }

    /// A macro, never expanded: when its body reads as expressions (`format!("{}", a)`, `vec![a, b]`), the box
    /// makes its result from them and from the names a format string captures (`{name}`).
    fn macro_call(&mut self, frame: &mut Frame, mac: &syn::Macro) -> Value {
        let name = mac.path.segments.last().map(|s| name_of(&s.ident)).unwrap_or_default();
        let exprs =
            mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated).map(|p| p.into_iter().collect::<Vec<_>>()).or_else(|_| {
                mac.parse_body_with(|input: syn::parse::ParseStream<'_>| {
                    let item: Expr = input.parse()?;
                    input.parse::<Token![;]>()?;
                    let count: Expr = input.parse()?;
                    Ok(vec![item, count])
                })
            });
        let Ok(exprs) = exprs else { return Value::default() };
        let mut data = BTreeSet::new();
        for e in &exprs {
            if let Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) = e {
                for captured in captures(&s.value()) {
                    data.extend(frame.env.get(&captured).map(|v| v.data.clone()).unwrap_or_default());
                }
            }
            data.extend(self.expr(frame, e).data);
        }
        if exprs.is_empty() {
            return Value::default();
        }
        Value::of(self.made(frame, data, mac.span(), Some(format!("{name}!()"))))
    }

    fn text(&self, frame: &Frame, span: Span) -> Option<String> {
        let text = self.texts.get(frame.file.as_str())?.get(span.byte_range())?;
        Some(text.chars().filter(|c| !c.is_whitespace()).take(60).collect())
    }
}

/// The function `fact` describes, found again in the syntax tree: its signature and body.
fn find<'f>(items: &'f [Item], scope: &[String], fact: &FnFact) -> Option<(&'f Signature, &'f Block)> {
    let here = |sig: &Signature| name_of(&sig.ident) == fact.name && line_of(sig.ident.span()) == fact.line;
    items.iter().find_map(|item| match (item, scope.split_first()) {
        (Item::Fn(f), None) if here(&f.sig) => Some((&f.sig, &*f.block)),
        (Item::Impl(imp), None) => imp.items.iter().find_map(|m| match m {
            ImplItem::Fn(m) if here(&m.sig) => Some((&m.sig, &m.block)),
            _ => None,
        }),
        (Item::Trait(t), None) => t.items.iter().find_map(|m| match m {
            TraitItem::Fn(m) if here(&m.sig) => m.default.as_ref().map(|b| (&m.sig, b)),
            _ => None,
        }),
        (Item::Mod(m), Some((first, rest))) if name_of(&m.ident) == *first => {
            m.content.as_ref().and_then(|(_, inner)| find(inner, rest, fact))
        }
        _ => None,
    })
}

fn closures<'e>(args: impl Iterator<Item = &'e Expr>) -> Vec<&'e syn::ExprClosure> {
    args.filter_map(|a| if let Expr::Closure(c) = a { Some(c) } else { None }).collect()
}

/// The local a place expression starts from: `a` of `a.b[0]`.
fn root_name(e: &Expr) -> Option<String> {
    match e {
        Expr::Path(p) => p.path.get_ident().map(name_of),
        Expr::Field(f) => root_name(&f.base),
        Expr::Index(i) => root_name(&i.expr),
        Expr::Unary(u) => root_name(&u.expr),
        Expr::Paren(p) => root_name(&p.expr),
        _ => None,
    }
}

fn member(m: &Member) -> String {
    match m {
        Member::Named(i) => name_of(i),
        Member::Unnamed(i) => i.index.to_string(),
    }
}

/// Where a span starts, as a byte offset.
fn offset(span: Span) -> u32 {
    u32::try_from(span.byte_range().start).unwrap_or(u32::MAX)
}

/// The names a format string captures: `{name}` and `{name:?}`, not `{}`, `{0}` or `{{`.
fn captures(format: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = format;
    while let Some(open) = rest.find('{') {
        let after = rest.get(open + 1..).unwrap_or_default();
        if let Some(escaped) = after.strip_prefix('{') {
            rest = escaped;
            continue;
        }
        let name: String = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        if name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') {
            out.push(name);
        }
        rest = after;
    }
    out
}

/// `ty` with `Self` read as `owner`.
fn written(ty: &str, owner: Option<&str>) -> String {
    let Some(owner) = owner else { return ty.to_owned() };
    let mut out = String::new();
    let mut word = String::new();
    for c in ty.chars().map(Some).chain([None]) {
        match c {
            Some(c) if c.is_alphanumeric() || c == '_' => word.push(c),
            _ => {
                out.push_str(if word == "Self" { owner } else { &word });
                word.clear();
                out.extend(c);
            }
        }
    }
    out
}

/// A type without the references and pointers around it.
fn strip(ty: &str) -> &str {
    let mut t = ty.trim();
    loop {
        let next = t
            .strip_prefix('&')
            .or_else(|| t.strip_prefix("mut "))
            .or_else(|| t.strip_prefix("*const "))
            .or_else(|| t.strip_prefix("*mut "));
        match next {
            Some(n) => t = n.trim_start(),
            None => return t,
        }
    }
}

/// A path type's head and its type arguments, split at the top level: `HashMap<K, Vec<V>>` is `HashMap`, `[K, Vec<V>]`.
fn split_args(ty: &str) -> (&str, Vec<&str>) {
    let Some((head, rest)) = ty.split_once('<') else { return (ty, Vec::new()) };
    let Some(inner) = rest.strip_suffix('>') else { return (head, Vec::new()) };
    let mut args = Vec::new();
    let (mut depth, mut start) = (0_i32, 0);
    for (i, c) in inner.char_indices() {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                args.extend(inner.get(start..i).map(str::trim));
                start = i + 1;
            }
            _ => {}
        }
    }
    args.extend(inner.get(start..).map(str::trim));
    (head, args)
}

/// A type's own name, without references, holders, paths or arguments: `&mut Box<crate::a::Order>` is `Order`.
fn type_name(ty: &str) -> Option<String> {
    let t = strip(ty);
    if let Some(bound) = t.strip_prefix("dyn ").or_else(|| t.strip_prefix("impl ")) {
        return type_name(bound.split(" + ").next()?);
    }
    let (head, args) = split_args(t);
    let last = head.rsplit("::").next()?;
    if HOLDERS.contains(&last) {
        return type_name(args.first()?);
    }
    last.chars().next().filter(|c| c.is_alphabetic()).map(|_| last.to_owned())
}

/// What iterating a value of `ty` gives: `Vec<T>`, `[T]`, `&[T; _]` and `Option<T>` give `T`.
fn element_type(ty: &str) -> Option<String> {
    let t = strip(ty);
    if let Some(inside) = t.strip_prefix('[') {
        let inside = inside.strip_suffix(']')?;
        return Some(inside.split_once(';').map_or(inside, |(e, _)| e).trim().to_owned());
    }
    let (head, args) = split_args(t);
    let last = head.rsplit("::").next()?;
    let first = args.first()?;
    if HOLDERS.contains(&last) { element_type(first) } else { Some((*first).to_owned()) }
}

/// What `unwrap` gives of a value of `ty`: an `Option<T>` or `Result<T, E>` gives `T`.
fn inner(ty: &str) -> Option<String> {
    let (head, args) = split_args(strip(ty));
    match head.rsplit("::").next()? {
        "Option" | "Result" => args.first().map(|a| (*a).to_owned()),
        _ => Some(ty.to_owned()),
    }
}

fn is_optional(ty: &str) -> bool {
    split_args(strip(ty)).0.rsplit("::").next() == Some("Option")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_are_read_by_their_own_names() {
        assert_eq!(type_name("&mut Box<crate::a::Order>").as_deref(), Some("Order"));
        assert_eq!(type_name("dyn Shape + Send").as_deref(), Some("Shape"));
        assert_eq!(type_name("(u8, u8)"), None);
        assert_eq!(element_type("&[Item]").as_deref(), Some("Item"));
        assert_eq!(element_type("Vec<Item>").as_deref(), Some("Item"));
        assert_eq!(element_type("[u8; _]").as_deref(), Some("u8"));
        assert_eq!(inner("Option<String>").as_deref(), Some("String"));
        assert!(is_optional("&Option<HashMap<K, V>>"));
        assert_eq!(written("Option<Self>", Some("Order")), "Option<Order>");
        assert_eq!(captures(concat!("{a} {{b}} {} {0} {", "c:?}")), ["a", "c"]);
    }
}
