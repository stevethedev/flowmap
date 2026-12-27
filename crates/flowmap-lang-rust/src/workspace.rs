//! A folder of Rust code as data: its crates (every `Cargo.toml` with a `[package]`), each crate's roots, and
//! the module tree from each root (`mod x;` to `x.rs` or `x/mod.rs`, or a `#[path]`). Manifests are read as
//! TOML text and nothing in them runs: no build script, no proc macro, no `cargo`. A module is looked up only
//! among the files already read, so a `#[path]` can never reach outside the folder.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use flowmap_model::diagnostics::{Broken, Unresolved};
use flowmap_model::lang::Files;
use toml::{Table, Value};

use crate::facts::{self, Facts, ModFact};

/// What a root builds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RootKind {
    Lib,
    /// A binary, by its name.
    Bin(String),
}

/// A crate root: the file its module tree starts from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Root {
    pub(crate) file: String,
    pub(crate) kind: RootKind,
}

/// A package: its name, the name code uses for its library (`-` read as `_`), its folder, roots and
/// dependencies (the name code uses for each, to its package name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Crate {
    pub(crate) name: String,
    pub(crate) lib: String,
    pub(crate) dir: String,
    pub(crate) roots: Vec<Root>,
    pub(crate) deps: BTreeMap<String, String>,
}

/// A file in a crate's module tree: its crate, its root, and its module path from that root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Module {
    pub(crate) krate: usize,
    pub(crate) root: usize,
    pub(crate) path: Vec<String>,
    pub(crate) file: String,
    /// Declared under `#[cfg(test)]`, here or in a module above.
    pub(crate) test: bool,
}

/// Everything read from a folder of Rust code.
#[derive(Debug, Default)]
pub(crate) struct Workspace {
    pub(crate) crates: Vec<Crate>,
    pub(crate) modules: Vec<Module>,
    /// Each `.rs` file that parses, by path.
    pub(crate) facts: BTreeMap<String, Facts>,
    pub(crate) broken: Vec<Broken>,
    /// `mod x;` declarations whose file is not among those read (at most `MAX_UNRESOLVED`), and manifests
    /// that do not read.
    pub(crate) unresolved: Vec<Unresolved>,
    /// `mod x;` declarations found, and how many named a file that was read.
    pub(crate) mod_decls: u32,
    pub(crate) mod_resolved: u32,
}

/// The diagnostics list at most this many unresolved modules.
const MAX_UNRESOLVED: usize = 50;

/// A crate root's module tree holds one file at most this many times (two `#[path]` modules may share a file);
/// past it the tree is cut, so a chain of such files cannot grow it exponentially.
const MAX_INSTANCES: usize = 4;

impl Workspace {
    /// Reads `files`: every `.rs` file's facts, every manifest's crate, and each crate's module tree.
    pub(crate) fn read(files: &Files) -> Self {
        let mut ws = Self::default();
        let texts: BTreeMap<&str, &str> = files.as_slice().iter().map(|(rel, text)| (rel.as_str(), text.as_str())).collect();
        for (rel, text) in &texts {
            if Path::new(rel).extension().is_some_and(|x| x == "rs") {
                match facts::read(text) {
                    Ok(f) => {
                        ws.facts.insert((*rel).to_owned(), f);
                    }
                    Err(e) => ws.broken.push(Broken { file: (*rel).to_owned(), line: e.line, message: e.message }),
                }
            }
        }
        let workspaces = workspace_deps(&texts);
        for (rel, text) in &texts {
            if file_name(rel) == "Cargo.toml" {
                match manifest(rel, text, &texts, &workspaces) {
                    Ok(Some(c)) => ws.crates.push(c),
                    Ok(None) => {}
                    Err(why) => ws.unresolve(rel, &why),
                }
            }
        }
        ws.walk_modules(&texts);
        ws
    }

    fn unresolve(&mut self, file: &str, specifier: &str) {
        if self.unresolved.len() < MAX_UNRESOLVED {
            self.unresolved.push(Unresolved { file: file.to_owned(), specifier: specifier.to_owned() });
        }
    }

