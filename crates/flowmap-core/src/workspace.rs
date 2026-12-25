//! Stage 1: per-file facts (Tier 1). Reads every `.ts`/`.tsx` file under the workspace root,
//! parses it with oxc and indexes its functions and imports. Nothing in the workspace is executed.

use crate::catalog::Catalog;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentExpression, AssignmentOperator, AssignmentTarget, BindingPattern, CallExpression, Class,
    ClassElement, Declaration, ExportDefaultDeclarationKind, Expression, FormalParameters, Function, ImportDeclarationSpecifier,
    MethodDefinitionKind, ModuleExportName, ObjectPropertyKind, Program, PropertyKey, Statement, TSInterfaceDeclaration, TSType,
    TSTypeAnnotation, TSTypeName, VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::SourceType;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::AnalyzeError;
use crate::arena::Arena;

/// Files larger than this are skipped (design doc, Security).
pub(crate) const MAX_FILE_BYTES: u64 = 1 << 20;

/// Source text of every file, loaded before parsing so the ASTs can borrow it.
#[derive(Debug)]
pub struct Sources {
    pub rels: Vec<String>,
    pub paths: Vec<PathBuf>,
    pub texts: Vec<String>,
    /// Workspace packages: each `package.json`'s `name` and its folder, relative to the
    /// root (`""` for the root itself). Only the name is read (Rule 1.14).
    pub packages: Vec<(String, String)>,
    /// Each package's entry files, by name: what `exports`, `module`, `main` and `types`
    /// name, read as data, with a build folder (`dist/`) mapped to `src/` (Rule 1.14).
    pub entries: HashMap<String, Vec<String>>,
}

/// The files a package's manifest says it starts from, relative to its folder and without
/// extensions: the build output it names is mapped back to the source it was built from.
fn package_entries(json: &serde_json::Value) -> Vec<String> {
    let exports = json.get("exports");
    let dot = exports.map(|e| e.get(".").unwrap_or(e));
    let mut named = export_targets(dot);
    for k in ["types", "typings", "module", "main"] {
        named.extend(json.get(k).and_then(|v| v.as_str()).map(str::to_owned));
    }
    let mut out = sources_of(named);
    out.push("src/index".to_owned());
    out.push("index".to_owned());
    let mut seen = HashSet::new();
    out.retain(|e| seen.insert(e.clone()));
    out
}

/// A package's subpath exports, `"./bullmq": { "import": "./dist/providers/bullmq.js" }`: each
/// subpath without its `./` and the files it starts from, as `package_entries` reads them.
/// Patterns (`./*`) are left to the folder lookup.
fn subpath_entries(json: &serde_json::Value) -> Vec<(String, Vec<String>)> {
    let Some(serde_json::Value::Object(map)) = json.get("exports") else {
        return Vec::new();
    };
    map.iter()
        .filter_map(|(k, v)| {
            let sub = k.strip_prefix("./").filter(|s| !s.is_empty() && !s.contains('*'))?;
            let files = sources_of(export_targets(Some(v)));
            (!files.is_empty()).then(|| (sub.to_owned(), files))
        })
        .collect()
}

/// The paths one `exports` entry names: a string, or its `types`, `import`, `default` and
/// `require` conditions.
fn export_targets(v: Option<&serde_json::Value>) -> Vec<String> {
    match v {
        Some(serde_json::Value::String(t)) => vec![t.clone()],
        Some(serde_json::Value::Object(o)) => {
            ["types", "import", "default", "require"].iter().filter_map(|k| o.get(*k).and_then(|v| v.as_str()).map(str::to_owned)).collect()
        }
        _ => Vec::new(),
    }
}

/// Paths a manifest names, without extensions, each followed by the `src/` file a build
/// folder's output was made from. Paths that leave the package are dropped.
fn sources_of(named: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for t in named {
        let t = t.trim_start_matches("./");
        let t = t
            .strip_suffix(".d.ts")
            .or_else(|| t.strip_suffix(".js"))
            .or_else(|| t.strip_suffix(".mjs"))
            .or_else(|| t.strip_suffix(".cjs"))
            .unwrap_or(t);
        if t.contains("..") {
            continue;
        }
        out.push(t.to_owned());
        for build in ["dist/", "build/", "lib/", "out/"] {
            if let Some(rest) = t.strip_prefix(build) {
                out.push(format!("src/{rest}"));
            }
        }
    }
    out
}

impl Sources {
    /// # Errors
    ///
    /// `AnalyzeError::Io` when `root` or a file under it cannot be read.
    pub fn load(root: &Path) -> Result<Self, AnalyzeError> {
        let mut paths = Vec::new();
        let mut manifests = Vec::new();
        collect(root, &mut paths, &mut manifests)?;
        let rel = |p: &Path| p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/");
        let mut files = Vec::new();
        for m in manifests {
            let Ok(meta) = std::fs::symlink_metadata(&m) else {
                continue;
            };
            if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&m) {
                files.push((rel(&m), text));
            }
        }
        for p in paths {
            let meta = std::fs::symlink_metadata(&p).map_err(|e| AnalyzeError::Io(p.clone(), e))?;
            if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let text = std::fs::read_to_string(&p).map_err(|e| AnalyzeError::Io(p.clone(), e))?;
            files.push((rel(&p), text));
        }
        Ok(Self::from_files(root, files))
    }

    /// Sources from files already read, by path relative to `root` with `/` between names:
    /// the code at an earlier commit (design: Comparing commits). Only the files the folder
    /// walk would keep are kept: sources, and `package.json` for workspace packages.
    #[must_use]
    pub fn from_files(root: &Path, mut files: Vec<(String, String)>) -> Self {
        files.sort();
        let mut packages = Vec::new();
        let mut entries = HashMap::new();
        let mut rels = Vec::new();
        let mut paths = Vec::new();
        let mut texts = Vec::new();
        for (rel, text) in files {
            if !is_kept(&rel) || text.len() as u64 > MAX_FILE_BYTES {
                continue;
            }
            if rel == "package.json" || rel.ends_with("/package.json") {
                let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
                    continue;
                };
                let Some(name) = json.get("name").and_then(|n| n.as_str()) else {
                    continue;
                };
                let dir = rel.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
                entries.insert(name.to_owned(), package_entries(&json));
                for (sub, files) in subpath_entries(&json) {
                    entries.insert(format!("{name}/{sub}"), files);
                }
                packages.push((name.to_owned(), dir));
                continue;
            }
            paths.push(root.join(&rel));
            rels.push(rel);
            texts.push(text);
        }
        Self { rels, paths, texts, packages, entries }
    }
}

/// Whether the folder walk keeps a file at this relative path: no `node_modules` or dot
/// folders, and a source file (not `.d.ts`, not `.min.js`) or a `package.json`.
pub(crate) fn is_kept(rel: &str) -> bool {
    let mut parts: Vec<&str> = rel.split('/').collect();
    let Some(name) = parts.pop() else {
        return false;
    };
    if parts.iter().any(|d| d.is_empty() || *d == "node_modules" || d.starts_with('.')) {
        return false;
    }
    is_source_name(name) || name == "package.json"
}

fn is_source_name(name: &str) -> bool {
    [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"].iter().any(|x| name.ends_with(x))
        && !name.ends_with(".d.ts")
        && !name.ends_with(".min.js")
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>, manifests: &mut Vec<PathBuf>) -> Result<(), AnalyzeError> {
    let entries = std::fs::read_dir(dir).map_err(|e| AnalyzeError::Io(dir.into(), e))?;
    for e in entries.flatten() {
        let p = e.path();
        // Never follow symlinks out of the workspace.
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if ft.is_dir() {
            if name != "node_modules" && !name.starts_with('.') {
                collect(&p, out, manifests)?;
            }
        } else if name == "package.json" {
            manifests.push(p);
        } else if is_source_name(&name) {
            out.push(p);
        }
    }
    Ok(())
}

/// A function the analyzer can enter.
#[derive(Debug, Clone, Copy)]
pub enum FnDef<'a> {
    Func(&'a Function<'a>),
    Arrow(&'a ArrowFunctionExpression<'a>),
}

