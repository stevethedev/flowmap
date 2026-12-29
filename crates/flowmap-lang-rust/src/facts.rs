//! What one Rust file declares, read from its syntax tree: functions and methods, types and their fields,
//! statics, `use` declarations and modules. Nothing is expanded or run: a macro's body is read only where its
//! tokens are themselves items (`thread_local!`).

use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::{Attribute, Expr, FnArg, GenericArgument, ImplItem, Item, Lit, Meta, Pat, PathArguments, ReturnType, Token, Type, UseTree};

/// What a file declares, in the order written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    pub(crate) fns: Vec<FnFact>,
    pub(crate) types: Vec<TypeFact>,
    pub(crate) statics: Vec<StaticFact>,
    pub(crate) uses: Vec<UseFact>,
    pub(crate) mods: Vec<ModFact>,
    pub(crate) impls: Vec<ImplFact>,
}

/// `impl Trait for Type`: the type has the trait's provided methods it does not override.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImplFact {
    pub(crate) scope: Vec<String>,
    pub(crate) owner: String,
    pub(crate) trait_name: String,
    pub(crate) test: bool,
}

/// A function: free, a method of an `impl`, or a trait's provided method.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FnFact {
    /// The inline modules it is declared in, outermost first.
    pub(crate) scope: Vec<String>,
    /// The type an `impl` is for (its last name), or the trait that provides the method.
    pub(crate) owner: Option<String>,
    /// The trait an `impl` implements, or that provides the method.
    pub(crate) trait_name: Option<String>,
    pub(crate) name: String,
    pub(crate) line: u32,
    pub(crate) params: Vec<Param>,
    /// The written return type, if any.
    pub(crate) ret: Option<String>,
    pub(crate) is_async: bool,
    /// Inside `#[cfg(test)]`, or a `#[test]` itself.
    pub(crate) test: bool,
    /// The attributes' paths, such as `tokio::main` or `get`.
    pub(crate) attrs: Vec<String>,
}

impl FnFact {
    /// The function's name within its file: `name`, `Type.name`, `inner::Type.name`.
    pub(crate) fn local_id(&self) -> String {
        let name = self.owner.as_ref().map_or_else(|| self.name.clone(), |owner| format!("{owner}.{}", self.name));
        if self.scope.is_empty() { name } else { format!("{}::{name}", self.scope.join("::")) }
    }
}

/// A parameter and its written type. A method's receiver is `self`, typed `Self`, `&Self` or `&mut Self`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Param {
    pub(crate) name: String,
    pub(crate) ty: String,
    /// The names it binds: its own, those a pattern such as `(a, b)` takes apart, none for `_`.
    pub(crate) bindings: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TypeKind {
    Struct,
    Enum,
    Trait,
}

/// A struct, enum or trait, with a struct's fields (`0`, `1` … for a tuple struct) and a trait's methods, those
/// it only declares included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeFact {
    pub(crate) scope: Vec<String>,
    pub(crate) name: String,
    pub(crate) kind: TypeKind,
    pub(crate) line: u32,
    pub(crate) fields: Vec<(String, String)>,
    pub(crate) methods: Vec<String>,
    /// An enum's variants.
    pub(crate) variants: Vec<String>,
}

/// A `static`, including one `thread_local!` declares: a store (Rule 3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StaticFact {
    pub(crate) scope: Vec<String>,
    pub(crate) name: String,
    pub(crate) ty: String,
    pub(crate) mutable: bool,
    pub(crate) thread_local: bool,
    pub(crate) line: u32,
}

/// One name a `use` brings in: `alias` stands for `path`. A glob's path ends in `*`, and its alias is `*`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UseFact {
    pub(crate) scope: Vec<String>,
    pub(crate) alias: String,
    pub(crate) path: Vec<String>,
    pub(crate) line: u32,
}

/// A `mod` declaration: inline (`mod x { … }`) or in its own file (`mod x;`, maybe `#[path = "…"]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ModFact {
    /// The inline modules it is declared in.
    pub(crate) scope: Vec<String>,
    /// Their folders: each one's `#[path]`, else its name.
    pub(crate) dirs: Vec<String>,
    pub(crate) name: String,
    pub(crate) inline: bool,
    pub(crate) path_attr: Option<String>,
    pub(crate) test: bool,
    pub(crate) line: u32,
}