    /// From each crate root, every module its `mod` declarations reach, breadth first: each module path once,
    /// so two modules in one file (by `#[path]`) are both kept. A module whose file is already among its
    /// ancestors' is a cycle and ends there, and a file a root's tree already holds `MAX_INSTANCES` times is cut
    /// there (said in the diagnostics). Each file's declarations count once in the diagnostics, however
    /// many modules it is.
    fn walk_modules(&mut self, texts: &BTreeMap<&str, &str>) {
        let mut counted = BTreeSet::new();
        // How many times each crate root's tree holds each file.
        let mut held: BTreeMap<(usize, usize, String), usize> = BTreeMap::new();
        // The declarations whose module was cut, each said once.
        let mut cut: BTreeSet<(String, String, String)> = BTreeSet::new();
        // Each module with the files of the modules above it.
        let mut queue: VecDeque<(Module, Vec<String>)> = VecDeque::new();
        for (k, c) in self.crates.iter().enumerate() {
            for (r, root) in c.roots.iter().enumerate() {
                held.insert((k, r, root.file.clone()), 1);
                queue.push_back((Module { krate: k, root: r, path: Vec::new(), file: root.file.clone(), test: false }, Vec::new()));
            }
        }
        while let Some((m, above)) = queue.pop_front() {
            let decls: Vec<ModFact> = self.facts.get(&m.file).map(|f| f.mods.clone()).unwrap_or_default();
            let is_root = m.path.is_empty();
            let first = counted.insert(m.file.clone());
            for d in decls.iter().filter(|d| !d.inline) {
                let found = candidates(&m.file, is_root, d).into_iter().find(|c| texts.contains_key(c.as_str()));
                if first {
                    self.mod_decls += 1;
                    self.mod_resolved += u32::from(found.is_some());
                }
                let Some(file) = found else {
                    if first {
                        self.unresolve(&m.file, &format!("mod {}", d.name));
                    }
                    continue;
                };
                if file == m.file || above.contains(&file) {
                    continue;
                }
                let times = held.entry((m.krate, m.root, file.clone())).or_default();
                if *times >= MAX_INSTANCES {
                    if cut.insert((m.file.clone(), d.name.clone(), file.clone())) {
                        self.unresolve(
                            &m.file,
                            &format!("mod {}: module tree cut, {file} reached more than {MAX_INSTANCES} times", d.name),
                        );
                    }
                    continue;
                }
                *times += 1;
                let mut path = m.path.clone();
                path.extend(d.scope.iter().cloned());
                path.push(d.name.clone());
                let below: Vec<String> = above.iter().cloned().chain([m.file.clone()]).collect();
                queue.push_back((Module { krate: m.krate, root: m.root, path, file, test: m.test || d.test }, below));
            }
            self.modules.push(m);
        }
    }
}

fn file_name(rel: &str) -> &str {
    rel.rsplit_once('/').map_or(rel, |(_, name)| name)
}

/// The folder of `rel`, empty at the top.
fn dir_of(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn join(dir: &str, rel: &str) -> String {
    if dir.is_empty() { rel.to_owned() } else { format!("{dir}/{rel}") }
}

/// `a/./b/../c` as `a/c`; `None` when `..` climbs above the folder.
fn normalize(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    Some(parts.join("/"))
}

/// Where `mod name;` declared in `file` may live. A crate root or a `mod.rs` holds its children beside it;
/// `a.rs` holds them in `a/`. Inline modules around the declaration add their folders (their own `#[path]`,
/// else their names), and `#[path]` is relative to
/// that folder when inline modules surround it, else to the file's own folder.
fn candidates(file: &str, is_root: bool, decl: &ModFact) -> Vec<String> {
    let here = dir_of(file);
    let owns_dir = is_root || file_name(file) == "mod.rs";
    let base = if owns_dir { here.to_owned() } else { join(here, file_name(file).trim_end_matches(".rs")) };
    let inner = decl.dirs.iter().fold(base, |dir, m| join(&dir, m));
    match &decl.path_attr {
        Some(p) => {
            let from = if decl.scope.is_empty() { here.to_owned() } else { inner };
            normalize(&join(&from, p)).into_iter().collect()
        }
        None => [format!("{}.rs", decl.name), format!("{}/mod.rs", decl.name)].iter().filter_map(|c| normalize(&join(&inner, c))).collect(),
    }
}

fn str_at<'t>(table: &'t Table, key: &str) -> Option<&'t str> {
    table.get(key).and_then(Value::as_str)
}