impl<'a> FnDef<'a> {
    /// Byte offset where the function starts.
    pub const fn span_start(&self) -> u32 {
        match self {
            FnDef::Func(f) => f.span.start,
            FnDef::Arrow(a) => a.span.start,
        }
    }

    /// Byte offset where the function ends.
    pub const fn span_end(&self) -> usize {
        match self {
            FnDef::Func(f) => f.span.end as usize,
            FnDef::Arrow(a) => a.span.end as usize,
        }
    }

    pub fn params(&self) -> &'a FormalParameters<'a> {
        match self {
            FnDef::Func(f) => &f.params,
            FnDef::Arrow(a) => &a.params,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Import {
    /// Index of the workspace file the import resolves to; `None` for packages.
    pub file: Option<usize>,
    /// The specifier as written, e.g. `react` or `./cards`.
    pub module: String,
    pub name: String,
}

#[derive(Debug)]
pub(crate) struct File<'a> {
    pub rel: String,
    pub text: &'a str,
    pub fns: HashMap<String, FnDef<'a>>,
    pub imports: HashMap<String, Import>,
    /// Module-level stores (Rule 3.1): `let`/`var` bindings, and `const` objects that are mutated.
    pub stores: HashSet<String>,
    /// `export { Local as Exported }`: exported name to local name.
    pub exports: HashMap<String, String>,
    /// The exported names that are types only (`export type { a as B }`, `export { type a as B }`):
    /// kept in `exports` for naming types, but nothing calls them.
    pub type_exports: HashSet<String>,
    /// `export { X as Y } from "./m"`: exported name to the file and its name there.
    pub reexports: HashMap<String, (Option<usize>, String)>,
    /// `export * from "./m"`.
    pub star_exports: Vec<usize>,
    /// Classes declared in the file, by name.
    pub classes: HashMap<String, ClassInfo>,
    /// Getter boxes (`Class.name`); a setter's box is `Class.name=`.
    pub getters: HashSet<String>,
    /// `res.set = res.header = function …`: a second name for a box (Rule 1.13).
    pub aliases: HashMap<String, String>,
    /// Module objects made by `Object.create(X.prototype)`: the module and class of X.
    pub prototypes: HashMap<String, (String, String)>,
    /// Interfaces and type aliases declared in the file, for written types (Rule 1.15).
    pub types: HashMap<String, TypeDef<'a>>,
    /// The parsed file, for what is read from the whole of it (JSX at the top level too).
    pub program: &'a Program<'a>,
}

/// A type the file declares.
#[derive(Debug, Clone, Copy)]
pub(crate) enum TypeDef<'a> {
    Alias(&'a TSType<'a>),
    /// An interface, with what it extends: its members include those it inherits.
    Interface(&'a TSInterfaceDeclaration<'a>),
}

/// How many local aliases deep a written type is followed (`type Again = Registry`, `type Registry = Jobs`).
pub(crate) const MAX_ALIAS_DEPTH: u8 = 4;

impl File<'_> {
    /// The type a written type name stands for: local aliases followed, at most `MAX_ALIAS_DEPTH`
    /// of them, while each names one type. `type Registry = Jobs` makes `Registry` read as `Jobs`.
    pub(crate) fn alias_target(&self, name: &str) -> String {
        let mut name = name.to_owned();
        for _ in 0..MAX_ALIAS_DEPTH {
            match self.types.get(name.as_str()) {
                Some(TypeDef::Alias(t)) => match type_ref_name(t) {
                    Some(next) => name = next,
                    None => break,
                },
                _ => break,
            }
        }
        name
    }

    /// The source text of a span oxc gave for this file.
    #[expect(clippy::string_slice, reason = "oxc's spans of this text fall on its char boundaries")]
    pub(crate) fn source(&self, span: oxc_span::Span) -> &str {
        &self.text[span.start as usize..span.end as usize]
    }

    /// The box a function name in this file is: itself, or the box it is another name for.
    pub(crate) fn box_name(&self, name: &str) -> Option<String> {
        if self.fns.contains_key(name) {
            return Some(name.to_owned());
        }
        self.aliases.get(name).filter(|n| self.fns.contains_key(*n)).cloned()
    }
}

/// What a class field may hold, as the code assigns it: the field's initializer and every
/// `this.field = …` in the class or a subclass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldValue {
    /// A name: a workspace function when it resolves to one, else unknown (a parameter).
    Name(String),
    /// `new C(…)`, by the class's local name.
    New(String),
    /// Anything else: a member, a call, a parameter's property.
    Unknown,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ClassInfo {
    /// The `extends` name as written in the file.
    pub superclass: Option<String>,
    /// The `implements` names as written in the file.
    pub implements: Vec<String>,
    pub fields: HashMap<String, Vec<FieldValue>>,
    /// `Object.assign(this, …)`: any field may hold anything.
    pub assigns_any: bool,
    /// The written type name of a field, from its annotation or a constructor parameter
    /// property (`constructor(private prismaClient: PrismaClient)`).
    pub field_types: HashMap<String, String>,
}

#[derive(Debug)]
pub struct Workspace<'a> {
    pub(crate) files: Arena<File<'a>>,
    pub catalog: &'a Catalog,
    lookup: Lookup,
}

/// What a specifier can name: the workspace's files, and its packages by name.
#[derive(Debug)]
pub(crate) struct Lookup {
    files: HashMap<String, usize>,
    packages: Vec<(String, String)>,
    entries: HashMap<String, Vec<String>>,
}

impl Lookup {
    fn get(&self, rel: &str) -> Option<&usize> {
        self.files.get(rel)
    }
}

/// Parses every source. The allocators and the returned programs must outlive the workspace.
/// One thread: oxc's trees live in single-threaded arenas, and parsing excalidraw's 536
/// files takes about 65 ms, well inside the compiler's start, which runs alongside.
pub(crate) fn parse<'a>(sources: &'a Sources, allocs: &'a [Allocator], broken: &mut Vec<crate::diagnostics::Broken>) -> Vec<Program<'a>> {
    sources
        .texts
        .iter()
        .zip(&sources.paths)
        .zip(allocs)
        .zip(&sources.rels)
        .map(|(((text, path), alloc), rel)| {
            let st = SourceType::from_path(path).unwrap_or_else(|_| SourceType::tsx());
            let ret = Parser::new(alloc, text, st).parse();
            // A file mid-edit: its first error, so the app can say where (design: Edge cases).
            if let Some(e) = ret.diagnostics.first() {
                let at = e.labels.first().map_or(0, |l| l.offset() as usize);
                let line = text.get(..at).map_or(1, |t| t.matches('\n').count() + 1);
                #[expect(clippy::cast_possible_truncation, reason = "files are at most 1 MB, so line numbers fit in u32")]
                broken.push(crate::diagnostics::Broken { file: rel.clone(), line: line as u32, message: e.message.to_string() });
            }
            ret.program
        })
        .collect()
}