/// A file that does not parse: the line of the first error and what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Unparsed {
    pub(crate) line: u32,
    pub(crate) message: String,
}

/// An identifier as code means it: `r#type` is `type`.
pub(crate) fn name_of(ident: &proc_macro2::Ident) -> String {
    ident.unraw().to_string()
}

/// The line a span starts on.
pub(crate) fn line_of(span: proc_macro2::Span) -> u32 {
    u32::try_from(span.start().line).unwrap_or(u32::MAX)
}

/// Reads the file's text.
///
/// # Errors
///
/// The first syntax error, when the text is not a Rust file.
pub(crate) fn read(text: &str) -> Result<Facts, Unparsed> {
    let file = syn::parse_file(text).map_err(|e| Unparsed { line: line_of(e.span()), message: e.to_string() })?;
    let mut facts = Facts::default();
    items(&file.items, &[], &[], file.attrs.iter().any(is_cfg_test), &mut facts);
    Ok(facts)
}

/// Whether an attribute is a test (`#[test]`, `#[tokio::test]`), or a `#[cfg(…)]` whose predicate holds only
/// in tests.
fn is_cfg_test(attr: &Attribute) -> bool {
    match &attr.meta {
        Meta::List(l) if l.path.is_ident("cfg") => l.parse_args::<Meta>().is_ok_and(|m| needs_test(&m)),
        // `#[test]`, `#[tokio::test]`, `#[tokio::test(flavor = "multi_thread")]`.
        Meta::Path(p) | Meta::List(syn::MetaList { path: p, .. }) => p.segments.last().is_some_and(|s| s.ident == "test"),
        Meta::NameValue(_) => false,
    }
}

/// Whether a cfg predicate is false whenever `test` is: `test`, `all(…)` with such a part, `any(…)` of only
/// such parts. A `not(…)` never is.
fn needs_test(predicate: &Meta) -> bool {
    match predicate {
        Meta::Path(p) => p.is_ident("test"),
        Meta::List(l) => {
            let Ok(parts) = l.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated) else { return false };
            if l.path.is_ident("all") {
                parts.iter().any(needs_test)
            } else if l.path.is_ident("any") {
                !parts.is_empty() && parts.iter().all(needs_test)
            } else {
                false
            }
        }
        Meta::NameValue(_) => false,
    }
}