/// One entry of a dependency table.
struct Dep {
    /// The name code uses for it: its key, `-` read as `_`.
    name: String,
    package: String,
    /// `workspace = true`: its package is the workspace's entry's.
    inherited: bool,
}

fn deps_of(section: &Table) -> impl Iterator<Item = Dep> + '_ {
    section.iter().map(|(key, value)| {
        let table = value.as_table();
        Dep {
            name: key.replace('-', "_"),
            package: table.and_then(|t| str_at(t, "package")).unwrap_or(key).to_owned(),
            inherited: table.and_then(|t| t.get("workspace")).and_then(Value::as_bool) == Some(true),
        }
    })
}

/// Each workspace manifest's `[workspace.dependencies]`, by the workspace's folder. A manifest that does not
/// read is reported when it is read as a crate.
fn workspace_deps(texts: &BTreeMap<&str, &str>) -> BTreeMap<String, BTreeMap<String, String>> {
    texts
        .iter()
        .filter(|(rel, _)| file_name(rel) == "Cargo.toml")
        .filter_map(|(rel, text)| {
            let table: Table = text.parse().ok()?;
            let deps = table.get("workspace")?.as_table()?.get("dependencies").and_then(Value::as_table);
            Some((dir_of(rel).to_owned(), deps.map(|d| deps_of(d).map(|d| (d.name, d.package)).collect()).unwrap_or_default()))
        })
        .collect()
}