impl<'a> Workspace<'a> {
    pub fn index(sources: &'a Sources, programs: &'a [Program<'a>], catalog: &'a Catalog) -> Self {
        let by_rel = Lookup {
            files: sources.rels.iter().enumerate().map(|(i, r)| (r.clone(), i)).collect(),
            packages: sources.packages.clone(),
            entries: sources.entries.clone(),
        };
        let mut files = Arena::new();
        // `parse` makes one program per source, in the same order.
        for ((program, rel), text) in programs.iter().zip(&sources.rels).zip(&sources.texts) {
            let mut file = File {
                rel: rel.clone(),
                text,
                fns: HashMap::new(),
                imports: HashMap::new(),
                stores: HashSet::new(),
                exports: HashMap::new(),
                type_exports: HashSet::new(),
                reexports: HashMap::new(),
                star_exports: Vec::new(),
                classes: HashMap::new(),
                getters: HashSet::new(),
                aliases: HashMap::new(),
                prototypes: HashMap::new(),
                types: HashMap::new(),
                program,
            };
            for stmt in &program.body {
                index_statement(&mut file, stmt, &by_rel);
            }
            file.stores = module_stores(program, catalog);
            files.push(file);
        }
        Workspace { files, catalog, lookup: by_rel }
    }

    /// Whether a specifier names a workspace file rather than an outside package: a
    /// relative path, or a workspace package's name.
    /// The workspace package a file is in: the `package.json` name of the deepest folder
    /// above it that has one (Rule 1.14).
    pub fn package_of(&self, file: usize) -> Option<String> {
        self.package_at(&self.files.at(file).rel)
    }

    /// The module a type name in `file` comes from, for the catalog: a workspace file's
    /// package by its `package.json` name, so `../providers.js` in packages/crm is
    /// `@outreach/crm`; else the specifier as written; a global or local type is `""`.
    pub(crate) fn type_module(&self, file: &File<'_>, name: &str) -> String {
        file.imports.get(name).map_or_else(String::new, |i| i.file.and_then(|t| self.package_of(t)).unwrap_or_else(|| i.module.clone()))
    }

    /// A type name in `file`, by `type_module`'s module and the name that module declares it
    /// under: `import type { QueueProvider as Provider }` names `Provider` `QueueProvider`, so
    /// the catalog and seams match what the package declares. A default or whole-module import
    /// keeps the file's name.
    pub(crate) fn type_name(&self, file: &File<'_>, local: &str) -> (String, String) {
        let name = file.imports.get(local).filter(|i| i.name != "default" && i.name != "*").map_or(local, |i| i.name.as_str());
        (self.type_module(file, local), name.to_owned())
    }

    /// The workspace package of the file at `rel`, as `package_of` reads it.
    pub fn package_at(&self, rel: &str) -> Option<String> {
        self.lookup
            .packages
            .iter()
            .filter(|(_, dir)| dir.is_empty() || rel.starts_with(&format!("{dir}/")))
            .max_by_key(|(_, dir)| dir.len())
            .map(|(n, _)| n.clone())
    }

    /// Whether `name` is a workspace package's own name, whether or not its root entry
    /// resolves to a file (a package may export only subpaths).
    pub(crate) fn is_package(&self, name: &str) -> bool {
        self.lookup.packages.iter().any(|(n, _)| n == name)
    }

    pub fn is_workspace_specifier(&self, spec: &str) -> bool {
        spec.starts_with('.') || self.lookup.packages.iter().any(|(n, _)| spec == n || spec.starts_with(&format!("{n}/")))
    }

    pub fn box_id(&self, file: usize, name: &str) -> String {
        format!("{}#{}", self.files.at(file).rel, name)
    }

    /// Finds a function by box id (`file#name`).
    pub fn find(&self, box_id: &str) -> Option<(usize, FnDef<'a>)> {
        let (rel, name) = box_id.split_once('#')?;
        let i = self.files.iter().position(|f| f.rel == rel)?;
        self.files.at(i).fns.get(name).map(|d| (i, *d))
    }

    /// The workspace file a relative specifier written in `file` names, as for `import()`.
    pub fn resolve_module(&self, file: usize, spec: &str) -> Option<usize> {
        resolve_specifier(&self.files.at(file).rel, spec, &self.lookup)
    }

    /// Resolves a name used as a callee in `file` to a workspace function.
    pub fn resolve(&self, file: usize, name: &str) -> Option<(usize, String)> {
        let f = self.files.at(file);
        if let Some(n) = f.box_name(name) {
            return Some((file, n));
        }
        // `backend.openProject`: a function property of an imported object (Rule 1.10).
        let (root, rest) = match name.split_once('.') {
            Some((r, m)) => (r, Some(m)),
            None => (name, None),
        };
        let imp = f.imports.get(root)?;
        // `const utils = require('./utils')`: the whole module, or the object it exports
        // with `module.exports = res` (Rule 1.13).
        let (target, full) = if imp.name == "*" {
            let t = imp.file?;
            let whole = self.files.at(t).exports.get("*").cloned();
            let full = match (whole, rest) {
                (Some(obj), Some(m)) => format!("{obj}.{m}"),
                (Some(obj), None) => obj,
                (None, Some(m)) => m.to_owned(),
                (None, None) => return None,
            };
            let (t, n) = self.follow(t, &full, 0)?;
            (t, n)
        } else {
            let (target, local) = self.follow(imp.file?, &imp.name, 0)?;
            let full = match rest {
                Some(m) => format!("{local}.{m}"),
                None => local,
            };
            (target, full)
        };
        let n = self.files.at(target).box_name(&full)?;
        Some((target, n))
    }

    /// The class a name in `file` refers to: declared there, or imported.
    pub fn resolve_class(&self, file: usize, name: &str) -> Option<(usize, String)> {
        let f = self.files.at(file);
        if f.classes.contains_key(name) {
            return Some((file, name.to_owned()));
        }
        let imp = f.imports.get(name)?;
        let (target, local) = self.follow(imp.file?, &imp.name, 0)?;
        self.files.at(target).classes.contains_key(&local).then_some((target, local))
    }

    /// Where a name exported by `file` is defined: through `export { a as b }`,
    /// `export { b } from "./m"` and `export * from "./m"`.
    fn follow(&self, file: usize, name: &str, depth: usize) -> Option<(usize, String)> {
        let defines = |f: &File<'_>, n: &str| {
            f.fns.contains_key(n) || f.classes.contains_key(n) || f.fns.keys().any(|k| k.starts_with(&format!("{n}.")))
        };
        self.follow_by(file, name, depth, &defines)
    }