/// `#[path = "…"]`'s value.
fn path_attr(attrs: &[Attribute]) -> Option<String> {
    attrs.iter().find_map(|a| match &a.meta {
        Meta::NameValue(nv) if nv.path.is_ident("path") => match &nv.value {
            Expr::Lit(e) => match &e.lit {
                Lit::Str(s) => Some(s.value()),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    })
}

fn attr_paths(attrs: &[Attribute]) -> Vec<String> {
    attrs.iter().map(|a| path_text(a.meta.path())).collect()
}

fn path_text(p: &syn::Path) -> String {
    p.segments.iter().map(|s| name_of(&s.ident)).collect::<Vec<_>>().join("::")
}

/// `list`'s items, inside the inline modules `scope` whose folders are `dirs`.
fn items(list: &[Item], scope: &[String], dirs: &[String], test: bool, out: &mut Facts) {
    for item in list {
        match item {
            Item::Fn(f) => {
                let test = test || f.attrs.iter().any(is_cfg_test);
                out.fns.push(function(&f.sig, &f.attrs, scope, None, None, test));
            }
            Item::Impl(imp) => impl_fns(imp, scope, test, out),
            Item::Trait(t) => trait_fns(t, scope, test, out),
            Item::Struct(s) => {
                let fields = s
                    .fields
                    .iter()
                    .enumerate()
                    .map(|(i, f)| (f.ident.as_ref().map_or_else(|| i.to_string(), name_of), ty(&f.ty)))
                    .collect();
                out.types.push(TypeFact {
                    scope: scope.to_vec(),
                    name: name_of(&s.ident),
                    kind: TypeKind::Struct,
                    line: line_of(s.ident.span()),
                    fields,
                    methods: Vec::new(),
                    variants: Vec::new(),
                });
            }
            Item::Enum(e) => {
                out.types.push(TypeFact {
                    scope: scope.to_vec(),
                    name: name_of(&e.ident),
                    kind: TypeKind::Enum,
                    line: line_of(e.ident.span()),
                    fields: Vec::new(),
                    methods: Vec::new(),
                    variants: e.variants.iter().map(|v| name_of(&v.ident)).collect(),
                });
            }
            Item::Static(s) => out.statics.push(StaticFact {
                scope: scope.to_vec(),
                name: name_of(&s.ident),
                ty: ty(&s.ty),
                mutable: matches!(s.mutability, syn::StaticMutability::Mut(_)),
                thread_local: false,
                line: line_of(s.ident.span()),
            }),
            Item::Use(u) => uses(&u.tree, &mut Vec::new(), scope, line_of(u.use_token.span), out),
            Item::Mod(m) => {
                let test = test || m.attrs.iter().any(is_cfg_test);
                // `mod r#type;` is the module `type`, in `type.rs`.
                let name = name_of(&m.ident);
                let path_attr = path_attr(&m.attrs);
                let line = line_of(m.ident.span());
                let fact = ModFact {
                    scope: scope.to_vec(),
                    dirs: dirs.to_vec(),
                    name: name.clone(),
                    inline: m.content.is_some(),
                    path_attr,
                    test,
                    line,
                };
                let folder = fact.path_attr.clone().unwrap_or_else(|| name.clone());
                out.mods.push(fact);
                if let Some((_, inner)) = &m.content {
                    let deeper: Vec<String> = scope.iter().cloned().chain([name]).collect();
                    let folders: Vec<String> = dirs.iter().cloned().chain([folder]).collect();
                    items(inner, &deeper, &folders, test, out);
                }
            }
            Item::Macro(m) if m.mac.path.segments.last().is_some_and(|s| s.ident == "thread_local") => thread_locals(&m.mac, scope, out),
            _ => {}
        }
    }
}

/// An `impl`'s methods, owned by the type it is for.
fn impl_fns(imp: &syn::ItemImpl, scope: &[String], test: bool, out: &mut Facts) {
    let test = test || imp.attrs.iter().any(is_cfg_test);
    let (owner, trait_name) = impl_names(imp);
    if let Some(t) = &trait_name {
        out.impls.push(ImplFact { scope: scope.to_vec(), owner: owner.clone(), trait_name: t.clone(), test });
    }
    let owner = Some(owner);
    for member in &imp.items {
        if let ImplItem::Fn(m) = member {
            let test = test || m.attrs.iter().any(is_cfg_test);
            out.fns.push(function(&m.sig, &m.attrs, scope, owner.clone(), trait_name.clone(), test));
        }
    }
}

/// The type an `impl` is for and the trait it implements, by their last names. A type with no name of its own,
/// such as `[u8]` or `(A, B)`, owns its methods as written.
pub(crate) fn impl_names(imp: &syn::ItemImpl) -> (String, Option<String>) {
    let owner = last_name(&imp.self_ty).unwrap_or_else(|| ty(&imp.self_ty));
    let trait_name = imp.trait_.as_ref().and_then(|(p, _)| p.segments.last()).map(|s| name_of(&s.ident));
    (owner, trait_name)
}

/// A trait, and the methods it provides a body for.
fn trait_fns(t: &syn::ItemTrait, scope: &[String], test: bool, out: &mut Facts) {
    let test = test || t.attrs.iter().any(is_cfg_test);
    let name = name_of(&t.ident);
    out.types.push(TypeFact {
        scope: scope.to_vec(),
        name: name.clone(),
        kind: TypeKind::Trait,
        line: line_of(t.ident.span()),
        fields: Vec::new(),
        methods: t.items.iter().filter_map(|m| if let syn::TraitItem::Fn(m) = m { Some(name_of(&m.sig.ident)) } else { None }).collect(),
        variants: Vec::new(),
    });
    for member in &t.items {
        if let syn::TraitItem::Fn(m) = member
            && m.default.is_some()
        {
            let test = test || m.attrs.iter().any(is_cfg_test);
            out.fns.push(function(&m.sig, &m.attrs, scope, Some(name.clone()), Some(name.clone()), test));
        }
    }
}

/// `thread_local!`'s statics: its body is `static NAME: T = …;` items, parsed as items and never expanded.
fn thread_locals(mac: &syn::Macro, scope: &[String], out: &mut Facts) {
    let Ok(body) = syn::parse2::<syn::File>(mac.tokens.clone()) else { return };
    for inner in &body.items {
        if let Item::Static(s) = inner {
            out.statics.push(StaticFact {
                scope: scope.to_vec(),
                name: name_of(&s.ident),
                ty: ty(&s.ty),
                mutable: false,
                thread_local: true,
                line: line_of(s.ident.span()),
            });
        }
    }
}

fn function(
    sig: &syn::Signature,
    attrs: &[Attribute],
    scope: &[String],
    owner: Option<String>,
    trait_name: Option<String>,
    test: bool,
) -> FnFact {
    let params = sig
        .inputs
        .iter()
        .map(|arg| match arg {
            FnArg::Receiver(r) => Param {
                name: "self".into(),
                bindings: vec!["self".into()],
                ty: match &r.kind {
                    syn::ReceiverKind::Value => "Self".into(),
                    syn::ReceiverKind::Reference(_, _, None) => "&Self".into(),
                    syn::ReceiverKind::Reference(_, _, Some(_)) => "&mut Self".into(),
                    syn::ReceiverKind::Typed(_, t) => ty(t),
                    _ => "_".into(),
                },
            },
            FnArg::Typed(p) => {
                let mut bound = Vec::new();
                bindings(&p.pat, &mut bound);
                Param { name: pat_name(&p.pat), ty: ty(&p.ty), bindings: bound }
            }
        })
        .collect();
    FnFact {
        scope: scope.to_vec(),
        owner,
        trait_name,
        name: name_of(&sig.ident),
        line: line_of(sig.ident.span()),
        params,
        ret: match &sig.output {
            ReturnType::Default => None,
            ReturnType::Type(_, t) => Some(ty(t)),
        },
        is_async: sig.asyncness.is_some(),
        test,
        attrs: attr_paths(attrs),
    }
}

/// A parameter's name: its identifier (without `r#`), or `_` for a pattern that binds several.
fn pat_name(pat: &Pat) -> String {
    match pat {
        Pat::Ident(i) => name_of(&i.ident),
        Pat::Type(t) => pat_name(&t.pat),
        Pat::Reference(r) => pat_name(&r.pat),
        _ => "_".into(),
    }
}

/// The names `pat` binds, in order.
pub(crate) fn pattern_bindings(pat: &Pat) -> Vec<String> {
    let mut out = Vec::new();
    bindings(pat, &mut out);
    out
}

/// The names a pattern binds, in order; an `|` pattern binds the same names in each case, so the first is read.
fn bindings(pat: &Pat, out: &mut Vec<String>) {
    let each = |pats: &mut dyn Iterator<Item = &Pat>, out: &mut Vec<String>| pats.for_each(|p| bindings(p, out));
    match pat {
        Pat::Ident(i) => {
            out.push(name_of(&i.ident));
            if let Some((_, sub)) = &i.subpat {
                bindings(sub, out);
            }
        }
        Pat::Type(t) => bindings(&t.pat, out),
        Pat::Reference(r) => bindings(&r.pat, out),
        Pat::Paren(p) => bindings(&p.pat, out),
        Pat::Tuple(t) => each(&mut t.elems.iter(), out),
        Pat::TupleStruct(t) => each(&mut t.elems.iter(), out),
        Pat::Slice(s) => each(&mut s.elems.iter(), out),
        Pat::Struct(s) => each(&mut s.fields.iter().map(|f| &*f.pat), out),
        Pat::Or(o) => each(&mut o.cases.iter().take(1), out),
        _ => {}
    }
}

fn uses(tree: &UseTree, prefix: &mut Vec<String>, scope: &[String], line: u32, out: &mut Facts) {
    match tree {
        UseTree::Path(p) => {
            prefix.push(name_of(&p.ident));
            uses(&p.tree, prefix, scope, line, out);
            prefix.pop();
        }
        UseTree::Name(n) => {
            let name = name_of(&n.ident);
            let mut path = prefix.clone();
            // `use a::b::{self}` names `b`.
            let alias = if name == "self" {
                prefix.last().cloned().unwrap_or(name)
            } else {
                path.push(name.clone());
                name
            };
            out.uses.push(UseFact { scope: scope.to_vec(), alias, path, line });
        }
        UseTree::Rename(r) => {
            let mut path = prefix.clone();
            let name = name_of(&r.ident);
            if name != "self" {
                path.push(name);
            }
            out.uses.push(UseFact { scope: scope.to_vec(), alias: name_of(&r.rename), path, line });
        }
        UseTree::Glob(_) => {
            let mut path = prefix.clone();
            path.push("*".into());
            out.uses.push(UseFact { scope: scope.to_vec(), alias: "*".into(), path, line });
        }
        UseTree::Group(g) => {
            for t in &g.items {
                uses(t, prefix, scope, line, out);
            }
        }
    }
}

/// The last name of a type's path: `Store` of `crate::db::Store<T>`, the referenced type's for `&T`.
pub(crate) fn last_name(t: &Type) -> Option<String> {
    match t {
        Type::Path(p) => p.path.segments.last().map(|s| name_of(&s.ident)),
        Type::Reference(r) => last_name(&r.elem),
        Type::Paren(p) => last_name(&p.elem),
        Type::Group(g) => last_name(&g.elem),
        _ => None,
    }
}

/// A type as written, with single spaces only where Rust needs them: `&mut Vec<String>`, `[u8; _]`.
pub(crate) fn ty(t: &Type) -> String {
    match t {
        Type::Path(p) => {
            let path = path_with_args(&p.path);
            match &p.qself {
                Some(q) => format!("<{} as …>::{path}", ty(&q.ty)),
                None => path,
            }
        }
        Type::Reference(r) => format!("&{}{}", if r.mutability.is_some() { "mut " } else { "" }, ty(&r.elem)),
        Type::Slice(s) => format!("[{}]", ty(&s.elem)),
        Type::Array(a) => format!("[{}; _]", ty(&a.elem)),
        Type::Tuple(t) => format!("({})", t.elems.iter().map(ty).collect::<Vec<_>>().join(", ")),
        Type::Ptr(p) => {
            format!("*{} {}", if matches!(p.mutability, syn::PointerMutability::Mut(_)) { "mut" } else { "const" }, ty(&p.elem))
        }
        Type::Paren(p) => ty(&p.elem),
        Type::Group(g) => ty(&g.elem),
        Type::ImplTrait(i) => format!("impl {}", bounds(i.bounds.iter())),
        Type::TraitObject(o) => format!("dyn {}", bounds(o.bounds.iter())),
        Type::Never(_) => "!".into(),
        _ => "_".into(),
    }
}

fn bounds<'b>(list: impl Iterator<Item = &'b syn::TypeParamBound>) -> String {
    list.filter_map(|b| match b {
        syn::TypeParamBound::Trait(t) => Some(path_with_args(&t.path)),
        _ => None,
    })
    .collect::<Vec<_>>()
    .join(" + ")
}

fn path_with_args(p: &syn::Path) -> String {
    p.segments
        .iter()
        .map(|s| match &s.arguments {
            PathArguments::None => name_of(&s.ident),
            PathArguments::AngleBracketed(a) => {
                let args: Vec<String> = a
                    .args
                    .iter()
                    .filter_map(|g| match g {
                        GenericArgument::Type(t) => Some(ty(t)),
                        GenericArgument::AssocType(at) => Some(format!("{} = {}", name_of(&at.ident), ty(&at.ty))),
                        _ => None,
                    })
                    .collect();
                if args.is_empty() { name_of(&s.ident) } else { format!("{}<{}>", name_of(&s.ident), args.join(", ")) }
            }
            PathArguments::Parenthesized(a) => {
                let inputs = a.inputs.iter().map(|arg| ty(&arg.ty)).collect::<Vec<_>>().join(", ");
                match &a.output {
                    ReturnType::Default => format!("{}({inputs})", name_of(&s.ident)),
                    ReturnType::Type(_, t) => format!("{}({inputs}) -> {}", name_of(&s.ident), ty(t)),
                }
            }
        })
        .collect::<Vec<_>>()
        .join("::")
}

#[cfg(test)]
mod tests {
    use super::*;

    const STORE: &str = r#"
use std::collections::{BTreeMap, HashMap as Map, self};
use crate::db::*;

pub struct Store { rows: Vec<String>, by_id: Map<u32, String> }
pub struct Pair(u8, &'static str);
enum Mode { A, B }

static mut COUNT: u32 = 0;
thread_local! { static CACHE: RefCell<Vec<u8>> = RefCell::new(Vec::new()); }

impl Store {
    pub fn new() -> Self { Self { rows: Vec::new(), by_id: Map::new() } }
    pub fn save(&mut self, row: String, id: u32) -> Result<(), Error> { Ok(()) }
    async fn load(&self, path: &std::path::Path) -> std::io::Result<Vec<u8>> { todo() }
}

trait Named { fn name(&self) -> String { String::new() } fn bare(&self); }

#[tokio::main]
async fn main() {}

mod inner {
    pub fn helper((a, b): (u8, u8)) {}
    mod deep;
}

#[path = "other/place.rs"]
mod moved;

#[cfg(test)]
mod tests { fn checks() {} }
"#;

    #[test]
    fn reads_functions_methods_and_their_written_types() {
        let f = read(STORE).unwrap();
        let ids: Vec<String> = f.fns.iter().map(FnFact::local_id).collect();
        assert_eq!(ids, ["Store.new", "Store.save", "Store.load", "Named.name", "main", "inner::helper", "tests::checks"]);
        let save = &f.fns[1];
        assert_eq!(
            save.params,
            [
                Param { name: "self".into(), ty: "&mut Self".into(), bindings: vec!["self".into()] },
                Param { name: "row".into(), ty: "String".into(), bindings: vec!["row".into()] },
                Param { name: "id".into(), ty: "u32".into(), bindings: vec!["id".into()] },
            ]
        );
        assert_eq!(save.ret.as_deref(), Some("Result<(), Error>"));
        assert_eq!(f.fns[2].params[1].ty, "&std::path::Path");
        assert!(f.fns[2].is_async && !f.fns[1].is_async);
        assert_eq!((f.fns[4].attrs.clone(), f.fns[4].line), (vec!["tokio::main".to_owned()], 21));
        assert_eq!(f.fns[5].params[0].name, "_");
        assert!(f.fns[6].test && !f.fns[5].test, "a #[cfg(test)] module's functions are tests");
    }

    #[test]
    fn reads_types_statics_uses_and_modules() {
        let f = read(STORE).unwrap();
        assert_eq!(f.types[0].fields, [("rows".to_owned(), "Vec<String>".to_owned()), ("by_id".to_owned(), "Map<u32, String>".to_owned())]);
        assert_eq!(f.types[1].fields, [("0".to_owned(), "u8".to_owned()), ("1".to_owned(), "&str".to_owned())]);
        assert_eq!(
            f.types.iter().map(|t| t.kind).collect::<Vec<_>>(),
            [TypeKind::Struct, TypeKind::Struct, TypeKind::Enum, TypeKind::Trait]
        );
        let statics: Vec<(&str, &str, bool, bool)> =
            f.statics.iter().map(|s| (s.name.as_str(), s.ty.as_str(), s.mutable, s.thread_local)).collect();
        assert_eq!(statics, [("COUNT", "u32", true, false), ("CACHE", "RefCell<Vec<u8>>", false, true)]);
        let uses: Vec<(&str, String)> = f.uses.iter().map(|u| (u.alias.as_str(), u.path.join("::"))).collect();
        assert_eq!(
            uses,
            [
                ("BTreeMap", "std::collections::BTreeMap".to_owned()),
                ("Map", "std::collections::HashMap".to_owned()),
                ("collections", "std::collections".to_owned()),
                ("*", "crate::db::*".to_owned()),
            ]
        );
        let mods: Vec<(String, &str, bool, Option<&str>, bool)> =
            f.mods.iter().map(|m| (m.scope.join("::"), m.name.as_str(), m.inline, m.path_attr.as_deref(), m.test)).collect();
        assert_eq!(
            mods,
            [
                (String::new(), "inner", true, None, false),
                ("inner".to_owned(), "deep", false, None, false),
                (String::new(), "moved", false, Some("other/place.rs"), false),
                (String::new(), "tests", true, None, true),
            ]
        );
    }

    #[test]
    fn a_file_that_does_not_parse_says_where() {
        let e = read("fn ok() {}\n\nfn broken( {\n").unwrap_err();
        assert_eq!(e.line, 3);
        assert!(!e.message.is_empty());
    }

    #[test]
    fn only_cfg_predicates_that_need_test_are_test_only() {
        let f = read(
            "#[cfg(not(test))] fn a() {}\n#[cfg(all(test, unix))] fn b() {}\n#[cfg(any(test, unix))] fn c() {}\n\
             #[cfg(any(test, all(test, unix)))] fn d() {}\n#[cfg(unix)] fn e() {}\n",
        )
        .unwrap();
        let tests: Vec<(&str, bool)> = f.fns.iter().map(|f| (f.name.as_str(), f.test)).collect();
        assert_eq!(tests, [("a", false), ("b", true), ("c", false), ("d", true), ("e", false)]);
    }

    #[test]
    fn a_declaration_knows_the_folders_of_the_inline_modules_around_it() {
        let f = read("#[path = \"alt\"] mod inline { mod child; mod plain { mod leaf; } }").unwrap();
        let dirs: Vec<(&str, String)> = f.mods.iter().map(|m| (m.name.as_str(), m.dirs.join("/"))).collect();
        assert_eq!(
            dirs,
            [("inline", String::new()), ("child", "alt".to_owned()), ("plain", "alt".to_owned()), ("leaf", "alt/plain".to_owned())]
        );
    }

    #[test]
    fn test_attributes_from_other_crates_and_test_only_traits_are_tests() {
        let f = read(
            "#[tokio::test] async fn a() {}\n#[cfg(test)] trait T { fn b(&self) {} }\ntrait U { #[cfg(test)] fn c(&self) {} fn d(&self) {} }\n",
        )
        .unwrap();
        let tests: Vec<(&str, bool)> = f.fns.iter().map(|f| (f.name.as_str(), f.test)).collect();
        assert_eq!(tests, [("a", true), ("b", true), ("c", true), ("d", false)]);
    }

    #[test]
    fn a_pattern_parameter_gives_the_names_it_binds() {
        let f = read("fn f((a, b): (u8, u8), P { x, y: r#type }: P, _: u8, r#ref: u8, [first, ..]: [u8; 2]) {}").unwrap();
        let bound: Vec<Vec<String>> = f.fns[0].params.iter().map(|p| p.bindings.clone()).collect();
        assert_eq!(
            bound,
            [vec!["a".to_owned(), "b".to_owned()], vec!["x".into(), "type".into()], vec![], vec!["ref".into()], vec!["first".into()]]
        );
    }

    #[test]
    fn an_impl_for_a_type_without_a_name_is_owned_by_the_type_as_written() {
        let f = read(
            "trait T { fn name(&self); }\nimpl T for [u8] { fn name(&self) {} }\nimpl T for (u8, u8) { fn name(&self) {} }\nfn name() {}",
        )
        .unwrap();
        let ids: Vec<String> = f.fns.iter().map(FnFact::local_id).collect();
        assert_eq!(ids, ["[u8].name", "(u8, u8).name", "name"]);
    }

    #[test]
    fn a_test_attribute_with_arguments_is_a_test_and_a_raw_module_name_loses_r_hash() {
        let f = read("#[tokio::test(flavor = \"multi_thread\")] async fn a() {}\nmod r#type;\nmod r#loop { mod inner; }\n").unwrap();
        assert!(f.fns[0].test);
        let mods: Vec<(&str, String)> = f.mods.iter().map(|m| (m.name.as_str(), m.dirs.join("/"))).collect();
        assert_eq!(mods, [("type", String::new()), ("loop", String::new()), ("inner", "loop".to_owned())]);
    }

    #[test]
    fn raw_identifiers_are_read_without_r_hash() {
        let f =
            read("use crate::r#type::{r#in as r#out};\nstruct r#S;\nstatic r#ST: u8 = 0;\nimpl r#S { fn r#match(&self) {} }\n").unwrap();
        assert_eq!(f.fns[0].local_id(), "S.match");
        assert_eq!((f.uses[0].alias.as_str(), f.uses[0].path.join("::")), ("out", "crate::type::in".to_owned()));
        assert_eq!((f.types[0].name.as_str(), f.statics[0].name.as_str()), ("S", "ST"));
    }
}