/// The crate a manifest describes, or `None` for a workspace-only manifest. A dependency with
/// `workspace = true` takes its package from the nearest workspace around the crate.
fn manifest(
    rel: &str,
    text: &str,
    texts: &BTreeMap<&str, &str>,
    workspaces: &BTreeMap<String, BTreeMap<String, String>>,
) -> Result<Option<Crate>, String> {
    let table: Table = text.parse().map_err(|e: toml::de::Error| format!("Cargo.toml: {}", e.message()))?;
    let Some(package) = table.get("package").and_then(Value::as_table) else { return Ok(None) };
    let name = str_at(package, "name").ok_or("Cargo.toml: [package] has no name")?.to_owned();
    let dir = dir_of(rel).to_owned();
    let at = |p: &str| normalize(&join(&dir, p)).filter(|f| texts.contains_key(f.as_str()));
    let lib_table = table.get("lib").and_then(Value::as_table);
    let lib = lib_table.and_then(|l| str_at(l, "name")).map_or_else(|| name.replace('-', "_"), str::to_owned);
    let mut roots = Vec::new();
    let autolib = package.get("autolib").and_then(Value::as_bool) != Some(false);
    if (autolib || lib_table.is_some())
        && let Some(file) = at(lib_table.and_then(|l| str_at(l, "path")).unwrap_or("src/lib.rs"))
    {
        roots.push(Root { file, kind: RootKind::Lib });
    }
    // Targets the manifest names are kept as written, even when they share a file; every name it declares is
    // taken, found or not.
    let mut explicit: Vec<(String, String)> = Vec::new();
    let mut named: BTreeSet<String> = BTreeSet::new();
    for bin in table.get("bin").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_table) {
        let Some(bin_name) = str_at(bin, "name") else { continue };
        named.insert(bin_name.to_owned());
        // A written path is the only place looked; without one, Cargo's default places.
        let file = str_at(bin, "path").map_or_else(
            || {
                (bin_name == name)
                    .then(|| at("src/main.rs"))
                    .flatten()
                    .or_else(|| at(&format!("src/bin/{bin_name}.rs")))
                    .or_else(|| at(&format!("src/bin/{bin_name}/main.rs")))
            },
            at,
        );
        explicit.extend(file.map(|f| (bin_name.to_owned(), f)));
    }
    // Inferred ones give way to a named binary with their name or file; one may share the library's file.
    let mut inferred: Vec<(String, String)> = Vec::new();
    if package.get("autobins").and_then(Value::as_bool) != Some(false) {
        inferred.extend(at("src/main.rs").map(|f| (name.clone(), f)));
        let bin_dir = join(&dir, "src/bin/");
        for (file, rest) in texts.keys().filter_map(|f| f.strip_prefix(bin_dir.as_str()).map(|rest| (*f, rest))) {
            let bin_name = match rest.split_once('/') {
                Some((folder, "main.rs")) => folder,
                Some(_) => continue,
                None => match rest.strip_suffix(".rs") {
                    Some(n) => n,
                    None => continue,
                },
            };
            inferred.push((bin_name.to_owned(), file.to_owned()));
        }
    }
    let mut taken: BTreeSet<String> = explicit.iter().map(|(_, f)| f.clone()).collect();
    let inferred: Vec<(String, String)> = inferred.into_iter().filter(|(n, f)| !named.contains(n) && taken.insert(f.clone())).collect();
    roots.extend(explicit.into_iter().chain(inferred).map(|(bin_name, file)| Root { file, kind: RootKind::Bin(bin_name) }));
    let mut deps = BTreeMap::new();
    // Dependencies for every platform, then each `[target.'cfg(…)'.dependencies]`.
    let targets = table.get("target").and_then(Value::as_table).into_iter().flat_map(|t| t.values().filter_map(Value::as_table));
    let sections = std::iter::once(&table).chain(targets).flat_map(|t| {
        ["dependencies", "dev-dependencies", "build-dependencies"].into_iter().filter_map(|s| t.get(s).and_then(Value::as_table))
    });
    let workspace = workspaces
        .iter()
        .filter(|(w, _)| w.is_empty() || *w == &dir || dir.starts_with(&format!("{w}/")))
        .max_by_key(|(w, _)| w.len())
        .map(|(_, d)| d);
    for section in sections {
        for d in deps_of(section) {
            let package = if d.inherited { workspace.and_then(|w| w.get(&d.name)).cloned().unwrap_or(d.package) } else { d.package };
            deps.insert(d.name, package);
        }
    }
    Ok(Some(Crate { name, lib, dir, roots, deps }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(files: &[(&str, &str)]) -> Workspace {
        Workspace::read(&Files::new(files.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()))
    }

    #[test]
    fn crates_roots_and_dependencies_come_from_manifests() {
        let w = ws(&[
            ("Cargo.toml", "[workspace]\nmembers = [\"app\"]\n"),
            (
                "app/Cargo.toml",
                "[package]\nname = \"my-app\"\n[dependencies]\nserde-json = \"1\"\nstore = { package = \"my-store\", path = \"../store\" }\n",
            ),
            ("app/src/lib.rs", ""),
            ("app/src/main.rs", "fn main() {}"),
            ("app/src/bin/tool.rs", "fn main() {}"),
            ("app/src/bin/big/main.rs", "fn main() {}"),
            ("app/src/bin/big/part.rs", ""),
        ]);
        let [c] = w.crates.as_slice() else { panic!("one crate: {:?}", w.crates) };
        assert_eq!((c.name.as_str(), c.lib.as_str(), c.dir.as_str()), ("my-app", "my_app", "app"));
        let roots: Vec<(&str, &RootKind)> = c.roots.iter().map(|r| (r.file.as_str(), &r.kind)).collect();
        assert_eq!(
            roots,
            [
                ("app/src/lib.rs", &RootKind::Lib),
                ("app/src/main.rs", &RootKind::Bin("my-app".into())),
                ("app/src/bin/big/main.rs", &RootKind::Bin("big".into())),
                ("app/src/bin/tool.rs", &RootKind::Bin("tool".into())),
            ]
        );
        assert_eq!(c.deps.get("serde_json").map(String::as_str), Some("serde-json"));
        assert_eq!(c.deps.get("store").map(String::as_str), Some("my-store"));
    }

    #[test]
    fn modules_resolve_beside_roots_in_folders_and_by_path() {
        let w = ws(&[
            ("Cargo.toml", "[package]\nname = \"k\"\n"),
            (
                "src/lib.rs",
                "mod a;\nmod b;\n#[path = \"elsewhere/c.rs\"]\nmod c;\nmod inner { mod d; }\n#[cfg(test)]\nmod tests;\nmod missing;\n",
            ),
            ("src/a.rs", "mod child;"),
            ("src/a/child.rs", ""),
            ("src/b/mod.rs", "mod sub;"),
            ("src/b/sub.rs", ""),
            ("src/elsewhere/c.rs", ""),
            ("src/inner/d.rs", ""),
            ("src/tests.rs", ""),
        ]);
        let mods: Vec<(String, &str, bool)> = w.modules.iter().map(|m| (m.path.join("::"), m.file.as_str(), m.test)).collect();
        assert_eq!(
            mods,
            [
                (String::new(), "src/lib.rs", false),
                ("a".to_owned(), "src/a.rs", false),
                ("b".to_owned(), "src/b/mod.rs", false),
                ("c".to_owned(), "src/elsewhere/c.rs", false),
                ("inner::d".to_owned(), "src/inner/d.rs", false),
                ("tests".to_owned(), "src/tests.rs", true),
                ("a::child".to_owned(), "src/a/child.rs", false),
                ("b::sub".to_owned(), "src/b/sub.rs", false),
            ]
        );
        assert_eq!((w.mod_decls, w.mod_resolved), (8, 7));
        assert_eq!(w.unresolved, [Unresolved { file: "src/lib.rs".into(), specifier: "mod missing".into() }]);
    }

    #[test]
    fn a_path_cannot_climb_out_of_the_folder_and_a_cycle_ends() {
        let w = ws(&[
            ("Cargo.toml", "[package]\nname = \"k\"\n"),
            ("src/lib.rs", "#[path = \"../../../etc/passwd\"]\nmod up;\n#[path = \"lib.rs\"]\nmod again;\n"),
        ]);
        assert_eq!(w.modules.len(), 1);
        assert_eq!(w.unresolved.len(), 1);
    }

    #[test]
    fn broken_files_and_manifests_are_reported() {
        let w = ws(&[("Cargo.toml", "[package\n"), ("src/lib.rs", "fn (")]);
        assert_eq!(w.broken.len(), 1);
        assert_eq!(w.broken[0].file, "src/lib.rs");
        assert!(w.unresolved[0].specifier.starts_with("Cargo.toml:"));
        assert!(w.crates.is_empty());
    }

    fn roots(w: &Workspace) -> Vec<(&str, &RootKind)> {
        w.crates.iter().flat_map(|c| c.roots.iter().map(|r| (r.file.as_str(), &r.kind))).collect()
    }

    #[test]
    fn each_root_keeps_its_own_instance_of_a_shared_module() {
        let w = ws(&[
            ("Cargo.toml", "[package]\nname = \"k\"\n"),
            ("src/lib.rs", "mod shared;"),
            ("src/main.rs", "mod shared;"),
            ("src/shared.rs", ""),
        ]);
        let shared: Vec<usize> = w.modules.iter().filter(|m| m.file == "src/shared.rs").map(|m| m.root).collect();
        assert_eq!(shared, [0, 1]);
    }

    #[test]
    fn an_inline_modules_path_is_its_childrens_folder() {
        let w = ws(&[
            ("Cargo.toml", "[package]\nname = \"k\"\n"),
            ("src/lib.rs", "#[path = \"alt\"]\nmod inline { mod child; }"),
            ("src/alt/child.rs", ""),
        ]);
        assert!(w.unresolved.is_empty(), "{:?}", w.unresolved);
        assert!(w.modules.iter().any(|m| m.file == "src/alt/child.rs" && m.path == ["inline", "child"]));
    }

    #[test]
    fn autolib_false_infers_no_library() {
        let w = ws(&[("Cargo.toml", "[package]\nname = \"k\"\nautolib = false\n"), ("src/lib.rs", ""), ("src/main.rs", "fn main() {}")]);
        assert_eq!(roots(&w), [("src/main.rs", &RootKind::Bin("k".into()))]);
    }

    #[test]
    fn an_explicit_bin_path_that_is_missing_gives_no_target() {
        let w = ws(&[
            ("Cargo.toml", "[package]\nname = \"k\"\nautobins = false\n[[bin]]\nname = \"tool\"\npath = \"missing.rs\"\n"),
            ("src/bin/tool/main.rs", "fn main() {}"),
        ]);
        assert!(roots(&w).is_empty(), "{:?}", roots(&w));
    }

    #[test]
    fn explicit_targets_win_over_inferred_ones_and_may_share_a_file() {
        let w = ws(&[
            (
                "Cargo.toml",
                "[package]\nname = \"k\"\n[lib]\npath = \"src/both.rs\"\n[[bin]]\nname = \"tool\"\npath = \"src/driver.rs\"\n\
                 [[bin]]\nname = \"both\"\npath = \"src/both.rs\"\n[[bin]]\nname = \"twin\"\npath = \"src/driver.rs\"\n",
            ),
            ("src/both.rs", ""),
            ("src/driver.rs", "fn main() {}"),
            ("src/bin/tool.rs", "fn main() {}"),
        ]);
        assert_eq!(
            roots(&w),
            [
                ("src/both.rs", &RootKind::Lib),
                ("src/driver.rs", &RootKind::Bin("tool".into())),
                ("src/both.rs", &RootKind::Bin("both".into())),
                ("src/driver.rs", &RootKind::Bin("twin".into())),
            ]
        );
    }

    #[test]
    fn a_module_two_roots_share_is_counted_once_in_the_diagnostics() {
        let w = ws(&[
            ("Cargo.toml", "[package]\nname = \"k\"\n[target.'cfg(unix)'.dependencies]\nnix = \"1\"\n"),
            ("src/lib.rs", "mod shared;"),
            ("src/main.rs", "mod shared;"),
            ("src/shared.rs", "mod gone;"),
        ]);
        assert_eq!((w.mod_decls, w.mod_resolved, w.unresolved.len()), (3, 2, 1), "{:?}", w.unresolved);
        assert_eq!(w.crates[0].deps.get("nix").map(String::as_str), Some("nix"));
    }

    #[test]
    fn two_modules_one_file_are_both_kept_and_a_raw_name_resolves() {
        let w = ws(&[
            ("Cargo.toml", "[package]\nname = \"k\"\n"),
            ("src/lib.rs", "#[path = \"shared.rs\"]\nmod a;\n#[path = \"shared.rs\"]\nmod b;\nmod r#type;\n"),
            ("src/shared.rs", "mod child;"),
            ("src/shared/child.rs", ""),
            ("src/type.rs", ""),
        ]);
        let paths: Vec<String> = w.modules.iter().map(|m| m.path.join("::")).collect();
        assert_eq!(paths, ["", "a", "b", "type", "a::child", "b::child"]);
        assert_eq!((w.mod_decls, w.mod_resolved), (4, 4));
    }

    #[test]
    fn a_file_reached_many_ways_is_cut_and_said_so() {
        let next = |n: usize| format!("#[path = \"f{n}.rs\"]\nmod a;\n#[path = \"f{n}.rs\"]\nmod b;\n");
        let mut files = vec![("Cargo.toml".to_owned(), "[package]\nname = \"k\"\n".to_owned()), ("src/lib.rs".to_owned(), next(1))];
        files.extend((1..=17).map(|n| (format!("src/f{n}.rs"), next(n + 1))));
        let w = Workspace::read(&Files::new(files));
        assert!(w.modules.len() <= MAX_INSTANCES * 18, "{} modules", w.modules.len());
        let cuts: Vec<&str> =
            w.unresolved.iter().filter(|u| u.specifier.contains("module tree cut")).map(|u| u.specifier.as_str()).collect();
        let once: BTreeSet<&str> = cuts.iter().copied().collect();
        assert!(!cuts.is_empty() && once.len() == cuts.len(), "each cut file is said once: {cuts:?}");
    }

    #[test]
    fn an_inferred_binary_may_share_the_librarys_file() {
        let w = ws(&[("Cargo.toml", "[package]\nname = \"k\"\n[lib]\npath = \"src/main.rs\"\n"), ("src/main.rs", "fn main() {}")]);
        assert_eq!(roots(&w), [("src/main.rs", &RootKind::Lib), ("src/main.rs", &RootKind::Bin("k".into()))]);
    }

    #[test]
    fn a_declared_binary_keeps_its_name_when_its_file_is_missing() {
        let w = ws(&[
            ("Cargo.toml", "[package]\nname = \"k\"\n[[bin]]\nname = \"tool\"\npath = \"missing.rs\"\n"),
            ("src/bin/tool.rs", "fn main() {}"),
        ]);
        assert!(roots(&w).is_empty(), "{:?}", roots(&w));
    }

    #[test]
    fn an_inherited_dependency_takes_the_workspaces_package() {
        let w = ws(&[
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"app\"]\n[workspace.dependencies]\nstore = { package = \"my-store\", path = \"store\" }\n",
            ),
            ("app/Cargo.toml", "[package]\nname = \"app\"\n[dependencies]\nstore = { workspace = true }\nserde = { workspace = true }\n"),
        ]);
        assert_eq!(w.crates[0].deps.get("store").map(String::as_str), Some("my-store"));
        assert_eq!(w.crates[0].deps.get("serde").map(String::as_str), Some("serde"));
    }
}