    /// `follow`, a star export taken when its file `defines` the name: a value or, for a type, a type.
    fn follow_by(&self, file: usize, name: &str, depth: usize, defines: &impl Fn(&File<'_>, &str) -> bool) -> Option<(usize, String)> {
        let f = self.files.at(file);
        let root = name.split('.').next().unwrap_or(name);
        if let Some(local) = f.exports.get(name) {
            return Some((file, local.clone()));
        }
        if defines(f, root) || depth > 8 {
            return Some((file, name.to_owned()));
        }
        if let Some((t, n)) = f.reexports.get(name) {
            return self.follow_by((*t)?, n, depth + 1, defines);
        }
        for &t in &f.star_exports {
            if let Some((tf, n)) = self.follow_by(t, name, depth + 1, defines)
                && defines(self.files.at(tf), n.split('.').next().unwrap_or(&n))
            {
                return Some((tf, n));
            }
        }
        Some((file, name.to_owned()))
    }

    /// Whether `function`, a call named by a workspace type (`Providers.hubspot.createDeal`), is
    /// a method a workspace interface declares: the first name a class or interface of
    /// package `module`, each middle name a field followed by its written type, the last a
    /// method signature of the interface reached (design: Teaching Flowmap). Methods of values
    /// that are not workspace interfaces (`name.localeCompare`, a schema's `parse`) are not.
    pub(crate) fn declares_method(&self, module: &str, function: &str) -> bool {
        self.seam_method(module, function).is_some()
    }

    /// Where the type a seam method returns is declared, as `declares_method` finds the
    /// method: `QueueProvider.createQueue` returns a `QueueClient` (a `Promise` of one counts
    /// as one).
    pub(crate) fn seam_returns(&self, module: &str, function: &str) -> Option<(usize, String)> {
        self.seam_method(module, function).and_then(|m| m.returns)
    }

    /// The interface method `function` names, by `declares_method`'s path, and its return
    /// type when one is written that the workspace declares.
    fn seam_method(&self, module: &str, function: &str) -> Option<Seam> {
        let names: Vec<&str> = function.split('.').collect();
        let [first, fields @ .., method] = names.as_slice() else {
            return None;
        };
        let in_package: Vec<usize> = (0..self.files.len()).filter(|&i| self.package_of(i).as_deref() == Some(module)).collect();
        // Exported under another name (`export { Provider as QueueProvider }`, from `./types`
        // too, or imported from there first): found where it is declared; the call keeps the public name.
        let start = |i: usize| self.follow_by(i, first, 0, &reaches_type).and_then(|(t, local)| self.type_at(t, &local));
        // The package's entry decides when it names the type, as `public_type_name` reads it; one with no root entry
        // (only subpaths), or whose entry does not name it, by what any of its files exports, never a private namesake.
        let entry = in_package.first().and_then(|&i| resolve_specifier(&self.files.at(i).rel, module, &self.lookup));
        let exported = |i: usize| {
            let f = self.files.at(i);
            f.exports.contains_key(*first) || f.reexports.contains_key(*first)
        };
        let starts: Vec<(usize, String)> = entry
            .and_then(start)
            .map_or_else(|| in_package.iter().filter(|&&i| exported(i)).filter_map(|&i| start(i)).collect(), |s| vec![s]);
        starts.into_iter().find_map(|start| {
            let mut at = Some(start);
            for field in fields {
                at = at.and_then(|(f, t)| self.field_type(f, &t, field));
            }
            at.and_then(|(f, t)| self.interface_method(f, &t, method))
        })
    }

    /// The type a field of class or interface `ty` (declared in `file`) is written with, where
    /// that type is declared; an interface's inherited fields too.
    fn field_type(&self, file: usize, ty: &str, field: &str) -> Option<(usize, String)> {
        self.inherited(file, ty, &|f, t| self.own_field_type(f, t, field))
    }

    fn own_field_type(&self, file: usize, ty: &str, field: &str) -> Option<(usize, String)> {
        let f = self.files.at(file);
        let written = match (f.classes.get(ty), f.types.get(ty)) {
            (Some(c), _) => c.field_types.get(field).cloned(),
            (None, Some(TypeDef::Interface(i))) => i.body.body.iter().find_map(|m| match m {
                oxc_ast::ast::TSSignature::TSPropertySignature(p) if key_name(&p.key).as_deref() == Some(field) => {
                    match &p.type_annotation.as_ref()?.type_annotation {
                        TSType::TSTypeReference(r) => match &r.type_name {
                            TSTypeName::IdentifierReference(id) => Some(id.name.to_string()),
                            _ => None,
                        },
                        _ => None,
                    }
                }
                _ => None,
            }),
            _ => None,
        }?;
        self.type_at(file, &written)
    }

    /// Where a type name used in `file` is declared: in the file, or in the file it imports
    /// it from, through barrels that import it and export it again (`import type { A } from
    /// "./types"; export type { A }`), behind `export * from "./barrel"` too, at most 8 steps.
    /// An alias naming one type is followed to it (`type Client = QueueClient`); when what it
    /// names is not found, or the aliases go round, the last alias is the declaration.
    fn type_at(&self, file: usize, name: &str) -> Option<(usize, String)> {
        // Behind `export * from "./types"` an interface is defined as a type, not a value.
        let declares = |f: &File<'_>, n: &str| f.types.contains_key(n) || f.classes.contains_key(n);
        let mut at = (file, name.to_owned());
        let mut alias = None;
        let mut seen = HashSet::new();
        for _ in 0..=8 {
            let f = self.files.at(at.0);
            if !seen.insert(at.clone()) {
                return alias;
            }
            if declares(f, &at.1) {
                match f.types.get(&at.1) {
                    Some(TypeDef::Alias(t)) if let Some(next) = type_ref_name(t) => {
                        alias = Some(at.clone());
                        at.1 = next;
                        continue;
                    }
                    _ => return Some(at),
                }
            }
            let Some(next) = f.imports.get(&at.1).and_then(|imp| self.follow_by(imp.file?, &imp.name, 0, &reaches_type)) else {
                return alias;
            };
            at = next;
        }
        alias
    }

    /// The name a type declared as `t` in `tf` is exported under by its package, for the
    /// catalog: `export { Client as QueueClient }` names `Client` `QueueClient`. The package's
    /// entry is looked in first, then its other files; a type exported under no other name keeps `t`,
    /// and so does one the entry names `t` in an export (`export { Client, Client as Legacy }`,
    /// `export interface Client`, or `export *` from a file that exports it so), or, in a package
    /// with no root entry, one any of its files names so.
    pub(crate) fn public_type_name(&self, tf: usize, t: &str) -> String {
        let Some(package) = self.package_of(tf) else {
            return t.to_owned();
        };
        let is_it = |i: usize, e: &str| {
            self.follow_by(i, e, 0, &reaches_type).and_then(|(file, local)| self.type_at(file, &local)) == Some((tf, t.to_owned()))
        };
        let entry = resolve_specifier(&self.files.at(tf).rel, &package, &self.lookup);
        // Its own name exported by the entry, or by a file the entry's `export *` reaches.
        let exports_own = |f: &File<'_>| f.exports.contains_key(t) || f.reexports.contains_key(t);
        let named_own = |i: usize| {
            let f = self.files.at(i);
            let starred = || {
                f.star_exports.iter().any(|&s| self.follow_by(s, t, 1, &reaches_type).is_some_and(|(sf, _)| exports_own(self.files.at(sf))))
            };
            (exports_own(f) || starred()) && is_it(i, t)
        };
        let package = package.as_str();
        let others = || (0..self.files.len()).filter(move |&i| Some(i) != entry && self.package_of(i).as_deref() == Some(package));
        // A package with no root entry (only subpaths) keeps the name if any of its files exports it so.
        let own = entry.map_or_else(|| others().any(named_own), named_own);
        if own {
            return t.to_owned();
        }
        entry
            .into_iter()
            .chain(others())
            .find_map(|i| {
                let f = self.files.at(i);
                let mut names: Vec<&String> =
                    f.exports.keys().chain(f.reexports.keys()).filter(|e| !matches!(e.as_str(), "default" | "*")).collect();
                names.sort();
                names.into_iter().find(|e| e.as_str() != t && is_it(i, e))
            })
            .map_or_else(|| t.to_owned(), Clone::clone)
    }

    /// What `find` finds in interface `ty` of `file`, else in the interfaces it extends, nearest
    /// first, each where it is declared; interfaces that extend each other end it.
    fn inherited<T>(&self, file: usize, ty: &str, find: &dyn Fn(usize, &str) -> Option<T>) -> Option<T> {
        let mut todo = vec![(file, ty.to_owned())];
        let mut seen = HashSet::new();
        while let Some((f, t)) = todo.pop() {
            if seen.len() >= 16 || !seen.insert((f, t.clone())) {
                continue;
            }
            if let Some(found) = find(f, &t) {
                return Some(found);
            }
            if let Some(TypeDef::Interface(i)) = self.files.at(f).types.get(&t) {
                // Reversed, so the first one written is looked in first.
                todo.extend(i.extends.iter().rev().filter_map(|h| match &h.type_name {
                    TSTypeName::IdentifierReference(id) => self.type_at(f, id.name.as_str()),
                    _ => None,
                }));
            }
        }
        None
    }

    /// Whether interface `ty` in `file` declares `method` (a method signature, or a property
    /// whose type is a function), itself or through what it extends, and then where its return
    /// type is declared.
    fn interface_method(&self, file: usize, ty: &str, method: &str) -> Option<Seam> {
        self.inherited(file, ty, &|f, t| self.own_interface_method(f, t, method))
    }

    fn own_interface_method(&self, file: usize, ty: &str, method: &str) -> Option<Seam> {
        let Some(TypeDef::Interface(i)) = self.files.at(file).types.get(ty) else {
            return None;
        };
        i.body.body.iter().find_map(|m| {
            let returns = match m {
                oxc_ast::ast::TSSignature::TSMethodSignature(s) if key_name(&s.key).as_deref() == Some(method) => {
                    s.return_type.as_ref().map(|r| &r.type_annotation)
                }
                oxc_ast::ast::TSSignature::TSPropertySignature(p) if key_name(&p.key).as_deref() == Some(method) => {
                    match &p.type_annotation.as_ref()?.type_annotation {
                        TSType::TSFunctionType(f) => Some(&f.return_type.type_annotation),
                        _ => return None,
                    }
                }
                _ => return None,
            };
            Some(Seam { returns: returns.and_then(|t| self.named_type(file, t)) })
        })
    }

    /// Where a written type reference is declared, `Promise<T>` read as `T`.
    fn named_type(&self, file: usize, t: &TSType<'_>) -> Option<(usize, String)> {
        let TSType::TSTypeReference(r) = t else {
            return None;
        };
        let TSTypeName::IdentifierReference(id) = &r.type_name else {
            return None;
        };
        if id.name == "Promise" {
            return self.named_type(file, r.type_arguments.as_ref()?.params.first()?);
        }
        self.type_at(file, id.name.as_str())
    }

    /// The interfaces a class or its superclasses implement, each by the package of the file
    /// that declares it and the name the package exports it under (`public_type_name`):
    /// `BullMQProvider implements QueueProvider` is `("@outreach/queue", "QueueProvider")`.
    /// Then what those extend (`ExtendedClient extends QueueClient`), nearest first, at most 16.
    pub(crate) fn implemented(&self, file: usize, class: &str) -> Vec<(String, String)> {
        let mut found: Vec<(usize, String)> = Vec::new();
        let (mut f, mut c) = (file, class.to_owned());
        for _ in 0..16 {
            for name in self.files.at(f).classes.get(&c).map(|i| i.implements.as_slice()).unwrap_or_default() {
                if let Some(at) = self.type_at(f, name)
                    && !found.contains(&at)
                {
                    found.push(at);
                }
            }
            match self.superclass(f, &c) {
                Some(next) => (f, c) = next,
                None => break,
            }
        }
        let direct = found.len();
        let mut next = 0;
        while let Some((f, t)) = found.get(next).cloned() {
            next += 1;
            let Some(TypeDef::Interface(i)) = self.files.at(f).types.get(&t) else { continue };
            for h in &i.extends {
                if let TSTypeName::IdentifierReference(id) = &h.type_name
                    && let Some(at) = self.type_at(f, id.name.as_str())
                    && found.len() < direct + 16
                    && !found.contains(&at)
                {
                    found.push(at);
                }
            }
        }
        let mut out = Vec::new();
        for (tf, t) in found {
            if let Some(package) = self.package_of(tf) {
                let named = (package, self.public_type_name(tf, &t));
                if !out.contains(&named) {
                    out.push(named);
                }
            }
        }
        out
    }

    /// The superclass of a class, when it is in the workspace.
    pub fn superclass(&self, file: usize, class: &str) -> Option<(usize, String)> {
        let sup = self.files.at(file).classes.get(class)?.superclass.as_ref()?;
        self.resolve_class(file, sup)
    }

    /// The box of method `m` of a class or the nearest superclass that defines it.
    pub fn method(&self, file: usize, class: &str, m: &str) -> Option<(usize, String)> {
        let (mut f, mut c) = (file, class.to_owned());
        for _ in 0..16 {
            if let Some(name) = self.files.at(f).box_name(&format!("{c}.{m}")) {
                return Some((f, name));
            }
            (f, c) = self.superclass(f, &c)?;
        }
        None
    }

    /// Whether a class or one of its superclasses declares field `name`.
    pub fn has_field(&self, file: usize, class: &str, name: &str) -> bool {
        let (mut f, mut c) = (file, class.to_owned());
        for _ in 0..16 {
            if self.files.at(f).classes.get(&c).is_some_and(|i| i.fields.contains_key(name)) {
                return true;
            }
            match self.superclass(f, &c) {
                Some(next) => (f, c) = next,
                None => return false,
            }
        }
        false
    }

    /// Every value the workspace assigns to field `name` of a class: in the class, its
    /// superclasses and its subclasses (Rule 1.11). Each comes with the file it is written in.
    pub fn field_values(&self, file: usize, class: &str, name: &str) -> Vec<(usize, FieldValue)> {
        let mut family = vec![(file, class.to_owned())];
        let mut cur = (file, class.to_owned());
        while let Some(up) = self.superclass(cur.0, &cur.1) {
            if family.contains(&up) || family.len() > 16 {
                break;
            }
            family.push(up.clone());
            cur = up;
        }
        // Subclasses anywhere in the workspace whose chain reaches the class.
        for (fi, f) in self.files.iter().enumerate() {
            for c in f.classes.keys() {
                let mut at = (fi, c.clone());
                for _ in 0..16 {
                    let Some(up) = self.superclass(at.0, &at.1) else {
                        break;
                    };
                    if up == (file, class.to_owned()) {
                        if !family.contains(&(fi, c.clone())) {
                            family.push((fi, c.clone()));
                        }
                        break;
                    }
                    at = up;
                }
            }
        }
        let mut out = Vec::new();
        for (fi, c) in family {
            let Some(info) = self.files.at(fi).classes.get(&c) else {
                continue;
            };
            if info.assigns_any {
                out.push((fi, FieldValue::Unknown));
            }
            for v in info.fields.get(name).into_iter().flatten() {
                if !out.contains(&(fi, v.clone())) {
                    out.push((fi, v.clone()));
                }
            }
        }
        out
    }
}

fn index_statement<'a>(file: &mut File<'a>, stmt: &'a Statement<'a>, by_rel: &Lookup) {
    match stmt {
        Statement::ImportDeclaration(imp) => {
            let module = imp.source.value.as_str().unwrap_or("").to_owned();
            let target = resolve_specifier(&file.rel, &module, by_rel);
            for spec in imp.specifiers.iter().flatten() {
                match spec {
                    ImportDeclarationSpecifier::ImportSpecifier(s) => {
                        let name = match &s.imported {
                            ModuleExportName::IdentifierName(n) => n.name.to_string(),
                            ModuleExportName::IdentifierReference(n) => n.name.to_string(),
                            ModuleExportName::StringLiteral(n) => n.value.as_str().unwrap_or("").to_owned(),
                        };
                        file.imports.insert(s.local.name.to_string(), Import { file: target, module: module.clone(), name });
                    }
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                        file.imports
                            .insert(s.local.name.to_string(), Import { file: target, module: module.clone(), name: "default".into() });
                    }
                    // `import * as mime from "mime-types"`: the module itself, as `require` gives it.
                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                        file.imports.insert(s.local.name.to_string(), Import { file: target, module: module.clone(), name: "*".into() });
                    }
                }
            }
        }
        Statement::ExportFromDeclaration(e) => {
            let target = resolve_specifier(&file.rel, e.source.value.as_str().unwrap_or(""), by_rel);
            for spec in &e.specifiers {
                file.reexports.insert(spec.exported.name().to_string(), (target, spec.local.name().to_string()));
            }
        }
        Statement::ExportAllDeclaration(e) if e.exported.is_none() => {
            if let Some(t) = resolve_specifier(&file.rel, e.source.value.as_str().unwrap_or(""), by_rel) {
                file.star_exports.push(t);
            }
        }
        Statement::ExportNamedDeclaration(e) => {
            for spec in &e.specifiers {
                if e.export_kind.is_type() || spec.export_kind.is_type() {
                    file.type_exports.insert(spec.exported.name().to_string());
                }
                file.exports.insert(spec.exported.name().to_string(), spec.local.name().to_string());
            }
        }
        Statement::ExportDeclaration(e) => {
            index_declaration(file, &e.declaration);
            // `export interface QueueClient`: exported under its own name, as `export { QueueClient }`
            // says; a type is named by it (`public_type_name`), never called.
            let (name, is_type) = match &e.declaration {
                Declaration::TSInterfaceDeclaration(i) => (Some(&i.id.name), true),
                Declaration::TSTypeAliasDeclaration(t) => (Some(&t.id.name), true),
                Declaration::ClassDeclaration(c) => (c.id.as_ref().map(|id| &id.name), false),
                _ => (None, false),
            };
            if let Some(name) = name {
                if is_type {
                    file.type_exports.insert(name.to_string());
                }
                file.exports.insert(name.to_string(), name.to_string());
            }
        }
        // `export default function f`, `export default class C`, `export default x`: the
        // module's default export is that name.
        Statement::ExportDefaultDeclaration(e) => match &e.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
                let name = f.id.as_ref().map_or_else(|| "default".to_owned(), |id| id.name.to_string());
                if name != "default" {
                    file.exports.insert("default".into(), name.clone());
                }
                file.fns.insert(name, FnDef::Func(f));
            }
            ExportDefaultDeclarationKind::ClassDeclaration(c) => {
                if let Some(id) = &c.id {
                    file.exports.insert("default".into(), id.name.to_string());
                }
                index_class(file, c);
            }
            ExportDefaultDeclarationKind::Identifier(id) => {
                file.exports.insert("default".into(), id.name.to_string());
            }
            _ => {}
        },
        Statement::FunctionDeclaration(f) => index_function(file, f),
        Statement::VariableDeclaration(v) => {
            index_requires(file, v, by_rel);
            index_variables(file, v);
        }
        Statement::ClassDeclaration(c) => index_class(file, c),
        Statement::TSTypeAliasDeclaration(t) => {
            file.types.insert(t.id.name.to_string(), TypeDef::Alias(&t.type_annotation));
        }
        Statement::TSInterfaceDeclaration(i) => {
            file.types.insert(i.id.name.to_string(), TypeDef::Interface(i));
        }
        Statement::ExpressionStatement(e) => {
            if let Expression::AssignmentExpression(a) = &e.expression {
                index_assignment(file, a);
            }
        }
        _ => {}
    }
}

/// `require('./m')` or `require('m')`: the specifier.
fn require_of<'x>(e: &'x Expression<'_>) -> Option<&'x str> {
    let Expression::CallExpression(c) = e.without_parentheses() else {
        return None;
    };
    let Expression::Identifier(id) = &c.callee else {
        return None;
    };
    let [arg] = c.arguments.as_slice() else {
        return None;
    };
    if id.name != "require" {
        return None;
    }
    match arg.as_expression()? {
        Expression::StringLiteral(s) => s.value.as_str(),
        _ => None,
    }
}

/// `CommonJS` imports (Rule 1.13): `var m = require('./m')`, `var f = require('./m').f`,
/// `const { a, b: c } = require('./m')`.
fn index_requires(file: &mut File<'_>, v: &VariableDeclaration<'_>, by_rel: &Lookup) {
    for d in &v.declarations {
        let Some(init) = &d.init else { continue };
        let (spec, name) = match init.without_parentheses() {
            Expression::StaticMemberExpression(m) => match require_of(&m.object) {
                Some(s) => (s, m.property.name.to_string()),
                None => continue,
            },
            e => match require_of(e) {
                Some(s) => (s, "*".to_owned()),
                None => continue,
            },
        };
        let module = spec.to_owned();
        let target = resolve_specifier(&file.rel, spec, by_rel);
        match &d.id {
            BindingPattern::BindingIdentifier(id) => {
                file.imports.insert(id.name.to_string(), Import { file: target, module, name });
            }
            BindingPattern::ObjectPattern(o) if name == "*" => {
                for p in &o.properties {
                    let (Some(k), BindingPattern::BindingIdentifier(local)) = (key_name(&p.key), &p.value) else {
                        continue;
                    };
                    file.imports.insert(local.name.to_string(), Import { file: target, module: module.clone(), name: k });
                }
            }
            _ => {}
        }
    }
}

fn key_name(k: &PropertyKey<'_>) -> Option<String> {
    match k {
        PropertyKey::StaticIdentifier(k) => Some(k.name.to_string()),
        PropertyKey::StringLiteral(s) => s.value.as_str().map(str::to_owned),
        _ => None,
    }
}

/// The dotted name an assignment target spells: `res.send`, `exports.f`,
/// `module.exports`.
fn target_name(t: &AssignmentTarget<'_>) -> Option<String> {
    fn dotted(e: &Expression<'_>) -> Option<String> {
        match e {
            Expression::Identifier(id) => Some(id.name.to_string()),
            Expression::StaticMemberExpression(m) => Some(format!("{}.{}", dotted(&m.object)?, m.property.name)),
            _ => None,
        }
    }
    match t {
        AssignmentTarget::AssignmentTargetIdentifier(id) => Some(id.name.to_string()),
        AssignmentTarget::StaticMemberExpression(m) => Some(format!("{}.{}", dotted(&m.object)?, m.property.name)),
        _ => None,
    }
}

/// Module-level assignments (Rule 1.13): `res.send = function send() {}` makes a box
/// `res.send` (a chain `res.set = res.header = …` one box, under the first name);
/// `exports.f = …`, `module.exports.f = …` and `module.exports = …` are exports.
fn index_assignment<'a>(file: &mut File<'a>, a: &'a AssignmentExpression<'a>) {
    let mut names = Vec::new();
    let mut cur = a;
    let value = loop {
        if let Some(n) = target_name(&cur.left) {
            names.push(n);
        }
        match &cur.right {
            Expression::AssignmentExpression(next) => cur = next,
            v => break v,
        }
    };
    let def = match value.without_parentheses() {
        Expression::ArrowFunctionExpression(f) => Some(FnDef::Arrow(f)),
        Expression::FunctionExpression(f) if f.body.is_some() => Some(FnDef::Func(f)),
        _ => None,
    };
    let local = match value.without_parentheses() {
        Expression::Identifier(id) => Some(id.name.to_string()),
        _ => None,
    };
    // `exports.f`, `module.exports.f`: the export `f`; `module.exports`, `exports`: the
    // whole module.
    let export_of = |n: &str| -> Option<String> {
        let rest = n.strip_prefix("module.exports").or_else(|| n.strip_prefix("exports"))?;
        match rest.strip_prefix('.') {
            Some(r) => Some(r.to_owned()),
            None if rest.is_empty() => Some("*".to_owned()),
            None => None,
        }
    };
    let mut boxes = Vec::new();
    for n in &names {
        match export_of(n) {
            Some(e) => match (&def, &local) {
                (Some(_), _) => boxes.push(if e == "*" { "default".to_owned() } else { e }),
                (None, Some(l)) => {
                    file.exports.insert(e, l.clone());
                }
                _ => {}
            },
            None => boxes.push(n.clone()),
        }
    }
    let (Some(def), Some(first)) = (def, boxes.first().cloned()) else {
        return;
    };
    file.fns.insert(first.clone(), def);
    for other in boxes.iter().skip(1) {
        file.aliases.insert(other.clone(), first.clone());
    }
    if names.iter().any(|n| export_of(n).as_deref() == Some("*")) {
        file.exports.insert("*".to_owned(), first);
    }
}

/// For a type lookup through `follow_by`: a file that declares a type or class of the name, or
/// imports it from a workspace file, which `type_at` then follows (a barrel behind `export *`).
fn reaches_type(f: &File<'_>, n: &str) -> bool {
    f.types.contains_key(n) || f.classes.contains_key(n) || f.imports.get(n).is_some_and(|i| i.file.is_some())
}

fn index_declaration<'a>(file: &mut File<'a>, decl: &'a Declaration<'a>) {
    match decl {
        Declaration::TSTypeAliasDeclaration(t) => {
            file.types.insert(t.id.name.to_string(), TypeDef::Alias(&t.type_annotation));
        }
        Declaration::TSInterfaceDeclaration(i) => {
            file.types.insert(i.id.name.to_string(), TypeDef::Interface(i));
        }
        Declaration::FunctionDeclaration(f) => index_function(file, f),
        Declaration::VariableDeclaration(v) => index_variables(file, v),
        Declaration::ClassDeclaration(c) => index_class(file, c),
        _ => {}
    }
}

fn index_function<'a>(file: &mut File<'a>, f: &'a Function<'a>) {
    if let (Some(id), Some(_)) = (&f.id, &f.body) {
        file.fns.insert(id.name.to_string(), FnDef::Func(f));
    }
}

#[expect(clippy::many_single_char_names, reason = "one-letter names for AST nodes, as in the rest of the walk")]
fn index_variables<'a>(file: &mut File<'a>, v: &'a VariableDeclaration<'a>) {
    for d in &v.declarations {
        let (BindingPattern::BindingIdentifier(id), Some(init)) = (&d.id, &d.init) else {
            continue;
        };
        // `Object.create(http.ServerResponse.prototype)`: an object with that class's
        // methods (Rule 1.13).
        if let Some(proto) = prototype_of(file, init) {
            file.prototypes.insert(id.name.to_string(), proto);
        }
        // `memo(function X() {})`, `forwardRef(...)`: the box is the inner function (Rule 7.1).
        let init = unwrap_wrapper(init);
        match init {
            Expression::ArrowFunctionExpression(a) => {
                file.fns.insert(id.name.to_string(), FnDef::Arrow(a));
            }
            Expression::FunctionExpression(f) if f.body.is_some() => {
                file.fns.insert(id.name.to_string(), FnDef::Func(f));
            }
            // `const backend = { openProject: () => … }`: each function property is a box,
            // `backend.openProject`, as a class's are (Rule 1.10).
            Expression::ObjectExpression(o) => {
                for p in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = p else {
                        continue;
                    };
                    let PropertyKey::StaticIdentifier(k) = &p.key else {
                        continue;
                    };
                    let name = format!("{}.{}", id.name, k.name);
                    match &p.value {
                        Expression::ArrowFunctionExpression(a) => {
                            file.fns.insert(name, FnDef::Arrow(a));
                        }
                        Expression::FunctionExpression(f) if f.body.is_some() => {
                            file.fns.insert(name, FnDef::Func(f));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn index_class<'a>(file: &mut File<'a>, c: &'a Class<'a>) {
    let Some(id) = &c.id else { return };
    let class = id.name.to_string();
    let mut info = ClassInfo {
        superclass: match c.heritage.as_ref().map(|h| &h.expression) {
            Some(Expression::Identifier(s)) => Some(s.name.to_string()),
            _ => None,
        },
        implements: c
            .implements
            .iter()
            .filter_map(|i| match &i.expression {
                TSTypeName::IdentifierReference(id) => Some(id.name.to_string()),
                _ => None,
            })
            .collect(),
        ..ClassInfo::default()
    };
    for el in &c.body.body {
        // Methods, getters, setters and the constructor. A private method is `Class.#name`,
        // a setter `Class.name=` (Rule 1.11).
        if let ClassElement::MethodDefinition(m) = el
            && let Some(k) = member_key(&m.key)
            && m.value.body.is_some()
        {
            let name = match m.kind {
                MethodDefinitionKind::Set => format!("{class}.{k}="),
                _ => format!("{class}.{k}"),
            };
            if m.kind == MethodDefinitionKind::Get {
                file.getters.insert(name.clone());
            }
            if m.kind == MethodDefinitionKind::Constructor {
                for p in &m.value.params.items {
                    if (p.accessibility.is_some() || p.readonly)
                        && let BindingPattern::BindingIdentifier(id) = &p.pattern
                    {
                        let k = id.name.to_string();
                        info.fields.entry(k.clone()).or_default();
                        if let Some(t) = type_name(p.type_annotation.as_deref()) {
                            info.field_types.insert(k, t);
                        }
                    }
                }
            }
            file.fns.insert(name, FnDef::Func(&m.value));
        }
        // `onExportImage = async (...) => {}`: a class property holding a function is a method.
        // Any other property is a field, with its initializer as a value it may hold.
        if let ClassElement::PropertyDefinition(p) = el
            && let Some(k) = member_key(&p.key)
        {
            let def = match &p.value {
                Some(Expression::ArrowFunctionExpression(a)) => Some(FnDef::Arrow(a)),
                Some(Expression::FunctionExpression(f)) if f.body.is_some() => Some(FnDef::Func(f)),
                _ => None,
            };
            if let Some(t) = type_name(p.type_annotation.as_deref()) {
                info.field_types.insert(k.clone(), t);
            }
            if let Some(def) = def {
                file.fns.insert(format!("{class}.{k}"), def);
            } else {
                let values = info.fields.entry(k).or_default();
                if let Some(v) = &p.value {
                    field_values(v, values);
                }
            }
        }
    }
    let mut finder = FieldWrites { info: &mut info };
    finder.visit_class_body(&c.body);
    file.classes.insert(class, info);
}

/// The module and class of `X` in `Object.create(X.prototype)`, when X is imported.
fn prototype_of(file: &File<'_>, e: &Expression<'_>) -> Option<(String, String)> {
    let Expression::CallExpression(c) = e.without_parentheses() else {
        return None;
    };
    let Expression::StaticMemberExpression(callee) = &c.callee else {
        return None;
    };
    if callee.property.name != "create" || !matches!(&callee.object, Expression::Identifier(o) if o.name == "Object") {
        return None;
    }
    let Expression::StaticMemberExpression(proto) = c.arguments.first()?.as_expression()? else {
        return None;
    };
    if proto.property.name != "prototype" {
        return None;
    }
    match &proto.object {
        // `http.ServerResponse.prototype`, http from require('node:http').
        Expression::StaticMemberExpression(m) => match &m.object {
            Expression::Identifier(id) => {
                let imp = file.imports.get(id.name.as_str())?;
                Some((imp.module.clone(), m.property.name.to_string()))
            }
            _ => None,
        },
        // `ServerResponse.prototype`, imported by name.
        Expression::Identifier(id) => {
            let imp = file.imports.get(id.name.as_str())?;
            Some((imp.module.clone(), imp.name.clone()))
        }
        _ => None,
    }
}

/// The name of a written type reference: `PrismaClient` in `p: PrismaClient`, or in
/// `PrismaClient | undefined`.
pub(crate) fn type_name(a: Option<&TSTypeAnnotation<'_>>) -> Option<String> {
    type_ref_name(&a.as_ref()?.type_annotation)
}

/// The one type a written type names, as `type_name` reads an annotation.
fn type_ref_name(t: &TSType<'_>) -> Option<String> {
    match t {
        TSType::TSTypeReference(r) => match &r.type_name {
            TSTypeName::IdentifierReference(id) => Some(id.name.to_string()),
            _ => None,
        },
        TSType::TSUnionType(u) => {
            let named: Vec<String> = u.types.iter().filter_map(type_ref_name).collect();
            match named.as_slice() {
                [only] => Some(only.clone()),
                _ => None,
            }
        }
        TSType::TSParenthesizedType(p) => type_ref_name(&p.type_annotation),
        _ => None,
    }
}

/// A class member's name: `name`, or `#name` for a private one.
fn member_key(k: &PropertyKey<'_>) -> Option<String> {
    match k {
        PropertyKey::StaticIdentifier(k) => Some(k.name.to_string()),
        PropertyKey::PrivateIdentifier(k) => Some(format!("#{}", k.name)),
        _ => None,
    }
}

/// The values an expression assigned to a field may be: both sides of `??`, `||` and `? :`.
fn field_values(e: &Expression<'_>, out: &mut Vec<FieldValue>) {
    let v = match e.without_parentheses() {
        Expression::Identifier(id) => FieldValue::Name(id.name.to_string()),
        Expression::NewExpression(n) => match &n.callee {
            Expression::Identifier(id) => FieldValue::New(id.name.to_string()),
            _ => FieldValue::Unknown,
        },
        Expression::LogicalExpression(l) => {
            field_values(&l.left, out);
            field_values(&l.right, out);
            return;
        }
        Expression::ConditionalExpression(c) => {
            field_values(&c.consequent, out);
            field_values(&c.alternate, out);
            return;
        }
        _ => FieldValue::Unknown,
    };
    if !out.contains(&v) {
        out.push(v);
    }
}

/// `this.field = …` and `Object.assign(this, …)` anywhere in a class body.
struct FieldWrites<'i> {
    info: &'i mut ClassInfo,
}

impl<'a> Visit<'a> for FieldWrites<'_> {
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        let key = match &it.left {
            AssignmentTarget::StaticMemberExpression(m) if matches!(m.object, Expression::ThisExpression(_)) => {
                Some(m.property.name.to_string())
            }
            AssignmentTarget::PrivateFieldExpression(m) if matches!(m.object, Expression::ThisExpression(_)) => {
                Some(format!("#{}", m.field.name))
            }
            _ => None,
        };
        if let Some(k) = key {
            let values = self.info.fields.entry(k).or_default();
            if it.operator == AssignmentOperator::Assign {
                field_values(&it.right, values);
            } else if !values.contains(&FieldValue::Unknown) {
                values.push(FieldValue::Unknown);
            }
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(m) = &it.callee
            && m.property.name == "assign"
            && matches!(&m.object, Expression::Identifier(o) if o.name == "Object")
            && matches!(it.arguments.first().and_then(|a| a.as_expression()), Some(Expression::ThisExpression(_)))
        {
            self.info.assigns_any = true;
        }
        walk::walk_call_expression(self, it);
    }

    // A nested class's `this` is its own.
    fn visit_class(&mut self, _: &Class<'a>) {}
}

/// Resolves an import specifier to a workspace file: a relative path, or a workspace
/// package by its `package.json` name and a path inside it (Rule 1.14). Other packages
/// resolve to `None`.
fn resolve_specifier(from: &str, spec: &str, by_rel: &Lookup) -> Option<usize> {
    let base = if spec.starts_with('.') {
        let mut parts: Vec<&str> = from.split('/').collect();
        parts.pop();
        for seg in spec.split('/') {
            match seg {
                "." | "" => {}
                ".." => {
                    parts.pop()?;
                }
                s => parts.push(s),
            }
        }
        parts.join("/")
    } else {
        // The longest package name that is the specifier or a folder above it.
        let (name, dir) =
            by_rel.packages.iter().filter(|(n, _)| spec == n || spec.starts_with(&format!("{n}/"))).max_by_key(|(n, _)| n.len())?;
        let rest = spec.strip_prefix(name.as_str()).unwrap_or(spec).trim_start_matches('/');
        let join = |p: &str| if dir.is_empty() { p.to_owned() } else { format!("{dir}/{p}") };
        // The package itself: the entries its manifest names. A path inside it: that path,
        // or the same path under `src/` when it names build output.
        let bases: Vec<String> = if rest.is_empty() {
            by_rel.entries.get(name.as_str()).map_or_else(|| vec![join("index")], |es| es.iter().map(|e| join(e)).collect())
        } else {
            // A subpath the manifest exports (`@outreach/queue/bullmq`) first.
            let mut v: Vec<String> = by_rel.entries.get(spec).into_iter().flatten().map(|e| join(e)).collect();
            v.push(join(rest));
            for build in ["dist/", "build/", "lib/", "out/"] {
                if let Some(r) = rest.strip_prefix(build) {
                    v.push(join(&format!("src/{r}")));
                }
            }
            v.push(join(&format!("src/{rest}")));
            v
        };
        return bases.iter().find_map(|b| candidates(b, by_rel));
    };
    candidates(&base, by_rel)
}

fn candidates(base: &str, by_rel: &Lookup) -> Option<usize> {
    let base = base.to_owned();

    let stem = base.strip_suffix(".js").unwrap_or(&base);
    for cand in [
        base.clone(),
        format!("{stem}.ts"),
        format!("{stem}.tsx"),
        format!("{base}.js"),
        format!("{base}.jsx"),
        format!("{base}.mjs"),
        format!("{base}.cjs"),
        format!("{base}/index.ts"),
        format!("{base}/index.tsx"),
        format!("{base}/index.js"),
    ] {
        if let Some(i) = by_rel.get(cand.as_str()) {
            return Some(*i);
        }
    }
    None
}

fn module_stores(program: &Program<'_>, catalog: &Catalog) -> HashSet<String> {
    let mut lets = HashSet::new();
    let mut objects = HashSet::new();
    for stmt in &program.body {
        let decl = match stmt {
            Statement::VariableDeclaration(v) => v,
            Statement::ExportDeclaration(e) => match &e.declaration {
                Declaration::VariableDeclaration(v) => v,
                _ => continue,
            },
            _ => continue,
        };
        for d in &decl.declarations {
            let BindingPattern::BindingIdentifier(id) = &d.id else {
                continue;
            };
            let name = id.name.to_string();
            // `var mime = require('mime-types')` is an import, not a store.
            let required = d.init.as_ref().is_some_and(|i| {
                require_of(i).is_some()
                    || matches!(i.without_parentheses(), Expression::StaticMemberExpression(m) if require_of(&m.object).is_some())
            });
            if required {
                continue;
            }
            if decl.kind != VariableDeclarationKind::Const {
                lets.insert(name);
            } else if matches!(
                d.init,
                Some(Expression::ObjectExpression(_) | Expression::ArrayExpression(_) | Expression::NewExpression(_))
            ) {
                objects.insert(name);
            }
        }
    }
    let mut finder = Mutated { candidates: &objects, found: HashSet::new(), catalog };
    finder.visit_program(program);
    lets.extend(finder.found);
    lets
}

/// Finds module objects written through a member: `obj.x = v` or `obj.list.push(v)`.
struct Mutated<'c> {
    candidates: &'c HashSet<String>,
    catalog: &'c Catalog,
    found: HashSet<String>,
}

fn member_root(e: &Expression<'_>) -> Option<String> {
    match e {
        Expression::Identifier(id) => Some(id.name.to_string()),
        Expression::StaticMemberExpression(m) => member_root(&m.object),
        Expression::ComputedMemberExpression(m) => member_root(&m.object),
        _ => None,
    }
}

impl<'a> Visit<'a> for Mutated<'_> {
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        let root = match &it.left {
            AssignmentTarget::StaticMemberExpression(m) => member_root(&m.object),
            AssignmentTarget::ComputedMemberExpression(m) => member_root(&m.object),
            _ => None,
        };
        if let Some(r) = root.filter(|r| self.candidates.contains(r)) {
            self.found.insert(r);
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(m) = &it.callee
            && self.catalog.mutates(m.property.name.as_str())
            && let Some(r) = member_root(&m.object).filter(|r| self.candidates.contains(r))
        {
            self.found.insert(r);
        }
        walk::walk_call_expression(self, it);
    }
}

/// React wrappers whose first argument is the component itself (Rule 7.1).
pub(crate) const WRAPPERS: [&str; 2] = ["memo", "forwardRef"];

/// The React function `callee` names: one imported from `react` and called by its name
/// (`useEffect`), or a member of React (`React.useEffect`), unless a local `hidden` names hides the name there.
/// The walk reads hooks by it (Rule 7.2), and finding use cases does too (Rule 6.15).
pub(crate) fn react_hook(imports: &HashMap<String, Import>, hidden: &dyn Fn(&str) -> bool, callee: &Expression<'_>) -> Option<String> {
    let react = |name: &str| imports.get(name).filter(|i| i.module == "react");
    match callee {
        Expression::Identifier(id) if !hidden(id.name.as_str()) => react(id.name.as_str()).map(|i| i.name.clone()),
        Expression::StaticMemberExpression(m) => match &m.object {
            Expression::Identifier(o) if !hidden(o.name.as_str()) && react(o.name.as_str()).is_some() => Some(m.property.name.to_string()),
            _ => None,
        },
        _ => None,
    }
}

fn unwrap_wrapper<'a>(e: &'a Expression<'a>) -> &'a Expression<'a> {
    let Expression::CallExpression(c) = e else {
        return e;
    };
    let name = match &c.callee {
        Expression::Identifier(id) => id.name.as_str(),
        Expression::StaticMemberExpression(m) => m.property.name.as_str(),
        _ => return e,
    };
    if !WRAPPERS.contains(&name) {
        return e;
    }
    match c.arguments.first().and_then(|a| a.as_expression()) {
        Some(inner @ (Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_))) => inner,
        Some(inner @ Expression::CallExpression(_)) => unwrap_wrapper(inner),
        _ => e,
    }
}

/// A method a workspace interface declares, and where the type it returns is declared when
/// it is written.
struct Seam {
    returns: Option<(usize, String)>,
}
